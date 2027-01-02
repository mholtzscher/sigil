// macOS 15+ Letterbox native host adapter:
// - Physical display enumeration & reconfiguration notifications
// - Screen Recording permission preflight/request & System Settings opener
// - Transparent click-through region frame overlay (NSWindow + NSView)
// - ScreenCaptureKit region capture (SCStream) delivering IOSurface frames
//   to an abstract sink (Mirror window in v1; ready for Virtual Display).
//
// No callbacks into Blood: native events enqueue into a bounded lock-protected
// FIFO and post one coalesced wake event via blood_ui_post_event.
#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurface.h>
#import <QuartzCore/QuartzCore.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <os/lock.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>

extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);

#define SIGIL_LB_VIRTUAL_VENDOR_ID 0x4C42u
#define SIGIL_LB_MIN_WIDTH 160.0
#define SIGIL_LB_MIN_HEIGHT 90.0
#define SIGIL_LB_BORDER 10.0
#define SIGIL_LB_CORNER_ARM 16.0
#define SIGIL_LB_LINE_WIDTH 3.0
#define SIGIL_LB_MAX_EVENTS 128u

typedef enum {
    SigilLbGripNone = 0,
    SigilLbGripEdge = 1,
    SigilLbGripTopLeft = 2,
    SigilLbGripTopRight = 3,
    SigilLbGripBottomLeft = 4,
    SigilLbGripBottomRight = 5,
} SigilLbGrip;

// ---------------------------------------------------------------------------
// Thread-safe event mailbox + wake posting
// ---------------------------------------------------------------------------

static os_unfair_lock g_lb_lock = OS_UNFAIR_LOCK_INIT;
static uint64_t g_lb_host = 0u;
static uint32_t g_lb_event_kind = 0u;
static uint32_t g_lb_wake_id = 0u;
static bool g_lb_installed = false;
static bool g_lb_display_cb_registered = false;
static NSMutableArray<NSData *> *g_lb_events = nil;

static void lb_post_wake_locked(void) {
    uint64_t host = g_lb_host;
    uint32_t kind = g_lb_event_kind;
    uint32_t wake_id = g_lb_wake_id;
    if (host == 0u || wake_id == 0u) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        (void)blood_ui_post_event(host, kind, 0u, (int64_t)wake_id, 0);
    });
}

static void lb_enqueue_dict(NSDictionary *dict, bool coalesce_drag) {
    if (!dict) return;
    NSError *err = nil;
    NSData *json = [NSJSONSerialization dataWithJSONObject:dict options:0 error:&err];
    if (!json || err) return;
    os_unfair_lock_lock(&g_lb_lock);
    if (!g_lb_installed) {
        os_unfair_lock_unlock(&g_lb_lock);
        return;
    }
    if (!g_lb_events) {
        g_lb_events = [NSMutableArray array];
    }
    if (coalesce_drag && g_lb_events.count > 0) {
        // Replace trailing non-final drag update to avoid flooding during live drags.
        NSData *last = g_lb_events.lastObject;
        NSDictionary *lastObj = [NSJSONSerialization JSONObjectWithData:last options:0 error:nil];
        if ([lastObj isKindOfClass:[NSDictionary class]] &&
            [lastObj[@"kind"] isEqualToString:@"frame_dragged"] &&
            ![lastObj[@"done"] boolValue]) {
            g_lb_events[g_lb_events.count - 1] = json;
            lb_post_wake_locked();
            os_unfair_lock_unlock(&g_lb_lock);
            return;
        }
    }
    if (g_lb_events.count >= SIGIL_LB_MAX_EVENTS) {
        [g_lb_events removeObjectAtIndex:0];
    }
    [g_lb_events addObject:json];
    lb_post_wake_locked();
    os_unfair_lock_unlock(&g_lb_lock);
}

static void lb_display_reconfig_cb(CGDirectDisplayID display, CGDisplayChangeSummaryFlags flags, void *userInfo) {
    (void)display;
    (void)userInfo;
    if ((flags & kCGDisplayBeginConfigurationFlag) != 0) {
        return;
    }
    if ((flags & (kCGDisplayAddFlag | kCGDisplayRemoveFlag | kCGDisplayMovedFlag |
                  kCGDisplaySetModeFlag | kCGDisplayEnabledFlag | kCGDisplayDisabledFlag |
                  kCGDisplayMirrorFlag | kCGDisplayUnMirrorFlag | kCGDisplayDesktopShapeChangedFlag)) == 0) {
        return;
    }
    lb_enqueue_dict(@{@"kind": @"displays_changed"}, false);
}

// ---------------------------------------------------------------------------
// Coordinate & geometry helpers (matching plugins/letterbox/model/region.blood)
// ---------------------------------------------------------------------------

static double lb_primary_height_pts(void) {
    CGRect bounds = CGDisplayBounds(CGMainDisplayID());
    return bounds.size.height > 0.0 ? bounds.size.height : 1080.0;
}

static NSRect lb_cg_rect_to_appkit(double cg_x, double cg_y, double w, double h) {
    double primary_h = lb_primary_height_pts();
    return NSMakeRect(cg_x, primary_h - (cg_y + h), w, h);
}

static CGRect lb_clamp_rect(CGRect r, double disp_w, double disp_h) {
    double min_w = fmin(SIGIL_LB_MIN_WIDTH, disp_w);
    double min_h = fmin(SIGIL_LB_MIN_HEIGHT, disp_h);
    double w = fmax(min_w, fmin(r.size.width, disp_w));
    double h = fmax(min_h, fmin(r.size.height, disp_h));
    double max_x = fmax(0.0, disp_w - w);
    double max_y = fmax(0.0, disp_h - h);
    double x = fmax(0.0, fmin(r.origin.x, max_x));
    double y = fmax(0.0, fmin(r.origin.y, max_y));
    return CGRectMake(x, y, w, h);
}

static void lb_resize_axis(double low, double len, double delta, bool drags_low, double min_val, double limit, double *out_low, double *out_len) {
    double high = low + len;
    double min_len = fmin(min_val, limit);
    if (drags_low) {
        double nl = fmax(0.0, fmin(round(low + delta), high - min_len));
        *out_low = nl;
        *out_len = high - nl;
    } else {
        double nh = fmin(limit, fmax(round(high + delta), low + min_len));
        *out_low = low;
        *out_len = nh - low;
    }
}

static CGRect lb_overlay_window_rect(CGRect region, double disp_w, double disp_h, CGRect *out_local_region) {
    double x = fmax(0.0, region.origin.x - SIGIL_LB_BORDER);
    double y = fmax(0.0, region.origin.y - SIGIL_LB_BORDER);
    double right = fmin(disp_w, region.origin.x + region.size.width + SIGIL_LB_BORDER);
    double bottom = fmin(disp_h, region.origin.y + region.size.height + SIGIL_LB_BORDER);
    double w = fmax(0.0, right - x);
    double h = fmax(0.0, bottom - y);
    if (out_local_region) {
        *out_local_region = CGRectMake(region.origin.x - x, region.origin.y - y, region.size.width, region.size.height);
    }
    return CGRectMake(x, y, w, h);
}

static NSScreen *lb_screen_for_display(uint32_t display_id) {
    for (NSScreen *screen in [NSScreen screens]) {
        NSNumber *num = screen.deviceDescription[@"NSScreenNumber"];
        if (num && num.unsignedIntValue == display_id) {
            return screen;
        }
    }
    return [NSScreen mainScreen];
}

// ---------------------------------------------------------------------------
// Frame overlay: 1 click-through visual NSWindow (ignoresMouseEvents = YES)
// plus 4 thin border grip NSWindows covering ONLY the 10 pt outer grip ring.
// Zero pixels inside the region ever intercept mouse events.
// ---------------------------------------------------------------------------

typedef enum {
    SigilLbStripTop = 0,
    SigilLbStripBottom = 1,
    SigilLbStripLeft = 2,
    SigilLbStripRight = 3,
} SigilLbStrip;

@interface SigilLetterboxFrameWindow : NSWindow
@end

@implementation SigilLetterboxFrameWindow
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

static NSCursor *lb_cursor_for_grip(SigilLbGrip grip) {
    if (grip == SigilLbGripEdge) {
        return [NSCursor openHandCursor];
    }
    if (grip == SigilLbGripTopLeft || grip == SigilLbGripBottomRight) {
        SEL sel = NSSelectorFromString(@"_windowResizeNorthWestSouthEastCursor");
        if ([NSCursor respondsToSelector:sel]) {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Warc-performSelector-leaks"
            NSCursor *c = [NSCursor performSelector:sel];
#pragma clang diagnostic pop
            if (c) return c;
        }
        return [NSCursor crosshairCursor];
    }
    if (grip == SigilLbGripTopRight || grip == SigilLbGripBottomLeft) {
        SEL sel = NSSelectorFromString(@"_windowResizeNorthEastSouthWestCursor");
        if ([NSCursor respondsToSelector:sel]) {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Warc-performSelector-leaks"
            NSCursor *c = [NSCursor performSelector:sel];
#pragma clang diagnostic pop
            if (c) return c;
        }
        return [NSCursor crosshairCursor];
    }
    return [NSCursor arrowCursor];
}

@interface SigilLetterboxVisualView : NSView {
    double _dispW;
    double _dispH;
    double _dispScale;
    CGRect _region;
    BOOL _sharing;
}
- (void)setDisplayWidth:(double)dw height:(double)dh scale:(double)scale region:(CGRect)region sharing:(BOOL)sharing;
@end

@implementation SigilLetterboxVisualView

- (BOOL)isFlipped { return YES; }

- (void)setDisplayWidth:(double)dw height:(double)dh scale:(double)scale region:(CGRect)region sharing:(BOOL)sharing {
    _dispW = dw;
    _dispH = dh;
    _dispScale = scale > 0.0 ? scale : 1.0;
    _region = region;
    _sharing = sharing;
    [self setNeedsDisplay:YES];
}

- (void)drawRect:(NSRect)dirtyRect {
    (void)dirtyRect;
    [[NSColor clearColor] setFill];
    NSRectFill(self.bounds);

    double w = self.bounds.size.width;
    double h = self.bounds.size.height;
    double b = SIGIL_LB_BORDER;
    double arm = SIGIL_LB_CORNER_ARM;
    double stem = fmax(0.0, arm - b);

    NSColor *accent = _sharing
        ? [NSColor colorWithSRGBRed:1.0 green:(0x45 / 255.0) blue:(0x3A / 255.0) alpha:1.0]
        : [NSColor colorWithSRGBRed:1.0 green:(0x9F / 255.0) blue:(0x0A / 255.0) alpha:1.0];

    CGRect localRegion = CGRectZero;
    CGRect winLocal = lb_overlay_window_rect(_region, _dispW, _dispH, &localRegion);
    double line = SIGIL_LB_LINE_WIDTH;
    double inL = fmax(0.0, localRegion.origin.x - line);
    double inT = fmax(0.0, localRegion.origin.y - line);
    double inR = fmax(0.0, (winLocal.size.width - localRegion.origin.x - localRegion.size.width) - line);
    double inB = fmax(0.0, (winLocal.size.height - localRegion.origin.y - localRegion.size.height) - line);

    NSRect outlineRect = NSMakeRect(inL + line * 0.5,
                                    inT + line * 0.5,
                                    fmax(1.0, winLocal.size.width - inL - inR - line),
                                    fmax(1.0, winLocal.size.height - inT - inB - line));
    NSBezierPath *outline = [NSBezierPath bezierPathWithRect:outlineRect];
    outline.lineWidth = line;
    if (!_sharing) {
        CGFloat dash[2] = {8.0, 6.0};
        [outline setLineDash:dash count:2 phase:0.0];
    }
    [accent setStroke];
    [outline stroke];

    // Paint the 4 L-shaped corner grips.
    [accent setFill];
    NSRect corners[8] = {
        NSMakeRect(0, 0, arm, b),
        NSMakeRect(0, b, b, stem),
        NSMakeRect(w - arm, 0, arm, b),
        NSMakeRect(w - b, b, b, stem),
        NSMakeRect(0, h - b, arm, b),
        NSMakeRect(0, h - arm, b, stem),
        NSMakeRect(w - arm, h - b, arm, b),
        NSMakeRect(w - b, h - arm, b, stem),
    };
    for (int i = 0; i < 8; i++) {
        NSRectFill(corners[i]);
    }
}

