// Option-hold preview gap: stock shell_mac dequeues FlagsChanged
// with dequeue:YES and handles it itself, so local monitors never
// see modifier presses. This subclass observes the same dequeued
// batch (super called once, event returned unchanged) between
// preview_begin/preview_end only. No tap, swizzle, or extra events.
#import <AppKit/AppKit.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

// Pure per-batch status (no ObjC types), for synthetic testing:
// 0 none, 1 fresh Option alone still held, 2 cancel (sticky).
#define SIGIL_PREVIEW_CMD 0x100000u
#define SIGIL_PREVIEW_CTRL 0x40000u
#define SIGIL_PREVIEW_ALT 0x80000u
#define SIGIL_PREVIEW_SHIFT 0x20000u

typedef struct {
    bool active;
    bool prior_alt;
    bool seen;
    int status;
    uint32_t prev_flags;
    double x, y, w, h, height;
    int64_t key_window;
} SigilPreviewState;

typedef struct {
    uint32_t kind; // 0 flags, 1 keydown, 2 pointerdown, 3 wheel
    uint32_t flags;
    uint16_t key_code; // flags events only
    double x, y;
    int64_t window; // 0 = nil window (falls back to key panel)
} SigilPreviewInput;

static bool sigil_preview_alone(uint32_t flags) {
    return (flags & (SIGIL_PREVIEW_CMD | SIGIL_PREVIEW_CTRL | SIGIL_PREVIEW_SHIFT)) == 0;
}

static void sigil_preview_begin_state(SigilPreviewState *state, bool eligible,
                                      double x, double y, double w, double h, double height,
                                      int64_t key_window, uint32_t flags_now) {
    memset(state, 0, sizeof(*state));
    state->active = eligible;
    state->prior_alt = (flags_now & SIGIL_PREVIEW_ALT) != 0;
    state->prev_flags = flags_now;
    state->x = x;
    state->y = y;
    state->w = w;
    state->h = h;
    state->height = height;
    state->key_window = key_window;
}

static void sigil_preview_observe(SigilPreviewState *state, SigilPreviewInput in) {
    if (!state->active || state->status == 2) return;
    if (in.window != 0 && in.window != state->key_window) {
        state->status = 2;
        return;
    }
    bool first = !state->seen;
    state->seen = true;
    switch (in.kind) {
        case 0: { // FlagsChanged: only a first, fresh, alone Option press qualifies
            bool fresh = first && !state->prior_alt &&
                         (in.key_code == 58u || in.key_code == 61u) &&
                         (in.flags & SIGIL_PREVIEW_ALT) != 0 && sigil_preview_alone(in.flags);
            state->status = fresh ? 1 : 2;
            state->prev_flags = in.flags;
            break;
        }
        case 1: // keydown
        case 2: // pointerdown
            state->status = 2;
            break;
        case 3: { // wheel: outside cancels, inside preserves
            double top_y = state->height - in.y;
            bool inside = in.x >= state->x && in.x <= state->x + state->w &&
                          top_y >= state->y && top_y <= state->y + state->h;
            if (!inside) state->status = 2;
            break;
        }
        default:
            break;
    }
}

static uint32_t sigil_preview_finish(SigilPreviewState *state, uint32_t flags_now,
                                     int64_t key_window_now, bool key_panel_visible) {
    if (!state->active) return 0u;
    if (state->status == 2 || !key_panel_visible || key_window_now != state->key_window) return 2u;
    // A hold can span many polls. Recheck it even after a passive
    // scroll or a turn with no delivered modifier event.
    if (state->prior_alt || state->status == 1) {
        // A physical Option event can carry device bits absent from the current flags.
        uint32_t changed = (flags_now ^ state->prev_flags) & NSEventModifierFlagDeviceIndependentFlagsMask;
        if (changed || !(flags_now & SIGIL_PREVIEW_ALT) ||
            !sigil_preview_alone(flags_now)) return 2u;
    }
    return (uint32_t)state->status;
}