@end

// ---------------------------------------------------------------------------
// Floating interactive HUD pill (size/status + Start/Stop Sharing + Hide)
// ---------------------------------------------------------------------------

typedef enum {
    SigilLbControlNone = 0,
    SigilLbControlShare = 1,
    SigilLbControlHide = 2,
} SigilLbControlBtn;

@interface SigilLetterboxControlsView : NSView {
    double _dispScale;
    CGRect _region;
    BOOL _sharing;
    NSString *_sizeText;
    NSString *_shareText;
    NSString *_hideText;
    NSRect _sizeRect;
    NSRect _shareRect;
    NSRect _hideRect;
    NSSize _pillSize;
    SigilLbControlBtn _hovered;
    SigilLbControlBtn _pressed;
    NSTrackingArea *_trackingArea;
}
- (NSSize)configureWithRegion:(CGRect)region scale:(double)scale sharing:(BOOL)sharing;
@end

@implementation SigilLetterboxControlsView

- (BOOL)isFlipped { return YES; }

- (BOOL)acceptsFirstMouse:(NSEvent *)event {
    (void)event;
    return YES;
}

- (NSDictionary *)statusFontAttrs {
    NSColor *accent = _sharing
        ? [NSColor colorWithSRGBRed:1.0 green:(0x5A / 255.0) blue:(0x50 / 255.0) alpha:1.0]
        : [NSColor colorWithSRGBRed:1.0 green:(0xB3 / 255.0) blue:(0x40 / 255.0) alpha:1.0];
    return @{
        NSFontAttributeName: [NSFont monospacedDigitSystemFontOfSize:11.5 weight:NSFontWeightSemibold],
        NSForegroundColorAttributeName: accent,
    };
}

- (NSDictionary *)shareFontAttrs {
    return @{
        NSFontAttributeName: [NSFont systemFontOfSize:11.5 weight:NSFontWeightSemibold],
        NSForegroundColorAttributeName: (_sharing ? [NSColor whiteColor] : [NSColor blackColor]),
    };
}

- (NSDictionary *)hideFontAttrs {
    return @{
        NSFontAttributeName: [NSFont systemFontOfSize:11.5 weight:NSFontWeightMedium],
        NSForegroundColorAttributeName: [NSColor colorWithWhite:0.94 alpha:1.0],
    };
}

- (NSSize)configureWithRegion:(CGRect)region scale:(double)scale sharing:(BOOL)sharing {
    _region = region;
    _dispScale = scale > 0.0 ? scale : 1.0;
    _sharing = sharing;

    uint32_t pxW = (uint32_t)fmax(2.0, round(region.size.width * _dispScale));
    uint32_t pxH = (uint32_t)fmax(2.0, round(region.size.height * _dispScale));
    BOOL compact = region.size.width < 300.0;
    BOOL hideSize = region.size.width < 220.0;

    if (hideSize) {
        _sizeText = @"";
    } else if (sharing) {
        _sizeText = [NSString stringWithFormat:@"\u25cf Sharing %u\u00d7%u", pxW, pxH];
    } else {
        _sizeText = [NSString stringWithFormat:@"%u\u00d7%u", pxW, pxH];
    }
    _shareText = sharing
        ? (compact ? @"Stop" : @"Stop Sharing")
        : (compact ? @"Share" : @"Start Sharing");
    _hideText = @"Hide";

    double height = 28.0;
    double btnH = 20.0;
    double btnY = (height - btnH) * 0.5;
    double x = 8.0;

    if (_sizeText.length > 0) {
        NSSize sz = [_sizeText sizeWithAttributes:[self statusFontAttrs]];
        _sizeRect = NSMakeRect(x, (height - sz.height) * 0.5, ceil(sz.width), ceil(sz.height));
        x += _sizeRect.size.width + 8.0;
    } else {
        _sizeRect = NSZeroRect;
    }

    NSSize shareSz = [_shareText sizeWithAttributes:[self shareFontAttrs]];
    double shareW = ceil(shareSz.width) + 14.0;
    _shareRect = NSMakeRect(x, btnY, shareW, btnH);
    x += shareW + 5.0;

    NSSize hideSz = [_hideText sizeWithAttributes:[self hideFontAttrs]];
    double hideW = ceil(hideSz.width) + 12.0;
    _hideRect = NSMakeRect(x, btnY, hideW, btnH);
    x += hideW + 6.0;

    _pillSize = NSMakeSize(x, height);
    [self setNeedsDisplay:YES];
    return _pillSize;
}

- (SigilLbControlBtn)buttonAtPoint:(NSPoint)pt {
    if (NSPointInRect(pt, _shareRect)) return SigilLbControlShare;
    if (NSPointInRect(pt, _hideRect)) return SigilLbControlHide;
    return SigilLbControlNone;
}

- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (_trackingArea) {
        [self removeTrackingArea:_trackingArea];
        _trackingArea = nil;
    }
    NSTrackingAreaOptions opts = NSTrackingMouseMoved | NSTrackingMouseEnteredAndExited |
                                 NSTrackingActiveAlways | NSTrackingInVisibleRect;
    _trackingArea = [[NSTrackingArea alloc] initWithRect:self.bounds options:opts owner:self userInfo:nil];
    [self addTrackingArea:_trackingArea];
}

- (void)updateHoverForEvent:(NSEvent *)event {
    NSPoint pt = [self convertPoint:event.locationInWindow fromView:nil];
    SigilLbControlBtn next = [self buttonAtPoint:pt];
    if (next != _hovered) {
        _hovered = next;
        [self setNeedsDisplay:YES];
    }
    if (next != SigilLbControlNone) {
        [[NSCursor pointingHandCursor] set];
    } else {
        [[NSCursor arrowCursor] set];
    }
}

- (void)mouseEntered:(NSEvent *)event { [self updateHoverForEvent:event]; }
- (void)mouseMoved:(NSEvent *)event { [self updateHoverForEvent:event]; }

- (void)mouseExited:(NSEvent *)event {
    (void)event;
    if (_hovered != SigilLbControlNone) {
        _hovered = SigilLbControlNone;
        [self setNeedsDisplay:YES];
    }
    [[NSCursor arrowCursor] set];
}

- (void)mouseDown:(NSEvent *)event {
    NSPoint pt = [self convertPoint:event.locationInWindow fromView:nil];
    _pressed = [self buttonAtPoint:pt];
    [self setNeedsDisplay:YES];
}

- (void)mouseDragged:(NSEvent *)event {
    [self updateHoverForEvent:event];
}

- (void)mouseUp:(NSEvent *)event {
    NSPoint pt = [self convertPoint:event.locationInWindow fromView:nil];
    SigilLbControlBtn hit = [self buttonAtPoint:pt];
    SigilLbControlBtn pressed = _pressed;
    _pressed = SigilLbControlNone;
    [self setNeedsDisplay:YES];
    if (pressed == SigilLbControlNone || hit != pressed) return;
    if (hit == SigilLbControlShare) {
        lb_enqueue_dict(@{@"kind": @"overlay_toggle_sharing"}, false);
    } else if (hit == SigilLbControlHide) {
        lb_enqueue_dict(@{@"kind": @"overlay_hide_frame"}, false);
    }
}

- (void)drawRect:(NSRect)dirtyRect {
    (void)dirtyRect;
    [[NSColor clearColor] setFill];
    NSRectFill(self.bounds);

    NSRect bgRect = NSInsetRect(self.bounds, 0.5, 0.5);
    NSBezierPath *capsule = [NSBezierPath bezierPathWithRoundedRect:bgRect xRadius:8.0 yRadius:8.0];
    [[NSColor colorWithSRGBRed:0.09 green:0.09 blue:0.11 alpha:0.92] setFill];
    [capsule fill];

    NSColor *borderColor = _sharing
        ? [NSColor colorWithSRGBRed:1.0 green:(0x45 / 255.0) blue:(0x3A / 255.0) alpha:0.85]
        : [NSColor colorWithSRGBRed:1.0 green:(0x9F / 255.0) blue:(0x0A / 255.0) alpha:0.85];
    capsule.lineWidth = 1.0;
    [borderColor setStroke];
    [capsule stroke];

    if (_sizeText.length > 0) {
        [_sizeText drawAtPoint:_sizeRect.origin withAttributes:[self statusFontAttrs]];
    }

    // Primary Share / Stop button
    NSColor *shareFill = nil;
    if (_sharing) {
        double alpha = (_pressed == SigilLbControlShare) ? 0.78 : (_hovered == SigilLbControlShare ? 1.0 : 0.92);
        shareFill = [NSColor colorWithSRGBRed:1.0 green:(0x45 / 255.0) blue:(0x3A / 255.0) alpha:alpha];
    } else {
        double alpha = (_pressed == SigilLbControlShare) ? 0.78 : (_hovered == SigilLbControlShare ? 1.0 : 0.92);
        shareFill = [NSColor colorWithSRGBRed:1.0 green:(0x9F / 255.0) blue:(0x0A / 255.0) alpha:alpha];
    }
    NSBezierPath *sharePath = [NSBezierPath bezierPathWithRoundedRect:_shareRect xRadius:5.0 yRadius:5.0];
    [shareFill setFill];
    [sharePath fill];
    NSDictionary *shareAttrs = [self shareFontAttrs];
    NSSize shareSz = [_shareText sizeWithAttributes:shareAttrs];
    [_shareText drawAtPoint:NSMakePoint(
        _shareRect.origin.x + (_shareRect.size.width - shareSz.width) * 0.5,
        _shareRect.origin.y + (_shareRect.size.height - shareSz.height) * 0.5
    ) withAttributes:shareAttrs];

    // Secondary Hide button
    double hideAlpha = (_pressed == SigilLbControlHide) ? 0.28 : (_hovered == SigilLbControlHide ? 0.22 : 0.12);
    NSBezierPath *hidePath = [NSBezierPath bezierPathWithRoundedRect:_hideRect xRadius:5.0 yRadius:5.0];
    [[NSColor colorWithWhite:1.0 alpha:hideAlpha] setFill];
    [hidePath fill];
    NSDictionary *hideAttrs = [self hideFontAttrs];
    NSSize hideSz = [_hideText sizeWithAttributes:hideAttrs];
    [_hideText drawAtPoint:NSMakePoint(
        _hideRect.origin.x + (_hideRect.size.width - hideSz.width) * 0.5,
        _hideRect.origin.y + (_hideRect.size.height - hideSz.height) * 0.5
    ) withAttributes:hideAttrs];
}

@end

@class SigilLetterboxFrameController;

@interface SigilLetterboxGripView : NSView {
    SigilLbStrip _strip;
    __weak SigilLetterboxFrameController *_controller;
    NSTrackingArea *_trackingArea;
}
- (instancetype)initWithFrame:(NSRect)frame strip:(SigilLbStrip)strip controller:(SigilLetterboxFrameController *)controller;
@end

@interface SigilLetterboxFrameController : NSObject {
    SigilLetterboxFrameWindow *_visualWindow;
    SigilLetterboxVisualView *_visualView;
    SigilLetterboxFrameWindow *_controlsWindow;
    SigilLetterboxControlsView *_controlsView;
    SigilLetterboxFrameWindow *_gripWindows[4];
    BOOL _gripActive[4];
    BOOL _visible;
    uint32_t _displayId;
    double _dispOriginX;
    double _dispOriginY;
    double _dispW;
    double _dispH;
    double _dispScale;
    CGRect _region;
    BOOL _sharing;
    SigilLbGrip _activeGrip;
    NSPoint _dragStartMouse;
    CGRect _dragStartRegion;
}
- (void)configureDisplay:(uint32_t)displayId
                 originX:(double)ox
                 originY:(double)oy
                   width:(double)dw
                  height:(double)dh
                   scale:(double)scale
                  region:(CGRect)region
                 sharing:(BOOL)sharing;
- (void)show;
- (void)hide;
- (void)closeAll;
- (BOOL)isDragging;
- (void)beginDragWithGrip:(SigilLbGrip)grip;
- (void)updateDragWithDone:(BOOL)done;
- (void)endDrag;
@end

@implementation SigilLetterboxGripView

- (instancetype)initWithFrame:(NSRect)frame strip:(SigilLbStrip)strip controller:(SigilLetterboxFrameController *)controller {
    self = [super initWithFrame:frame];
    if (self) {
        _strip = strip;
        _controller = controller;
    }
    return self;
}

- (BOOL)isFlipped { return YES; }

- (BOOL)acceptsFirstMouse:(NSEvent *)event {
    (void)event;
    return YES;
}

- (SigilLbGrip)gripAtPoint:(NSPoint)pt {
    double w = self.bounds.size.width;
    double h = self.bounds.size.height;
    double arm = SIGIL_LB_CORNER_ARM;
    double stem = fmax(0.0, SIGIL_LB_CORNER_ARM - SIGIL_LB_BORDER);
    switch (_strip) {
        case SigilLbStripTop:
            if (pt.x <= arm) return SigilLbGripTopLeft;
            if (pt.x >= w - arm) return SigilLbGripTopRight;
            return SigilLbGripEdge;
        case SigilLbStripBottom:
            if (pt.x <= arm) return SigilLbGripBottomLeft;
            if (pt.x >= w - arm) return SigilLbGripBottomRight;
            return SigilLbGripEdge;
        case SigilLbStripLeft:
            if (pt.y <= stem) return SigilLbGripTopLeft;
            if (pt.y >= h - stem) return SigilLbGripBottomLeft;
            return SigilLbGripEdge;
        case SigilLbStripRight:
            if (pt.y <= stem) return SigilLbGripTopRight;
            if (pt.y >= h - stem) return SigilLbGripBottomRight;
            return SigilLbGripEdge;
    }
    return SigilLbGripEdge;
}

- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (_trackingArea) {
        [self removeTrackingArea:_trackingArea];
        _trackingArea = nil;
    }
    NSTrackingAreaOptions opts = NSTrackingMouseMoved | NSTrackingMouseEnteredAndExited |
                                 NSTrackingActiveAlways | NSTrackingInVisibleRect;
    _trackingArea = [[NSTrackingArea alloc] initWithRect:self.bounds options:opts owner:self userInfo:nil];
    [self addTrackingArea:_trackingArea];
}

- (void)mouseEntered:(NSEvent *)event {
    NSPoint pt = [self convertPoint:event.locationInWindow fromView:nil];
    if (![_controller isDragging]) {
        [lb_cursor_for_grip([self gripAtPoint:pt]) set];
    }
}

- (void)mouseMoved:(NSEvent *)event {
    NSPoint pt = [self convertPoint:event.locationInWindow fromView:nil];
    if (![_controller isDragging]) {
        [lb_cursor_for_grip([self gripAtPoint:pt]) set];
    }
}

- (void)mouseExited:(NSEvent *)event {
    (void)event;
    if (![_controller isDragging]) {
        [[NSCursor arrowCursor] set];
    }
}

- (void)mouseDown:(NSEvent *)event {
    NSPoint pt = [self convertPoint:event.locationInWindow fromView:nil];
    SigilLbGrip grip = [self gripAtPoint:pt];
    [_controller beginDragWithGrip:grip];
    if (grip == SigilLbGripEdge) {
        [[NSCursor closedHandCursor] set];
    } else {
        [lb_cursor_for_grip(grip) set];
    }
}

- (void)mouseDragged:(NSEvent *)event {
    (void)event;
    [_controller updateDragWithDone:NO];
}

- (void)mouseUp:(NSEvent *)event {
    (void)event;
    [_controller endDrag];
    [[NSCursor arrowCursor] set];
}

@end

@implementation SigilLetterboxFrameController

- (instancetype)init {
    self = [super init];
    if (!self) return nil;
    NSRect initial = NSMakeRect(0, 0, 100, 100);
    NSWindowCollectionBehavior behavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                                          NSWindowCollectionBehaviorFullScreenAuxiliary |
                                          NSWindowCollectionBehaviorStationary;

    SigilLetterboxFrameWindow *visual = [[SigilLetterboxFrameWindow alloc]
        initWithContentRect:initial
                  styleMask:NSWindowStyleMaskBorderless
                    backing:NSBackingStoreBuffered
                      defer:NO];
    visual.opaque = NO;
    visual.backgroundColor = [NSColor clearColor];
    visual.hasShadow = NO;
    visual.level = NSStatusWindowLevel + 1;
    visual.sharingType = NSWindowSharingNone;
    visual.ignoresMouseEvents = YES;
    visual.releasedWhenClosed = NO;
    visual.collectionBehavior = behavior;
    SigilLetterboxVisualView *visualView = [[SigilLetterboxVisualView alloc] initWithFrame:NSMakeRect(0, 0, 100, 100)];
    visualView.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    visual.contentView = visualView;
    _visualWindow = visual;
    _visualView = visualView;

    SigilLetterboxFrameWindow *controls = [[SigilLetterboxFrameWindow alloc]
        initWithContentRect:initial
                  styleMask:NSWindowStyleMaskBorderless
                    backing:NSBackingStoreBuffered
                      defer:NO];
    controls.opaque = NO;
    controls.backgroundColor = [NSColor clearColor];
    controls.hasShadow = YES;
    controls.level = NSStatusWindowLevel + 2;
    controls.sharingType = NSWindowSharingNone;
    controls.ignoresMouseEvents = NO;
    controls.releasedWhenClosed = NO;
    controls.collectionBehavior = behavior;
    SigilLetterboxControlsView *controlsView = [[SigilLetterboxControlsView alloc] initWithFrame:NSMakeRect(0, 0, 100, 28)];
    controlsView.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    controls.contentView = controlsView;
    _controlsWindow = controls;
    _controlsView = controlsView;

    for (int i = 0; i < 4; i++) {
        SigilLetterboxFrameWindow *gw = [[SigilLetterboxFrameWindow alloc]
            initWithContentRect:initial
                      styleMask:NSWindowStyleMaskBorderless
                        backing:NSBackingStoreBuffered
                          defer:NO];
        gw.opaque = NO;
        // Visually invisible, non-zero alpha so WindowServer hits the entire 10 pt border strip.
        gw.backgroundColor = [NSColor colorWithWhite:0.0 alpha:0.01];
        gw.hasShadow = NO;
        gw.level = NSStatusWindowLevel + 2;
        gw.sharingType = NSWindowSharingNone;
        gw.ignoresMouseEvents = NO;
        gw.releasedWhenClosed = NO;
        gw.collectionBehavior = behavior;
        SigilLetterboxGripView *gv = [[SigilLetterboxGripView alloc]
            initWithFrame:NSMakeRect(0, 0, 100, 100)
                    strip:(SigilLbStrip)i
               controller:self];
        gv.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        gw.contentView = gv;
        _gripWindows[i] = gw;
    }
    return self;
}

- (void)repositionAll {
    CGRect localRegion = CGRectZero;
    CGRect winLocal = lb_overlay_window_rect(_region, _dispW, _dispH, &localRegion);
    double wx = _dispOriginX + winLocal.origin.x;
    double wy = _dispOriginY + winLocal.origin.y;
    double ww = winLocal.size.width;
    double wh = winLocal.size.height;
    double visW = fmax(1.0, ww);
    double visH = fmax(1.0, wh);

    // Place grip strips strictly in the outer margin outside localRegion so
    // clicks inside the selected region always pass through even on display edges.
    double topH = fmax(0.0, localRegion.origin.y);
    double leftW = fmax(0.0, localRegion.origin.x);
    double bottomH = fmax(0.0, wh - (localRegion.origin.y + localRegion.size.height));
    double rightW = fmax(0.0, ww - (localRegion.origin.x + localRegion.size.width));
    double sideH = fmax(0.0, wh - topH - bottomH);

    [_visualWindow setFrame:lb_cg_rect_to_appkit(wx, wy, visW, visH) display:YES];

    CGRect strips[4] = {
        CGRectMake(wx, wy, ww, topH),
        CGRectMake(wx, wy + wh - bottomH, ww, bottomH),
        CGRectMake(wx, wy + topH, leftW, sideH),
        CGRectMake(wx + ww - rightW, wy + topH, rightW, sideH),
    };
    for (int i = 0; i < 4; i++) {
        BOOL active = (strips[i].size.width >= 0.5 && strips[i].size.height >= 0.5);
        _gripActive[i] = active;
        if (active) {
            [_gripWindows[i] setFrame:lb_cg_rect_to_appkit(strips[i].origin.x,
                                                           strips[i].origin.y,
                                                           strips[i].size.width,
                                                           strips[i].size.height)
                              display:NO];
            if (_visible) {
                [_gripWindows[i] orderFrontRegardless];
            }
        } else {
            [_gripWindows[i] orderOut:nil];
        }
    }

    NSSize pillSize = [_controlsView configureWithRegion:_region scale:_dispScale sharing:_sharing];
    double pillX = wx + fmax(localRegion.origin.x, SIGIL_LB_BORDER) + 8.0;
    double pillY = wy + fmax(localRegion.origin.y, SIGIL_LB_BORDER) + 8.0;
    double maxPillX = wx + visW - SIGIL_LB_BORDER - pillSize.width - 4.0;
    if (pillX > maxPillX) pillX = fmax(wx + SIGIL_LB_BORDER + 2.0, maxPillX);
    [_controlsWindow setFrame:lb_cg_rect_to_appkit(pillX, pillY, pillSize.width, pillSize.height) display:YES];
}

- (void)configureDisplay:(uint32_t)displayId
                 originX:(double)ox
                 originY:(double)oy
                   width:(double)dw
                  height:(double)dh
                   scale:(double)scale
                  region:(CGRect)region
                 sharing:(BOOL)sharing {
    _displayId = displayId;
    _dispOriginX = ox;
    _dispOriginY = oy;
    _dispW = dw;
    _dispH = dh;
    _dispScale = scale > 0.0 ? scale : 1.0;
    _region = lb_clamp_rect(region, dw, dh);
    _sharing = sharing;
    [_visualView setDisplayWidth:_dispW height:_dispH scale:_dispScale region:_region sharing:_sharing];
    [self repositionAll];
}