@interface SigilApplication : NSApplication {
    SigilPreviewState _preview;
    bool _observing;
}
- (bool)sigil_begin:(bool)enabled x:(double)x y:(double)y w:(double)w h:(double)h;
- (uint32_t)sigil_end;
- (void)sigil_observe:(NSEvent *)event;
@end

@implementation SigilApplication
- (NSEvent *)nextEventMatchingMask:(NSEventMask)mask untilDate:(NSDate *)date inMode:(NSRunLoopMode)mode dequeue:(BOOL)dequeue {
    NSEvent *event = [super nextEventMatchingMask:mask untilDate:date inMode:mode dequeue:dequeue];
    if (event && dequeue && _observing) {
        [self sigil_observe:event];
    }
    return event;
}

- (void)sigil_observe:(NSEvent *)event {
    SigilPreviewInput in;
    memset(&in, 0, sizeof(in));
    in.flags = (uint32_t)[event modifierFlags];
    in.window = [event window] ? (int64_t)[[event window] windowNumber] : 0;
    switch ([event type]) {
        case NSEventTypeFlagsChanged:
            in.kind = 0;
            in.key_code = (uint16_t)[event keyCode]; // flags events only
            break;
        case NSEventTypeKeyDown:
            in.kind = 1;
            break;
        case NSEventTypeLeftMouseDown:
        case NSEventTypeRightMouseDown:
        case NSEventTypeOtherMouseDown:
            in.kind = 2;
            break;
        case NSEventTypeScrollWheel: {
            NSPoint point = [event locationInWindow]; // wheel only
            in.kind = 3;
            in.x = point.x;
            in.y = point.y;
            break;
        }
        default:
            return;
    }
    sigil_preview_observe(&_preview, in);
}

- (bool)sigil_begin:(bool)enabled x:(double)x y:(double)y w:(double)w h:(double)h {
    if (!enabled) {
        _observing = false;
        memset(&_preview, 0, sizeof(_preview));
        return false;
    }
    NSWindow *key = [NSApp keyWindow];
    bool eligible = key && [key isKindOfClass:[NSPanel class]] && [key isVisible];
    double height = eligible ? [key contentRectForFrameRect:[key frame]].size.height : 0;
    sigil_preview_begin_state(&_preview, eligible, x, y, w, h, height,
                             eligible ? (int64_t)[key windowNumber] : 0,
                             (uint32_t)[NSEvent modifierFlags]);
    _observing = eligible;
    return eligible;
}

- (uint32_t)sigil_end {
    if (!_observing) return 0u;
    _observing = false;
    NSWindow *key = [NSApp keyWindow];
    bool key_ok = key && [key isKindOfClass:[NSPanel class]] && [key isVisible];
    return sigil_preview_finish(&_preview, (uint32_t)[NSEvent modifierFlags],
                                key_ok ? (int64_t)[key windowNumber] : -1, key_ok);
}
@end

static SigilApplication *sigil_preview_app(void) {
    return [NSApp isKindOfClass:[SigilApplication class]] ? (SigilApplication *)NSApp : nil;
}

bool sigil_preview_install(void) {
    if (![NSThread isMainThread]) return false;
    if (NSApp && ![NSApp isKindOfClass:[SigilApplication class]]) return false;
    if (!NSApp) {
        (void)[SigilApplication sharedApplication];
    }
    return [NSApp isKindOfClass:[SigilApplication class]];
}

bool sigil_preview_begin(bool enabled, double x, double y, double w, double h) {
    if (![NSThread isMainThread]) return false;
    SigilApplication *app = sigil_preview_app();
    if (!app) return false;
    return [app sigil_begin:enabled x:x y:y w:w h:h];
}

uint32_t sigil_preview_end(void) {
    if (![NSThread isMainThread]) return 0u;
    SigilApplication *app = sigil_preview_app();
    if (!app) return 0u;
    return [app sigil_end];
}