- (void)show {
    _visible = YES;
    [_visualWindow orderFrontRegardless];
    for (int i = 0; i < 4; i++) {
        if (_gripActive[i]) {
            [_gripWindows[i] orderFrontRegardless];
        } else {
            [_gripWindows[i] orderOut:nil];
        }
    }
    [_controlsWindow orderFrontRegardless];
}

- (void)hide {
    _visible = NO;
    [_visualWindow orderOut:nil];
    [_controlsWindow orderOut:nil];
    for (int i = 0; i < 4; i++) {
        [_gripWindows[i] orderOut:nil];
    }
}

- (void)closeAll {
    _visible = NO;
    if (_visualWindow) {
        [_visualWindow orderOut:nil];
        [_visualWindow close];
        _visualWindow = nil;
        _visualView = nil;
    }
    if (_controlsWindow) {
        [_controlsWindow orderOut:nil];
        [_controlsWindow close];
        _controlsWindow = nil;
        _controlsView = nil;
    }
    for (int i = 0; i < 4; i++) {
        if (_gripWindows[i]) {
            [_gripWindows[i] orderOut:nil];
            [_gripWindows[i] close];
            _gripWindows[i] = nil;
        }
    }
}

- (BOOL)isDragging {
    return _activeGrip != SigilLbGripNone;
}

- (void)beginDragWithGrip:(SigilLbGrip)grip {
    _activeGrip = grip;
    _dragStartMouse = [NSEvent mouseLocation];
    _dragStartRegion = _region;
}

- (void)updateDragWithDone:(BOOL)done {
    if (_activeGrip == SigilLbGripNone) return;
    NSPoint now = [NSEvent mouseLocation];
    double dx = now.x - _dragStartMouse.x;
    double dy = _dragStartMouse.y - now.y;
    CGRect next = _dragStartRegion;
    if (_activeGrip == SigilLbGripEdge) {
        next = lb_clamp_rect(CGRectMake(round(_dragStartRegion.origin.x + dx),
                                        round(_dragStartRegion.origin.y + dy),
                                        _dragStartRegion.size.width,
                                        _dragStartRegion.size.height),
                             _dispW, _dispH);
    } else {
        BOOL left = (_activeGrip == SigilLbGripTopLeft || _activeGrip == SigilLbGripBottomLeft);
        BOOL top = (_activeGrip == SigilLbGripTopLeft || _activeGrip == SigilLbGripTopRight);
        double nx = 0, nw = 0, ny = 0, nh = 0;
        lb_resize_axis(_dragStartRegion.origin.x, _dragStartRegion.size.width, dx, left, SIGIL_LB_MIN_WIDTH, _dispW, &nx, &nw);
        lb_resize_axis(_dragStartRegion.origin.y, _dragStartRegion.size.height, dy, top, SIGIL_LB_MIN_HEIGHT, _dispH, &ny, &nh);
        next = lb_clamp_rect(CGRectMake(nx, ny, nw, nh), _dispW, _dispH);
    }
    BOOL changed = !CGRectEqualToRect(next, _region);
    if (!changed && !done) return;
    _region = next;
    [_visualView setDisplayWidth:_dispW height:_dispH scale:_dispScale region:_region sharing:_sharing];
    [self repositionAll];
    lb_enqueue_dict(@{
        @"kind": @"frame_dragged",
        @"display_id": @(_displayId),
        @"x": @(_region.origin.x),
        @"y": @(_region.origin.y),
        @"width": @(_region.size.width),
        @"height": @(_region.size.height),
        @"done": (done ? @YES : @NO),
    }, !done);
}

- (void)endDrag {
    if (_activeGrip != SigilLbGripNone) {
        [self updateDragWithDone:YES];
        _activeGrip = SigilLbGripNone;
    }
}

@end

static SigilLetterboxFrameController *g_lb_frame = nil;

// ---------------------------------------------------------------------------
// Abstract capture sink, shared IOSurface->CALayer slot, Mirror Window sink,
// and Virtual Display sink (private CoreGraphics CGVirtualDisplay API).
// ---------------------------------------------------------------------------

@protocol SigilLetterboxSink <NSObject>
- (void)deliverPixelBuffer:(CVPixelBufferRef)pixelBuffer;
- (void)reshapeForRegionWidth:(double)w height:(double)h scale:(double)scale;
- (void)close;
@end

/// Thread-safe latest-frame presentation slot shared by Mirror and Virtual Display.
@interface SigilLetterboxLayerSlot : NSObject {
    os_unfair_lock _lock;
    CALayer *_layer;
    CVPixelBufferRef _pendingBuffer;
    BOOL _scheduled;
    CVPixelBufferRef _shownBuffer;
    IOSurfaceRef _shownSurface;
}
- (void)attachLayer:(CALayer *)layer;
- (void)detach;
- (void)detachForReattach;
- (void)pushPixelBuffer:(CVPixelBufferRef)pixelBuffer;
@end

@implementation SigilLetterboxLayerSlot

- (instancetype)init {
    self = [super init];
    if (self) {
        _lock = OS_UNFAIR_LOCK_INIT;
    }
    return self;
}

- (void)dealloc {
    os_unfair_lock_lock(&_lock);
    if (_pendingBuffer) {
        CVPixelBufferRelease(_pendingBuffer);
        _pendingBuffer = NULL;
    }
    os_unfair_lock_unlock(&_lock);
    if (_shownBuffer) {
        CVPixelBufferRelease(_shownBuffer);
        _shownBuffer = NULL;
    }
    if (_shownSurface) {
        CFRelease(_shownSurface);
        _shownSurface = NULL;
    }
}

- (void)attachLayer:(CALayer *)layer {
    _layer = layer;
    // Present any buffered frame immediately once the layer is ready.
    if (_layer) {
        [self presentLatestOnMain];
    }
}

- (void)detach {
    _layer = nil;
    os_unfair_lock_lock(&_lock);
    if (_pendingBuffer) {
        CVPixelBufferRelease(_pendingBuffer);
        _pendingBuffer = NULL;
    }
    _scheduled = NO;
    os_unfair_lock_unlock(&_lock);
    if (_shownBuffer) {
        CVPixelBufferRelease(_shownBuffer);
        _shownBuffer = NULL;
    }
    if (_shownSurface) {
        CFRelease(_shownSurface);
        _shownSurface = NULL;
    }
}

- (void)detachForReattach {
    _layer = nil;
    if (_shownBuffer) {
        os_unfair_lock_lock(&_lock);
        if (!_pendingBuffer) {
            _pendingBuffer = _shownBuffer;
            _shownBuffer = NULL;
        }
        os_unfair_lock_unlock(&_lock);
        if (_shownBuffer) {
            CVPixelBufferRelease(_shownBuffer);
            _shownBuffer = NULL;
        }
    }
    if (_shownSurface) {
        CFRelease(_shownSurface);
        _shownSurface = NULL;
    }
}

- (void)pushPixelBuffer:(CVPixelBufferRef)pixelBuffer {
    if (!pixelBuffer) return;
    CVPixelBufferRetain(pixelBuffer);
    BOOL shouldWake = NO;
    os_unfair_lock_lock(&_lock);
    if (_pendingBuffer) {
        CVPixelBufferRelease(_pendingBuffer);
    }
    _pendingBuffer = pixelBuffer;
    if (!_scheduled) {
        _scheduled = YES;
        shouldWake = YES;
    }
    os_unfair_lock_unlock(&_lock);
    if (shouldWake) {
        __weak SigilLetterboxLayerSlot *weakSelf = self;
        dispatch_async(dispatch_get_main_queue(), ^{
            [weakSelf presentLatestOnMain];
        });
    }
}

- (void)presentLatestOnMain {
    CVPixelBufferRef pixels = NULL;
    os_unfair_lock_lock(&_lock);
    pixels = _pendingBuffer;
    _pendingBuffer = NULL;
    _scheduled = NO;
    os_unfair_lock_unlock(&_lock);
    if (!pixels) return;
    if (!_layer) {
        // Hold onto the newest frame until the virtual display window attaches its layer.
        os_unfair_lock_lock(&_lock);
        if (!_pendingBuffer) {
            _pendingBuffer = pixels;
            pixels = NULL;
        }
        os_unfair_lock_unlock(&_lock);
        if (pixels) CVPixelBufferRelease(pixels);
        return;
    }
    IOSurfaceRef surface = CVPixelBufferGetIOSurface(pixels);
    if (!surface) {
        CVPixelBufferRelease(pixels);
        return;
    }
    CFRetain(surface);
    BOOL same = (_shownSurface == surface);
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    if (same) {
        SEL changedSel = NSSelectorFromString(@"setContentsChanged");
        if ([_layer respondsToSelector:changedSel]) {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Warc-performSelector-leaks"
            [_layer performSelector:changedSel];
#pragma clang diagnostic pop
        } else {
            _layer.contents = nil;
            _layer.contents = (__bridge id)surface;
        }
    } else {
        _layer.contents = (__bridge id)surface;
    }
    [CATransaction commit];

    if (_shownBuffer) CVPixelBufferRelease(_shownBuffer);
    if (_shownSurface) CFRelease(_shownSurface);
    _shownBuffer = pixels;
    _shownSurface = surface;
}

@end

@interface SigilLetterboxMirrorSink : NSObject <SigilLetterboxSink, NSWindowDelegate> {
    uint64_t _session;
    NSWindow *_window;
    CALayer *_layer;
    SigilLetterboxLayerSlot *_slot;
    double _shapeW;
    double _shapeH;
    BOOL _closingProgrammatically;
}
- (instancetype)initWithSession:(uint64_t)session displayId:(uint32_t)displayId regionWidth:(double)rw regionHeight:(double)rh;
@end

static void lb_fit_within(double w, double h, double maxW, double maxH, double *outW, double *outH) {
    if (w <= 0.0 || h <= 0.0) {
        *outW = 0.0;
        *outH = 0.0;
        return;
    }
    double f = fmin(1.0, fmin(maxW / w, maxH / h));
    *outW = w * f;
    *outH = h * f;
}

@implementation SigilLetterboxMirrorSink

- (instancetype)initWithSession:(uint64_t)session displayId:(uint32_t)displayId regionWidth:(double)rw regionHeight:(double)rh {
    self = [super init];
    if (!self) return nil;
    _session = session;
    _slot = [[SigilLetterboxLayerSlot alloc] init];
    _shapeW = fmax(2.0, rw);
    _shapeH = fmax(2.0, rh);

    NSWindowStyleMask style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                              NSWindowStyleMaskResizable | NSWindowStyleMaskMiniaturizable;
    NSScreen *screen = lb_screen_for_display(displayId);
    NSRect visible = screen ? screen.visibleFrame : NSMakeRect(0, 0, 1280, 800);
    NSRect probe = [NSWindow frameRectForContentRect:NSMakeRect(0, 0, 100, 100) styleMask:style];
    double titleBar = fmax(0.0, probe.size.height - 100.0);
    double maxW = fmax(SIGIL_LB_MIN_WIDTH, visible.size.width * 0.75);
    double maxH = fmax(SIGIL_LB_MIN_HEIGHT, (visible.size.height - titleBar) * 0.75);
    double cw = 0.0, ch = 0.0;
    lb_fit_within(_shapeW, _shapeH, maxW, maxH, &cw, &ch);
    double ox = visible.origin.x + (visible.size.width - cw) * 0.5;
    double oy = visible.origin.y + (visible.size.height - (ch + titleBar)) * 0.5;

    NSWindow *win = [[NSWindow alloc] initWithContentRect:NSMakeRect(ox, oy, cw, ch)
                                                styleMask:style
                                                  backing:NSBackingStoreBuffered
                                                    defer:NO];
    win.title = @"Letterbox";
    win.releasedWhenClosed = NO;
    win.backgroundColor = [NSColor blackColor];
    win.contentAspectRatio = NSMakeSize(_shapeW, _shapeH);
    double minW = 0.0, minH = 0.0;
    lb_fit_within(_shapeW, _shapeH, SIGIL_LB_MIN_WIDTH, SIGIL_LB_MIN_HEIGHT, &minW, &minH);
    win.contentMinSize = NSMakeSize(fmax(2.0, minW), fmax(2.0, minH));
    win.delegate = self;

    NSView *content = win.contentView;
    content.wantsLayer = YES;
    CALayer *layer = content.layer;
    if (!layer) {
        layer = [CALayer layer];
        content.layer = layer;
    }
    layer.backgroundColor = CGColorGetConstantColor(kCGColorBlack);
    layer.contentsGravity = kCAGravityResizeAspect;
    layer.contentsScale = win.backingScaleFactor > 0.0 ? win.backingScaleFactor : 1.0;

    _window = win;
    _layer = layer;
    [_slot attachLayer:layer];
    [win orderFrontRegardless];
    return self;
}

- (void)deliverPixelBuffer:(CVPixelBufferRef)pixelBuffer {
    [_slot pushPixelBuffer:pixelBuffer];
}

- (void)reshapeForRegionWidth:(double)w height:(double)h scale:(double)scale {
    (void)scale;
    if (!_window || w <= 0.0 || h <= 0.0) return;
    if (fabs(w - _shapeW) < 0.5 && fabs(h - _shapeH) < 0.5) return;
    _shapeW = w;
    _shapeH = h;
    _window.contentAspectRatio = NSMakeSize(w, h);
    double minW = 0.0, minH = 0.0;
    lb_fit_within(w, h, SIGIL_LB_MIN_WIDTH, SIGIL_LB_MIN_HEIGHT, &minW, &minH);
    _window.contentMinSize = NSMakeSize(fmax(2.0, minW), fmax(2.0, minH));

    NSRect contentRect = [_window contentRectForFrameRect:_window.frame];
    NSScreen *screen = _window.screen ?: [NSScreen mainScreen];
    NSRect visible = screen ? screen.visibleFrame : NSMakeRect(0, 0, 1280, 800);
    double titleBar = fmax(0.0, _window.frame.size.height - contentRect.size.height);
    double curArea = fmax(1.0, contentRect.size.width * contentRect.size.height);
    double factor = sqrt(curArea / (w * h));
    double nw = 0.0, nh = 0.0;
    lb_fit_within(w * factor, h * factor, visible.size.width, fmax(SIGIL_LB_MIN_HEIGHT, visible.size.height - titleBar), &nw, &nh);
    nw = fmax(minW, nw);
    nh = fmax(minH, nh);
    NSRect newFrame = [_window frameRectForContentRect:NSMakeRect(contentRect.origin.x, contentRect.origin.y, nw, nh)];
    [_window setFrame:newFrame display:YES];
}

- (void)close {
    _closingProgrammatically = YES;
    [_slot detach];
    if (_window) {
        _window.delegate = nil;
        [_window orderOut:nil];
        [_window close];
        _window = nil;
    }
    _layer = nil;
}

- (void)windowWillClose:(NSNotification *)notification {
    (void)notification;
    if (_closingProgrammatically) return;
    uint64_t sid = _session;
    lb_enqueue_dict(@{@"kind": @"mirror_closed", @"session": @(sid)}, false);
}

- (void)windowDidChangeBackingProperties:(NSNotification *)notification {
    NSWindow *win = notification.object;
    if ([win isKindOfClass:[NSWindow class]] && _layer) {
        _layer.contentsScale = win.backingScaleFactor > 0.0 ? win.backingScaleFactor : 1.0;
    }
}

@end

// ---------------------------------------------------------------------------
// Private CoreGraphics CGVirtualDisplay declarations (runtime-checked)
// ---------------------------------------------------------------------------

@interface CGVirtualDisplayMode : NSObject
- (instancetype)initWithWidth:(NSUInteger)width height:(NSUInteger)height refreshRate:(CGFloat)refreshRate;
@end

@interface CGVirtualDisplaySettings : NSObject
@property(nonatomic, assign) unsigned int hiDPI;
@property(nonatomic, strong) NSArray<CGVirtualDisplayMode *> *modes;
@end

@interface CGVirtualDisplayDescriptor : NSObject
@property(nonatomic, strong) dispatch_queue_t dispatchQueue;
@property(nonatomic, copy) NSString *name;
@property(nonatomic, assign) unsigned int maxPixelsWide;
@property(nonatomic, assign) unsigned int maxPixelsHigh;
@property(nonatomic, assign) CGSize sizeInMillimeters;
@property(nonatomic, assign) unsigned int vendorID;
@property(nonatomic, assign) unsigned int productID;
@property(nonatomic, assign) unsigned int serialNum;
@end

@interface CGVirtualDisplay : NSObject
@property(nonatomic, readonly) CGDirectDisplayID displayID;
- (instancetype)initWithDescriptor:(CGVirtualDisplayDescriptor *)descriptor;
- (BOOL)applySettings:(CGVirtualDisplaySettings *)settings;
@end

// ---------------------------------------------------------------------------
// Virtual Display sink (HiDPI CGVirtualDisplay + fullscreen CALayer window)
// ---------------------------------------------------------------------------

static const uint32_t kLbDeskpadModes[15][2] = {
    {5120, 1440},
    {5120, 2160}, {3840, 1600}, {3440, 1440},
    {3840, 2160}, {2560, 1440}, {1920, 1080}, {1600, 900}, {1366, 768}, {1280, 720},
    {2560, 1600}, {1920, 1200}, {1680, 1050}, {1440, 900}, {1280, 800},
};

static uint32_t lb_even_px(double pts, double scale) {
    uint32_t px = (uint32_t)fmax(2.0, round(pts * (scale > 0.0 ? scale : 1.0)));
    px &= ~1u;
    return px < 2u ? 2u : px;
}

static BOOL lb_cg_configure(CGError (^block)(CGDisplayConfigRef cfg)) {
    CGDisplayConfigRef cfg = NULL;
    if (CGBeginDisplayConfiguration(&cfg) != kCGErrorSuccess || !cfg) return NO;
    if (block(cfg) != kCGErrorSuccess) {
        CGCancelDisplayConfiguration(cfg);
        return NO;
    }
    return CGCompleteDisplayConfiguration(cfg, kCGConfigureForSession) == kCGErrorSuccess;
}

@interface SigilLetterboxVirtualDisplaySink : NSObject <SigilLetterboxSink> {
    uint64_t _session;
    uint32_t _sourceDisplayId;
    double _sourceOriginX;
    double _sourceOriginY;
    double _sourceWidthPts;
    double _sourceHeightPts;
    uint32_t _targetPxW;
    uint32_t _targetPxH;
    uint32_t _minCapacityPxW;
    uint32_t _minCapacityPxH;
    uint32_t _maxPxW;
    uint32_t _maxPxH;
    BOOL _copyDeskPad;
    CGVirtualDisplay *_display;
    CGDirectDisplayID _vdId;
    NSWindow *_window;
    CALayer *_layer;
    SigilLetterboxLayerSlot *_slot;
    dispatch_source_t _pollTimer;
    uint32_t _tries;
    uint32_t _modeWaits;
    BOOL _modeDone;
    uint32_t _unmirrorAttempts;
    BOOL _unmirrorDone;
    BOOL _moved;
    BOOL _closed;
}
- (instancetype)initWithSession:(uint64_t)session
                sourceDisplayId:(uint32_t)sourceDisplayId
                  sourceOriginX:(double)ox
                  sourceOriginY:(double)oy
                 sourceWidthPts:(double)sw
                sourceHeightPts:(double)sh
                    regionWidth:(double)rw
                   regionHeight:(double)rh
                          scale:(double)scale
                    copyDeskPad:(BOOL)copyDeskPad
                          error:(NSString * _Nullable * _Nullable)outError;
@end

@implementation SigilLetterboxVirtualDisplaySink

static uint32_t g_lb_vd_serial = 1u;

- (NSArray<CGVirtualDisplayMode *> *)buildModesWithMaxW:(uint32_t *)outMaxW maxH:(uint32_t *)outMaxH {
    Class modeCls = NSClassFromString(@"CGVirtualDisplayMode");
    if (!modeCls) return nil;
    NSMutableArray<CGVirtualDisplayMode *> *modes = [NSMutableArray arrayWithCapacity:16];
    uint32_t maxW = 0, maxH = 0;
    uint32_t ptW = _targetPxW / 2u;
    uint32_t ptH = _targetPxH / 2u;
    if (!_copyDeskPad) {
        CGVirtualDisplayMode *m = [[modeCls alloc] initWithWidth:ptW height:ptH refreshRate:60.0];
        if (m) [modes addObject:m];
        if (ptW > maxW) maxW = ptW;
        if (ptH > maxH) maxH = ptH;
    }
    for (int i = 0; i < 15; i++) {
        uint32_t w = kLbDeskpadModes[i][0];
        uint32_t h = kLbDeskpadModes[i][1];
        if (!_copyDeskPad && w == ptW && h == ptH) continue;
        CGVirtualDisplayMode *m = [[modeCls alloc] initWithWidth:w height:h refreshRate:60.0];
        if (m) [modes addObject:m];
        if (w > maxW) maxW = w;
        if (h > maxH) maxH = h;
    }
    if (outMaxW) *outMaxW = maxW * 2u;
    if (outMaxH) *outMaxH = maxH * 2u;
    return modes;
}

- (BOOL)applyProfileSettings {
    Class settingsCls = NSClassFromString(@"CGVirtualDisplaySettings");
    if (!settingsCls || !_display) return NO;
    NSArray<CGVirtualDisplayMode *> *modes = [self buildModesWithMaxW:NULL maxH:NULL];
    if (!modes || modes.count == 0) return NO;
    CGVirtualDisplaySettings *settings = [[settingsCls alloc] init];
    settings.hiDPI = 1u;
    settings.modes = modes;
    return [_display applySettings:settings];
}

- (BOOL)createVirtualDisplayWithError:(NSString * _Nullable * _Nullable)outError {
    Class descCls = NSClassFromString(@"CGVirtualDisplayDescriptor");
    Class dispCls = NSClassFromString(@"CGVirtualDisplay");
    if (!descCls || !dispCls) {
        if (outError) *outError = @"This macOS version does not expose CGVirtualDisplay";
        return NO;
    }
    uint32_t maxW = 0, maxH = 0;
    NSArray<CGVirtualDisplayMode *> *modes = [self buildModesWithMaxW:&maxW maxH:&maxH];
    if (!modes || modes.count == 0) {
        if (outError) *outError = @"Could not build virtual display modes";
        return NO;
    }
    if (_minCapacityPxW > maxW) maxW = _minCapacityPxW;
    if (_minCapacityPxH > maxH) maxH = _minCapacityPxH;
    if (_targetPxW > maxW) maxW = _targetPxW;
    if (_targetPxH > maxH) maxH = _targetPxH;
    _maxPxW = maxW;
    _maxPxH = maxH;

    CGVirtualDisplayDescriptor *desc = [[descCls alloc] init];
    desc.dispatchQueue = dispatch_get_main_queue();
    desc.name = @"Letterbox";
    desc.maxPixelsWide = _maxPxW;
    desc.maxPixelsHigh = _maxPxH;
    desc.sizeInMillimeters = CGSizeMake(1600.0, 1000.0);
    desc.vendorID = SIGIL_LB_VIRTUAL_VENDOR_ID;
    desc.productID = 0x0001u;
    desc.serialNum = g_lb_vd_serial++;

    CGVirtualDisplay *vd = [[dispCls alloc] initWithDescriptor:desc];
    if (!vd) {
        if (outError) *outError = @"macOS refused to create a virtual display";
        return NO;
    }
    _display = vd;
    _vdId = vd.displayID;
    if (![self applyProfileSettings]) {
        _display = nil;
        _vdId = 0u;
        if (outError) *outError = @"macOS rejected the virtual display settings";
        return NO;
    }
    _modeDone = NO;
    _modeWaits = 0u;
    _unmirrorAttempts = 0u;
    _unmirrorDone = NO;
    _moved = NO;
    _tries = 0u;
    [self startPolling];
    return YES;
}

- (void)retireCurrentDisplayForClose:(BOOL)forClose {
    [self cancelPolling];
    if (forClose) {
        [_slot detach];
    } else {
        [_slot detachForReattach];
    }
    if (_window) {
        [_window orderOut:nil];
        [_window close];
        _window = nil;
    }
    _layer = nil;
    CGVirtualDisplay *retiring = _display;
    _display = nil;
    _vdId = 0u;
    if (retiring) {
        // Let WindowServer finish closing the window before removing the virtual display.
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(300 * NSEC_PER_MSEC)), dispatch_get_main_queue(), ^{
            (void)retiring;
        });
    }
}

- (instancetype)initWithSession:(uint64_t)session
                sourceDisplayId:(uint32_t)sourceDisplayId
                  sourceOriginX:(double)ox
                  sourceOriginY:(double)oy
                 sourceWidthPts:(double)sw
                sourceHeightPts:(double)sh
                    regionWidth:(double)rw
                   regionHeight:(double)rh
                          scale:(double)scale
                    copyDeskPad:(BOOL)copyDeskPad
                          error:(NSString * _Nullable * _Nullable)outError {
    self = [super init];
    if (!self) return nil;
    _session = session;
    _sourceDisplayId = sourceDisplayId;
    _sourceOriginX = ox;
    _sourceOriginY = oy;
    _sourceWidthPts = sw;
    _sourceHeightPts = sh;
    _targetPxW = lb_even_px(rw, scale);
    _targetPxH = lb_even_px(rh, scale);
    _minCapacityPxW = lb_even_px(sw, scale);
    _minCapacityPxH = lb_even_px(sh, scale);
    _copyDeskPad = copyDeskPad;
    _slot = [[SigilLetterboxLayerSlot alloc] init];

    if (![self createVirtualDisplayWithError:outError]) {
        return nil;
    }
    return self;
}

- (void)startPolling {
    [self cancelPolling];
    __weak SigilLetterboxVirtualDisplaySink *weakSelf = self;
    dispatch_source_t timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
    dispatch_source_set_timer(timer, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(50 * NSEC_PER_MSEC)),
                              (uint64_t)(100 * NSEC_PER_MSEC), (uint64_t)(20 * NSEC_PER_MSEC));
    dispatch_source_set_event_handler(timer, ^{
        [weakSelf pollTick];
    });
    _pollTimer = timer;
    dispatch_resume(timer);
}

- (void)cancelPolling {
    if (_pollTimer) {
        dispatch_source_cancel(_pollTimer);
        _pollTimer = nil;
    }
}

- (NSScreen *)virtualScreen {
    for (NSScreen *s in [NSScreen screens]) {
        NSNumber *num = s.deviceDescription[@"NSScreenNumber"];
        if (num && num.unsignedIntValue == _vdId) {
            return s;
        }
    }
    return nil;
}

- (BOOL)trySelectRetinaMode {
    if (_modeDone) return YES;
    if (_copyDeskPad) {
        _modeDone = YES;
        return YES;
    }
    NSDictionary *opts = @{(__bridge NSString *)kCGDisplayShowDuplicateLowResolutionModes: @YES};
    CFArrayRef modes = CGDisplayCopyAllDisplayModes(_vdId, (__bridge CFDictionaryRef)opts);
    CGDisplayModeRef match = NULL;
    uint32_t wantPtW = _targetPxW / 2u;
    uint32_t wantPtH = _targetPxH / 2u;
    if (modes) {
        CFIndex n = CFArrayGetCount(modes);
        for (CFIndex i = 0; i < n; i++) {
            CGDisplayModeRef m = (CGDisplayModeRef)CFArrayGetValueAtIndex(modes, i);
            if ((uint32_t)CGDisplayModeGetWidth(m) == wantPtW &&
                (uint32_t)CGDisplayModeGetHeight(m) == wantPtH &&
                (uint32_t)CGDisplayModeGetPixelWidth(m) == _targetPxW &&
                (uint32_t)CGDisplayModeGetPixelHeight(m) == _targetPxH) {
                match = m;
                break;
            }
        }
    }
    if (!match && _modeWaits < 10u) {
        _modeWaits += 1u;
        if (modes) CFRelease(modes);
        return NO;
    }
    _modeDone = YES;
    BOOL switched = NO;
    if (match) {
        CGDisplayModeRef cur = CGDisplayCopyDisplayMode(_vdId);
        BOOL already = cur &&
            (uint32_t)CGDisplayModeGetWidth(cur) == wantPtW &&
            (uint32_t)CGDisplayModeGetHeight(cur) == wantPtH &&
            (uint32_t)CGDisplayModeGetPixelWidth(cur) == _targetPxW &&
            (uint32_t)CGDisplayModeGetPixelHeight(cur) == _targetPxH;
        if (cur) CGDisplayModeRelease(cur);
        if (!already) {
            switched = lb_cg_configure(^CGError(CGDisplayConfigRef cfg) {
                return CGConfigureDisplayWithDisplayMode(cfg, self->_vdId, match, NULL);
            });
        }
    }
    if (modes) CFRelease(modes);
    // Wait one tick after switching modes so NSScreen reports the updated frame.
    return !switched;
}

- (void)moveToCornerOnce {
    if (_moved) return;
    _moved = YES;
    int32_t tx = (int32_t)llround(_sourceOriginX + _sourceWidthPts);
    int32_t ty = (int32_t)llround(_sourceOriginY + _sourceHeightPts);
    CGRect cur = CGDisplayBounds(_vdId);
    if ((int32_t)llround(cur.origin.x) == tx && (int32_t)llround(cur.origin.y) == ty) {
        return;
    }
    (void)lb_cg_configure(^CGError(CGDisplayConfigRef cfg) {
        return CGConfigureDisplayOrigin(cfg, self->_vdId, tx, ty);
    });
}

- (void)ensureFullscreenWindowOnScreen:(NSScreen *)screen {
    NSRect frame = screen.frame;
    if (_window) {
        [_window setFrame:frame display:YES];
        if (_layer) {
            _layer.contentsScale = screen.backingScaleFactor > 0.0 ? screen.backingScaleFactor : 2.0;
        }
        [_window orderFrontRegardless];
        return;
    }
    SigilLetterboxFrameWindow *win = [[SigilLetterboxFrameWindow alloc]
        initWithContentRect:frame
                  styleMask:NSWindowStyleMaskBorderless
                    backing:NSBackingStoreBuffered
                      defer:NO];
    win.title = @"Letterbox";
    win.opaque = YES;
    win.backgroundColor = [NSColor blackColor];
    win.hasShadow = NO;
    win.level = NSStatusWindowLevel + 1;
    win.sharingType = NSWindowSharingReadOnly;
    win.ignoresMouseEvents = YES;
    win.releasedWhenClosed = NO;
    win.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                             NSWindowCollectionBehaviorFullScreenAuxiliary |
                             NSWindowCollectionBehaviorStationary;

    NSView *content = win.contentView;
    content.wantsLayer = YES;
    CALayer *layer = content.layer;
    if (!layer) {
        layer = [CALayer layer];
        content.layer = layer;
    }
    layer.backgroundColor = CGColorGetConstantColor(kCGColorBlack);
    layer.contentsGravity = kCAGravityResizeAspect;
    layer.contentsScale = screen.backingScaleFactor > 0.0 ? screen.backingScaleFactor : 2.0;

    _window = win;
    _layer = layer;
    [_slot attachLayer:layer];
    [win orderFrontRegardless];
}

- (void)pollTick {
    if (_closed || !_display) {
        [self cancelPolling];
        return;
    }
    _tries += 1u;
    if (CGDisplayIsInMirrorSet(_vdId) && !_unmirrorDone && _unmirrorAttempts < 3u) {
        _unmirrorAttempts += 1u;
        if (lb_cg_configure(^CGError(CGDisplayConfigRef cfg) {
            return CGConfigureDisplayMirrorOfDisplay(cfg, self->_vdId, kCGNullDirectDisplay);
        })) {
            _unmirrorDone = YES;
        }
    }
    NSScreen *screen = [self virtualScreen];
    if (screen && [self trySelectRetinaMode]) {
        [self ensureFullscreenWindowOnScreen:screen];
        [self moveToCornerOnce];
        [self cancelPolling];
        return;
    }
    if (_tries >= 100u) {
        [self cancelPolling];
        uint64_t sid = _session;
        lb_enqueue_dict(@{
            @"kind": @"sink_failed",
            @"session": @(sid),
            @"error": @"The virtual display did not appear",
        }, false);
    }
}

- (void)deliverPixelBuffer:(CVPixelBufferRef)pixelBuffer {
    [_slot pushPixelBuffer:pixelBuffer];
}

- (void)reshapeForRegionWidth:(double)w height:(double)h scale:(double)scale {
    if (_closed || _copyDeskPad) return;
    uint32_t nw = lb_even_px(w, scale);
    uint32_t nh = lb_even_px(h, scale);
    if (nw == _targetPxW && nh == _targetPxH) return;
    _targetPxW = nw;
    _targetPxH = nh;
    if (nw <= _maxPxW && nh <= _maxPxH && [self applyProfileSettings]) {
        _modeDone = NO;
        _modeWaits = 0u;
        _tries = 0u;
        [self startPolling];
        return;
    }
    // Region exceeded the descriptor's initial max capacity (or applySettings
    // rejected the update): recreate the virtual display with larger bounds.
    [self retireCurrentDisplayForClose:NO];
    NSString *err = nil;
    if (![self createVirtualDisplayWithError:&err]) {
        uint64_t sid = _session;
        lb_enqueue_dict(@{
            @"kind": @"sink_failed",
            @"session": @(sid),
            @"error": (err ?: @"Could not resize the virtual display"),
        }, false);
    }
}

- (void)close {
    if (_closed) return;
    _closed = YES;
    [self retireCurrentDisplayForClose:YES];
}

@end

// ---------------------------------------------------------------------------
// ScreenCaptureKit stream owner
// ---------------------------------------------------------------------------

@interface SigilLetterboxCapture : NSObject <SCStreamOutput, SCStreamDelegate> {
    dispatch_queue_t _controlQueue;
    dispatch_queue_t _videoQueue;
    SCStream *_stream;
    uint64_t _session;
    uint32_t _displayId;
    double _scale;
    CGRect _region;
    id<NSObject> _activity;
    os_unfair_lock _routeLock;
    uint64_t _generation;
    uint64_t _activeSession;
    SCStream *_activeStream;
    id<SigilLetterboxSink> _sink;
    CVPixelBufferRef _lastBuffer;
    int _startPhase; // 0 starting, 1 started, 2 failed
    NSString *_heldError;
}
+ (instancetype)shared;
- (void)startSession:(uint64_t)session
           displayId:(uint32_t)displayId
              region:(CGRect)region
               scale:(double)scale
                sink:(id<SigilLetterboxSink>)sink;
- (void)replaceSink:(id<SigilLetterboxSink>)sink;
- (void)updateSession:(uint64_t)session
            displayId:(uint32_t)displayId
               region:(CGRect)region
                scale:(double)scale;
- (void)stop;
@end

@implementation SigilLetterboxCapture

+ (instancetype)shared {
    static SigilLetterboxCapture *inst = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        inst = [[SigilLetterboxCapture alloc] init];
    });
    return inst;
}

- (instancetype)init {
    self = [super init];
    if (self) {
        _controlQueue = dispatch_queue_create("com.mholtzscher.sigil.letterbox.control", DISPATCH_QUEUE_SERIAL);
        _videoQueue = dispatch_queue_create("com.mholtzscher.sigil.letterbox.video", DISPATCH_QUEUE_SERIAL);
        _routeLock = OS_UNFAIR_LOCK_INIT;
    }
    return self;
}

- (SCStreamConfiguration *)configForRegion:(CGRect)region scale:(double)scale {
    double s = scale > 0.0 ? scale : 1.0;
    SCStreamConfiguration *cfg = [[SCStreamConfiguration alloc] init];
    cfg.sourceRect = region;
    cfg.width = (size_t)fmax(2.0, round(region.size.width * s));
    cfg.height = (size_t)fmax(2.0, round(region.size.height * s));
    cfg.minimumFrameInterval = CMTimeMake(1, 30);
    cfg.queueDepth = 5;
    cfg.showsCursor = YES;
    cfg.pixelFormat = kCVPixelFormatType_32BGRA;
    cfg.colorSpaceName = kCGColorSpaceSRGB;
    return cfg;
}

- (void)stopStreamOnControlQueue {
    if (_stream) {
        SCStream *old = _stream;
        _stream = nil;
        os_unfair_lock_lock(&_routeLock);
        if (_activeStream == old) {
            _activeStream = nil;
        }
        os_unfair_lock_unlock(&_routeLock);
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [old stopCaptureWithCompletionHandler:^(NSError * _Nullable error) {
            (void)error;
            dispatch_semaphore_signal(sem);
        }];
        (void)dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(2 * NSEC_PER_SEC)));
    }
    if (_activity) {
        [[NSProcessInfo processInfo] endActivity:_activity];
        _activity = nil;
    }
}

- (void)startSession:(uint64_t)session
           displayId:(uint32_t)displayId
              region:(CGRect)region
               scale:(double)scale
                sink:(id<SigilLetterboxSink>)sink {
    os_unfair_lock_lock(&_routeLock);
    _generation += 1u;
    uint64_t gen = _generation;
    _activeSession = session;
    _activeStream = nil;
    _startPhase = 0;
    _heldError = nil;
    id<SigilLetterboxSink> oldSink = _sink;
    _sink = sink;
    if (_lastBuffer) {
        CVPixelBufferRelease(_lastBuffer);
        _lastBuffer = NULL;
    }
    os_unfair_lock_unlock(&_routeLock);
    if (oldSink && oldSink != sink) {
        dispatch_async(dispatch_get_main_queue(), ^{
            [oldSink close];
        });
    }

    dispatch_async(_controlQueue, ^{
        [self stopStreamOnControlQueue];

        os_unfair_lock_lock(&self->_routeLock);
        BOOL stale = (self->_generation != gen);
        os_unfair_lock_unlock(&self->_routeLock);
        if (stale) {
            return;
        }

        self->_session = session;
        self->_displayId = displayId;
        self->_region = region;
        self->_scale = scale > 0.0 ? scale : 1.0;

        self->_activity = [[NSProcessInfo processInfo]
            beginActivityWithOptions:(NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical)
                              reason:@"Sharing a screen region in Sigil Letterbox"];

        dispatch_semaphore_t contentSem = dispatch_semaphore_create(0);
        __block SCShareableContent *content = nil;
        __block NSError *contentErr = nil;
        [SCShareableContent getShareableContentExcludingDesktopWindows:NO
                                                   onScreenWindowsOnly:NO
                                                     completionHandler:^(SCShareableContent * _Nullable c, NSError * _Nullable err) {
            content = c;
            contentErr = err;
            dispatch_semaphore_signal(contentSem);
        }];
        if (dispatch_semaphore_wait(contentSem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(10 * NSEC_PER_SEC))) != 0) {
            [self reportStartFailure:session generation:gen message:@"Timed out waiting for display list"];
            return;
        }
        if (!content || contentErr) {
            [self reportStartFailure:session generation:gen message:(contentErr.localizedDescription ?: @"Could not query displays")];
            return;
        }

        SCDisplay *target = nil;
        for (SCDisplay *d in content.displays) {
            if (d.displayID == displayId) {
                target = d;
                break;
            }
        }
        if (!target) {
            [self reportStartFailure:session generation:gen message:@"The selected display is no longer available"];
            return;
        }

        pid_t selfPid = getpid();
        NSMutableArray<SCRunningApplication *> *excluded = [NSMutableArray array];
        for (SCRunningApplication *app in content.applications) {
            if (app.processID == selfPid) {
                [excluded addObject:app];
            }
        }
        SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:target
                                                     excludingApplications:excluded
                                                          exceptingWindows:@[]];
        double effectiveScale = filter.pointPixelScale > 0.0 ? (double)filter.pointPixelScale : self->_scale;
        self->_scale = effectiveScale;
        SCStreamConfiguration *cfg = [self configForRegion:region scale:effectiveScale];
        SCStream *stream = [[SCStream alloc] initWithFilter:filter configuration:cfg delegate:self];
        NSError *addErr = nil;
        if (![stream addStreamOutput:self type:SCStreamOutputTypeScreen sampleHandlerQueue:self->_videoQueue error:&addErr]) {
            [self reportStartFailure:session generation:gen message:(addErr.localizedDescription ?: @"Could not attach capture output")];
            return;
        }

        os_unfair_lock_lock(&self->_routeLock);
        if (self->_generation != gen) {
            os_unfair_lock_unlock(&self->_routeLock);
            [self stopStreamOnControlQueue];
            return;
        }
        self->_activeStream = stream;
        os_unfair_lock_unlock(&self->_routeLock);

        dispatch_semaphore_t startSem = dispatch_semaphore_create(0);
        __block NSError *startErr = nil;
        [stream startCaptureWithCompletionHandler:^(NSError * _Nullable err) {
            startErr = err;
            dispatch_semaphore_signal(startSem);
        }];
        if (dispatch_semaphore_wait(startSem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(10 * NSEC_PER_SEC))) != 0) {
            [stream stopCaptureWithCompletionHandler:^(NSError * _Nullable e) { (void)e; }];
            [self reportStartFailure:session generation:gen message:@"Timed out starting screen capture"];
            return;
        }
        if (startErr) {
            [self reportStartFailure:session generation:gen message:(startErr.localizedDescription ?: @"Screen capture could not start")];
            return;
        }

        os_unfair_lock_lock(&self->_routeLock);
        if (self->_generation != gen || self->_activeStream != stream) {
            os_unfair_lock_unlock(&self->_routeLock);
            [stream stopCaptureWithCompletionHandler:^(NSError * _Nullable e) { (void)e; }];
            return;
        }
        NSString *held = self->_heldError;
        self->_heldError = nil;
        self->_startPhase = 1;
        os_unfair_lock_unlock(&self->_routeLock);

        self->_stream = stream;
        lb_enqueue_dict(@{@"kind": @"capture_started", @"session": @(session)}, false);
        if (held) {
            lb_enqueue_dict(@{@"kind": @"capture_failed", @"session": @(session), @"at_start": @NO, @"error": held}, false);
        }
    });
}

- (void)reportStartFailure:(uint64_t)session generation:(uint64_t)gen message:(NSString *)message {
    BOOL active = NO;
    os_unfair_lock_lock(&_routeLock);
    if (_generation == gen) {
        active = YES;
        _activeStream = nil;
        _startPhase = 2;
        _heldError = nil;
    }
    os_unfair_lock_unlock(&_routeLock);
    [self stopStreamOnControlQueue];
    if (!active) {
        return;
    }
    lb_enqueue_dict(@{
        @"kind": @"capture_failed",
        @"session": @(session),
        @"at_start": @YES,
        @"error": (message ?: @"Screen capture failed"),
    }, false);
}

- (void)replaceSink:(id<SigilLetterboxSink>)sink {
    CVPixelBufferRef replay = NULL;
    os_unfair_lock_lock(&_routeLock);
    id<SigilLetterboxSink> oldSink = _sink;
    _sink = sink;
    if (_lastBuffer) {
        replay = _lastBuffer;
        CVPixelBufferRetain(replay);
    }
    os_unfair_lock_unlock(&_routeLock);
    if (oldSink && oldSink != sink) {
        if ([NSThread isMainThread]) {
            [oldSink close];
        } else {
            dispatch_async(dispatch_get_main_queue(), ^{
                [oldSink close];
            });
        }
    }
    if (replay) {
        [sink deliverPixelBuffer:replay];
        CVPixelBufferRelease(replay);
    }
}

- (void)updateSession:(uint64_t)session
            displayId:(uint32_t)displayId
               region:(CGRect)region
                scale:(double)scale {
    os_unfair_lock_lock(&_routeLock);
    id<SigilLetterboxSink> sink = (_activeSession == session) ? _sink : nil;
    os_unfair_lock_unlock(&_routeLock);
    if (sink) {
        dispatch_async(dispatch_get_main_queue(), ^{
            [sink reshapeForRegionWidth:region.size.width height:region.size.height scale:scale];
        });
    }
    dispatch_async(_controlQueue, ^{
        if (!self->_stream || self->_session != session) return;
        double s = scale > 0.0 ? scale : 1.0;
        if (self->_displayId != displayId || fabs(self->_scale - s) > 0.01) {
            os_unfair_lock_lock(&self->_routeLock);
            id<SigilLetterboxSink> currentSink = (self->_activeSession == session) ? self->_sink : nil;
            os_unfair_lock_unlock(&self->_routeLock);
            if (currentSink) {
                [self startSession:session displayId:displayId region:region scale:s sink:currentSink];
            }
            return;
        }
        self->_region = region;
        SCStream *activeStream = self->_stream;
        SCStreamConfiguration *cfg = [self configForRegion:region scale:self->_scale];
        [activeStream updateConfiguration:cfg completionHandler:^(NSError * _Nullable err) {
            if (!err) return;
            os_unfair_lock_lock(&self->_routeLock);
            BOOL stillActive = (self->_activeStream == activeStream && self->_activeSession == session);
            os_unfair_lock_unlock(&self->_routeLock);
            if (stillActive) {
                lb_enqueue_dict(@{
                    @"kind": @"capture_failed",
                    @"session": @(session),
                    @"at_start": @NO,
                    @"error": (err.localizedDescription ?: @"Could not update capture region"),
                }, false);
            }
        }];
    });
}

- (void)stop {
    os_unfair_lock_lock(&_routeLock);
    _generation += 1u;
    _activeSession = 0u;
    _activeStream = nil;
    id<SigilLetterboxSink> oldSink = _sink;
    _sink = nil;
    if (_lastBuffer) {
        CVPixelBufferRelease(_lastBuffer);
        _lastBuffer = NULL;
    }
    _startPhase = 2;
    _heldError = nil;
    os_unfair_lock_unlock(&_routeLock);
    if (oldSink) {
        if ([NSThread isMainThread]) {
            [oldSink close];
        } else {
            dispatch_async(dispatch_get_main_queue(), ^{
                [oldSink close];
            });
        }
    }
    dispatch_async(_controlQueue, ^{
        self->_session = 0u;
        [self stopStreamOnControlQueue];
    });
}

- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer ofType:(SCStreamOutputType)type {
    if (type != SCStreamOutputTypeScreen || !sampleBuffer || !stream) return;
    CFArrayRef attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, false);
    if (attachments && CFArrayGetCount(attachments) > 0) {
        CFDictionaryRef first = (CFDictionaryRef)CFArrayGetValueAtIndex(attachments, 0);
        if (first) {
            CFNumberRef statusNum = (CFNumberRef)CFDictionaryGetValue(first, (__bridge CFStringRef)SCStreamFrameInfoStatus);
            if (statusNum) {
                NSInteger status = 0;
                if (CFNumberGetValue(statusNum, kCFNumberNSIntegerType, &status) && status != SCFrameStatusComplete) {
                    return;
                }
            }
        }
    }
    CVImageBufferRef img = CMSampleBufferGetImageBuffer(sampleBuffer);
    if (!img) return;
    CVPixelBufferRef pb = (CVPixelBufferRef)img;
    os_unfair_lock_lock(&_routeLock);
    id<SigilLetterboxSink> sink = nil;
    if (stream == _activeStream) {
        if (_lastBuffer) CVPixelBufferRelease(_lastBuffer);
        _lastBuffer = pb;
        CVPixelBufferRetain(_lastBuffer);
        sink = _sink;
    }
    os_unfair_lock_unlock(&_routeLock);
    if (sink) {
        [sink deliverPixelBuffer:pb];
    }
}

- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    if (!stream) return;
    NSString *msg = error.localizedDescription ?: @"Screen capture stopped";
    uint64_t sid = 0u;
    BOOL emitNow = NO;
    os_unfair_lock_lock(&_routeLock);
    if (stream == _activeStream) {
        sid = _activeSession;
        if (_startPhase == 0) {
            if (!_heldError) _heldError = msg;
        } else if (_startPhase == 1) {
            emitNow = YES;
        }
    }
    os_unfair_lock_unlock(&_routeLock);
    if (emitNow && sid > 0u) {
        lb_enqueue_dict(@{
            @"kind": @"capture_failed",
            @"session": @(sid),
            @"at_start": @NO,
            @"error": msg,
        }, false);
    }
}

@end

// ---------------------------------------------------------------------------
// Exported C FFI entry points
// ---------------------------------------------------------------------------

bool sigil_letterbox_install(uint64_t host, uint32_t event_kind, uint32_t wake_id) {
    if (![NSThread isMainThread] || host == 0u || wake_id == 0u) return false;
    os_unfair_lock_lock(&g_lb_lock);
    g_lb_host = host;
    g_lb_event_kind = event_kind;
    g_lb_wake_id = wake_id;
    g_lb_installed = true;
    if (!g_lb_events) {
        g_lb_events = [NSMutableArray array];
    }
    os_unfair_lock_unlock(&g_lb_lock);
    if (!g_lb_display_cb_registered) {
        if (CGDisplayRegisterReconfigurationCallback(lb_display_reconfig_cb, NULL) == kCGErrorSuccess) {
            g_lb_display_cb_registered = true;
        }
    }
    return true;
}

bool sigil_letterbox_teardown(void) {
    if (![NSThread isMainThread]) return false;
    if (g_lb_display_cb_registered) {
        CGDisplayRemoveReconfigurationCallback(lb_display_reconfig_cb, NULL);
        g_lb_display_cb_registered = false;
    }
    [[SigilLetterboxCapture shared] stop];
    if (g_lb_frame) {
        [g_lb_frame closeAll];
        g_lb_frame = nil;
    }
    os_unfair_lock_lock(&g_lb_lock);
    g_lb_installed = false;
    g_lb_host = 0u;
    g_lb_event_kind = 0u;
    g_lb_wake_id = 0u;
    [g_lb_events removeAllObjects];
    os_unfair_lock_unlock(&g_lb_lock);
    return true;
}

int64_t sigil_letterbox_displays(uint8_t *out, uint64_t cap) {
    @autoreleasepool {
        CGDirectDisplayID ids[16];
        uint32_t count = 0;
        if (CGGetActiveDisplayList(16, ids, &count) != kCGErrorSuccess) {
            return -1;
        }
        CGDirectDisplayID mainId = CGMainDisplayID();
        NSMutableArray<NSDictionary *> *list = [NSMutableArray arrayWithCapacity:count];
        for (uint32_t i = 0; i < count; i++) {
            CGDirectDisplayID did = ids[i];
            if (CGDisplayVendorNumber(did) == SIGIL_LB_VIRTUAL_VENDOR_ID) {
                continue;
            }
            CGRect bounds = CGDisplayBounds(did);
            double scale = 1.0;
            CGDisplayModeRef mode = CGDisplayCopyDisplayMode(did);
            if (mode) {
                size_t pw = CGDisplayModeGetPixelWidth(mode);
                size_t w = CGDisplayModeGetWidth(mode);
                if (pw > 0 && w > 0) {
                    scale = (double)pw / (double)w;
                }
                CGDisplayModeRelease(mode);
            }
            [list addObject:@{
                @"id": @(did),
                @"origin_x": @(bounds.origin.x),
                @"origin_y": @(bounds.origin.y),
                @"width_pts": @(bounds.size.width),
                @"height_pts": @(bounds.size.height),
                @"scale": @(scale),
                @"is_main": (did == mainId ? @YES : @NO),
            }];
        }
        NSError *err = nil;
        NSData *json = [NSJSONSerialization dataWithJSONObject:list options:0 error:&err];
        if (!json || err) return -1;
        if ((uint64_t)json.length > cap) return -2;
        if (out && json.length > 0) {
            memcpy(out, json.bytes, json.length);
        }
        return (int64_t)json.length;
    }
}

bool sigil_letterbox_permission_granted(void) {
    return CGPreflightScreenCaptureAccess();
}

bool sigil_letterbox_request_permission(void) {
    static bool asked = false;
    if (asked) return false;
    asked = true;
    return CGRequestScreenCaptureAccess();
}

bool sigil_letterbox_open_permission_settings(void) {
    @autoreleasepool {
        NSURL *url = [NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"];
        if (!url) return false;
        return [[NSWorkspace sharedWorkspace] openURL:url] ? true : false;
    }
}

bool sigil_letterbox_frame_set(uint32_t display_id, double origin_x, double origin_y,
                               double disp_w, double disp_h, double scale,
                               double x, double y, double w, double h, bool sharing) {
    if (![NSThread isMainThread] || disp_w <= 0.0 || disp_h <= 0.0 || w <= 0.0 || h <= 0.0) {
        return false;
    }
    @autoreleasepool {
        if (!g_lb_frame) {
            g_lb_frame = [[SigilLetterboxFrameController alloc] init];
        }
        [g_lb_frame configureDisplay:display_id
                             originX:origin_x
                             originY:origin_y
                               width:disp_w
                              height:disp_h
                               scale:scale
                              region:CGRectMake(x, y, w, h)
                             sharing:sharing ? YES : NO];
        [g_lb_frame show];
        return true;
    }
}

bool sigil_letterbox_frame_hide(void) {
    if (![NSThread isMainThread]) return false;
    @autoreleasepool {
        if (g_lb_frame) {
            [g_lb_frame hide];
        }
        return true;
    }
}

static id<SigilLetterboxSink> lb_make_sink(uint64_t session, uint32_t display_id,
                                           double origin_x, double origin_y,
                                           double disp_w, double disp_h, double scale,
                                           double w, double h, uint32_t mode, bool copy_deskpad) {
    if (mode == 0u) {
        return [[SigilLetterboxMirrorSink alloc] initWithSession:session
                                                       displayId:display_id
                                                     regionWidth:w
                                                    regionHeight:h];
    }
    if (mode == 1u) {
        NSString *err = nil;
        SigilLetterboxVirtualDisplaySink *vd = [[SigilLetterboxVirtualDisplaySink alloc]
            initWithSession:session
            sourceDisplayId:display_id
              sourceOriginX:origin_x
              sourceOriginY:origin_y
             sourceWidthPts:disp_w
            sourceHeightPts:disp_h
                regionWidth:w
               regionHeight:h
                      scale:scale
                copyDeskPad:(copy_deskpad ? YES : NO)
                      error:&err];
        if (!vd && err) {
            lb_enqueue_dict(@{@"kind": @"sink_failed", @"session": @(session), @"error": err}, false);
        }
        return vd;
    }
    return nil;
}

bool sigil_letterbox_share_start(uint64_t session, uint32_t display_id,
                                 double origin_x, double origin_y,
                                 double disp_w, double disp_h, double scale,
                                 double x, double y, double w, double h,
                                 uint32_t mode, bool copy_deskpad) {
    if (![NSThread isMainThread] || session == 0u || w <= 0.0 || h <= 0.0) return false;
    @autoreleasepool {
        id<SigilLetterboxSink> sink = lb_make_sink(session, display_id, origin_x, origin_y,
                                                   disp_w, disp_h, scale, w, h, mode, copy_deskpad);
        if (!sink) return false;
        [[SigilLetterboxCapture shared] startSession:session
                                           displayId:display_id
                                              region:CGRectMake(x, y, w, h)
                                               scale:scale
                                                sink:sink];
        return true;
    }
}

bool sigil_letterbox_share_switch_output(uint64_t session, uint32_t display_id,
                                         double origin_x, double origin_y,
                                         double disp_w, double disp_h, double scale,
                                         double x, double y, double w, double h,
                                         uint32_t mode, bool copy_deskpad) {
    (void)x;
    (void)y;
    if (![NSThread isMainThread] || session == 0u || w <= 0.0 || h <= 0.0) return false;
    @autoreleasepool {
        id<SigilLetterboxSink> sink = lb_make_sink(session, display_id, origin_x, origin_y,
                                                   disp_w, disp_h, scale, w, h, mode, copy_deskpad);
        if (!sink) return false;
        [[SigilLetterboxCapture shared] replaceSink:sink];
        return true;
    }
}

bool sigil_letterbox_share_update(uint64_t session, uint32_t display_id, double scale,
                                  double x, double y, double w, double h) {
    if (![NSThread isMainThread] || session == 0u || w <= 0.0 || h <= 0.0) return false;
    @autoreleasepool {
        [[SigilLetterboxCapture shared] updateSession:session
                                            displayId:display_id
                                               region:CGRectMake(x, y, w, h)
                                                scale:scale];
        return true;
    }
}

bool sigil_letterbox_share_stop(void) {
    if (![NSThread isMainThread]) return false;
    @autoreleasepool {
        [[SigilLetterboxCapture shared] stop];
        return true;
    }
}

int64_t sigil_letterbox_poll_event(uint8_t *out, uint64_t cap) {
    @autoreleasepool {
        NSData *item = nil;
        os_unfair_lock_lock(&g_lb_lock);
        if (g_lb_events && g_lb_events.count > 0) {
            item = g_lb_events[0];
            [g_lb_events removeObjectAtIndex:0];
        }
        os_unfair_lock_unlock(&g_lb_lock);
        if (!item) return 0;
        if ((uint64_t)item.length > cap) return -2;
        if (out && item.length > 0) {
            memcpy(out, item.bytes, item.length);
        }
        return (int64_t)item.length;
    }
}
