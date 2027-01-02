// macOS desktop gap: stock ui has no status item, login item, or
// reopen routing (shell_mac posts EV_REOPEN 19, but event_input and
// ui.app.Runner drop it). Actions post (event_kind, 0, a=id, 0).
// No delegate replacement or swizzling. Main thread only.
#import <AppKit/AppKit.h>
#import <ServiceManagement/ServiceManagement.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);

#define SIGIL_AEVT 0x61657674u
#define SIGIL_OAPP 0x6F617070u
#define SIGIL_RAPP 0x72617070u
#define SIGIL_PRDT 0x70726474u
#define SIGIL_LGIT 0x6C676974u

@interface SigilDesktopTarget : NSObject {
    uint64_t _host;
    uint32_t _event_kind;
    uint32_t _ids[4];
}
- (instancetype)initWithHost:(uint64_t)host eventKind:(uint32_t)event_kind ids:(const uint32_t *)ids;
- (void)sigilShow:(id)sender;
- (void)sigilSettings:(id)sender;
- (void)sigilFinder:(id)sender;
- (void)sigilQuit:(id)sender;
- (void)sigilTaggedAction:(id)sender;
@end

@implementation SigilDesktopTarget
- (instancetype)initWithHost:(uint64_t)host eventKind:(uint32_t)event_kind ids:(const uint32_t *)ids {
    self = [super init];
    if (self) {
        _host = host;
        _event_kind = event_kind;
        for (NSUInteger i = 0; i < 4; i++) _ids[i] = ids[i];
    }
    return self;
}
- (void)postAction:(NSUInteger)index {
    (void)blood_ui_post_event(_host, _event_kind, 0u, (int64_t)_ids[index], 0);
}
- (void)sigilShow:(id)sender { (void)sender; [self postAction:0]; }
- (void)sigilSettings:(id)sender { (void)sender; [self postAction:1]; }
- (void)sigilFinder:(id)sender { (void)sender; [self postAction:2]; }
- (void)sigilQuit:(id)sender { (void)sender; [self postAction:3]; }
- (void)sigilTaggedAction:(id)sender {
    if (![sender isKindOfClass:[NSMenuItem class]]) return;
    NSInteger tag = [(NSMenuItem *)sender tag];
    if (tag <= 0) return;
    (void)blood_ui_post_event(_host, _event_kind, 0u, (int64_t)(uint32_t)tag, 0);
}
@end

@interface SigilReopenTarget : NSObject {
    uint64_t _host;
    uint32_t _event_kind;
    uint32_t _id;
}
- (instancetype)initWithHost:(uint64_t)host eventKind:(uint32_t)event_kind id:(uint32_t)id;
- (void)sigilReopen:(NSAppleEventDescriptor *)event withReplyEvent:(NSAppleEventDescriptor *)reply;
@end

@implementation SigilReopenTarget
- (instancetype)initWithHost:(uint64_t)host eventKind:(uint32_t)event_kind id:(uint32_t)id {
    self = [super init];
    if (self) { _host = host; _event_kind = event_kind; _id = id; }
    return self;
}
- (void)sigilReopen:(NSAppleEventDescriptor *)event withReplyEvent:(NSAppleEventDescriptor *)reply {
    (void)event;
    (void)reply;
    (void)blood_ui_post_event(_host, _event_kind, 0u, (int64_t)_id, 0);
}
@end

static int sigil_launch_state; // 0 pending, 1 quiet, 2 manual

static BOOL sigil_manual_from_event(NSAppleEventDescriptor *event) {
    if (!event || [event eventClass] != SIGIL_AEVT || [event eventID] != SIGIL_OAPP) return NO;
    NSAppleEventDescriptor *desc = [event paramDescriptorForKeyword:SIGIL_PRDT];
    if (!desc) return YES;
    uint32_t code = [desc enumCodeValue];
    if (code == 0) code = [desc typeCodeValue];
    return code != SIGIL_LGIT;
}

@class SigilLaunchWatch;
static SigilLaunchWatch *sigil_launch_watch;

@interface SigilLaunchWatch : NSObject
- (void)sigilDidFinishLaunching:(NSNotification *)note;
@end

@implementation SigilLaunchWatch
- (void)sigilDidFinishLaunching:(NSNotification *)note {
    (void)note;
    if (sigil_launch_state != 0) return;
    NSAppleEventDescriptor *event = [[NSAppleEventManager sharedAppleEventManager] currentAppleEvent];
    sigil_launch_state = sigil_manual_from_event(event) ? 2 : 1;
    [[NSNotificationCenter defaultCenter] removeObserver:self];
    sigil_launch_watch = nil;
}
@end

static NSStatusItem *sigil_status_item;
static NSMenuItem *sigil_show_item;
static NSMenuItem *sigil_settings_item;
static NSMutableArray<NSMenuItem *> *sigil_letterbox_items;
static SigilDesktopTarget *sigil_desktop_target;
static SigilReopenTarget *sigil_reopen_target;

static NSString *sigil_string_from_bytes(const uint8_t *bytes, uint64_t length) {
    if (length == 0) return @"";
    if (!bytes) return nil;
    return [[NSString alloc] initWithBytes:bytes length:(NSUInteger)length encoding:NSUTF8StringEncoding];
}

static NSMenuItem *sigil_menu_item(NSString *title, SEL action, id target) {
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:action keyEquivalent:@""];
    item.target = target;
    return item;
}

bool sigil_desktop_install(uint64_t host, uint32_t event_kind,
                           const uint8_t *icon_path, uint64_t icon_len,
                           const uint8_t *show_title, uint64_t show_len,
                           uint32_t id_show, uint32_t id_settings, uint32_t id_finder, uint32_t id_quit) {
    if (![NSThread isMainThread] || host == 0u || sigil_status_item) return false;
    const uint32_t ids[4] = { id_show, id_settings, id_finder, id_quit };
    for (NSUInteger i = 0; i < 4; i++) {
        if (ids[i] == 0u) return false;
        for (NSUInteger j = i + 1; j < 4; j++) {
            if (ids[i] == ids[j]) return false;
        }
    }
    if (!icon_path || icon_len == 0u) return false;
    @autoreleasepool {
        NSString *icon_file = sigil_string_from_bytes(icon_path, icon_len);
        NSString *title = show_len == 0u ? @"Show Sigil" : sigil_string_from_bytes(show_title, show_len);
        if (!icon_file || [icon_file length] == 0 || !title) return false;
        NSImage *image = [[NSImage alloc] initWithContentsOfFile:icon_file];
        if (!image) return false;
        if (image.size.height > 0) {
            CGFloat scale = 22.0 / image.size.height;
            image.size = NSMakeSize(image.size.width * scale, 22.0);
        }

        SigilDesktopTarget *target = [[SigilDesktopTarget alloc] initWithHost:host eventKind:event_kind ids:ids];
        NSMenu *menu = [[NSMenu alloc] initWithTitle:@""];
        NSMenuItem *show = sigil_menu_item(title, @selector(sigilShow:), target);
        NSMenuItem *settings = sigil_menu_item(@"Settings…", @selector(sigilSettings:), target);
        [menu addItem:show];
        [menu addItem:settings];
        [menu addItem:[NSMenuItem separatorItem]];
        [menu addItem:sigil_menu_item(@"Show in Finder", @selector(sigilFinder:), target)];
        [menu addItem:[NSMenuItem separatorItem]];
        [menu addItem:sigil_menu_item(@"Quit Sigil", @selector(sigilQuit:), target)];

        NSStatusItem *item = [[NSStatusBar systemStatusBar] statusItemWithLength:NSVariableStatusItemLength];
        if (!item || !item.button) return false;
        item.button.image = image;
        item.button.toolTip = @"Sigil";
        item.menu = menu;

        sigil_status_item = item;
        sigil_show_item = show;
        sigil_settings_item = settings;
        sigil_letterbox_items = [NSMutableArray array];
        sigil_desktop_target = target;
        return true;
    }
}

static NSMenuItem *sigil_tagged_menu_item(NSString *title, uint32_t tag_id, id target) {
    NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:@selector(sigilTaggedAction:) keyEquivalent:@""];
    item.target = target;
    item.tag = (NSInteger)tag_id;
    return item;
}

bool sigil_desktop_set_letterbox_menu(bool enabled, bool sharing, bool frame_visible,
                                      uint32_t output_mode, bool copy_deskpad,
                                      uint32_t id_sharing, uint32_t id_frame,
                                      uint32_t id_p1080, uint32_t id_p720,
                                      uint32_t id_pleft, uint32_t id_pmiddle,
                                      uint32_t id_pcenter_half, uint32_t id_pright,
                                      uint32_t id_out_mirror, uint32_t id_out_virtual,
                                      uint32_t id_copy_deskpad) {
    if (![NSThread isMainThread] || !sigil_status_item || !sigil_status_item.menu || !sigil_settings_item || !sigil_desktop_target) {
        return false;
    }
    @autoreleasepool {
        NSMenu *menu = sigil_status_item.menu;
        for (NSMenuItem *existing in sigil_letterbox_items) {
            if ([menu indexOfItem:existing] != -1) {
                [menu removeItem:existing];
            }
        }
        [sigil_letterbox_items removeAllObjects];
        if (!enabled) {
            return true;
        }
        NSInteger anchor = [menu indexOfItem:sigil_settings_item];
        if (anchor < 0) return false;

        NSArray<NSMenuItem *> *presets = @[
            sigil_tagged_menu_item(@"1920\u00d71080 centered", id_p1080, sigil_desktop_target),
            sigil_tagged_menu_item(@"1280\u00d7720 centered", id_p720, sigil_desktop_target),
            sigil_tagged_menu_item(@"Left third", id_pleft, sigil_desktop_target),
            sigil_tagged_menu_item(@"Middle third", id_pmiddle, sigil_desktop_target),
            sigil_tagged_menu_item(@"Center half", id_pcenter_half, sigil_desktop_target),
            sigil_tagged_menu_item(@"Right third", id_pright, sigil_desktop_target),
        ];
        NSMenu *sizeMenu = [[NSMenu alloc] initWithTitle:@"Frame Size"];
        for (NSMenuItem *p in presets) {
            [sizeMenu addItem:p];
        }
        NSMenuItem *sizeRoot = [[NSMenuItem alloc] initWithTitle:@"Frame Size" action:nil keyEquivalent:@""];
        sizeRoot.submenu = sizeMenu;

        NSMenuItem *outMirror = sigil_tagged_menu_item(@"Mirror window", id_out_mirror, sigil_desktop_target);
        outMirror.state = (output_mode == 0u) ? NSControlStateValueOn : NSControlStateValueOff;
        NSMenuItem *outVirtual = sigil_tagged_menu_item(@"Virtual display", id_out_virtual, sigil_desktop_target);
        outVirtual.state = (output_mode == 1u) ? NSControlStateValueOn : NSControlStateValueOff;
        NSMenuItem *outDeskpad = sigil_tagged_menu_item(@"Copy DeskPad display settings", id_copy_deskpad, sigil_desktop_target);
        outDeskpad.state = copy_deskpad ? NSControlStateValueOn : NSControlStateValueOff;
        NSMenu *outputMenu = [[NSMenu alloc] initWithTitle:@"Output"];
        [outputMenu addItem:outMirror];
        [outputMenu addItem:outVirtual];
        [outputMenu addItem:[NSMenuItem separatorItem]];
        [outputMenu addItem:outDeskpad];
        NSMenuItem *outputRoot = [[NSMenuItem alloc] initWithTitle:@"Output" action:nil keyEquivalent:@""];
        outputRoot.submenu = outputMenu;

        NSMenuItem *header = [[NSMenuItem alloc] initWithTitle:(sharing ? @"Letterbox (Sharing)" : @"Letterbox") action:nil keyEquivalent:@""];
        header.enabled = NO;

        NSArray<NSMenuItem *> *items = @[
            [NSMenuItem separatorItem],
            header,
            sigil_tagged_menu_item(sharing ? @"Stop Sharing" : @"Start Sharing", id_sharing, sigil_desktop_target),
            sigil_tagged_menu_item(frame_visible ? @"Hide Frame" : @"Show Frame", id_frame, sigil_desktop_target),
            sizeRoot,
            outputRoot,
        ];
        NSInteger insertAt = anchor + 1;
        for (NSMenuItem *entry in items) {
            [menu insertItem:entry atIndex:insertAt];
            [sigil_letterbox_items addObject:entry];
            insertAt += 1;
        }
        return true;
    }
}

bool sigil_desktop_set_show_title(const uint8_t *show_title, uint64_t show_len) {
    if (![NSThread isMainThread] || !sigil_status_item || !sigil_show_item) return false;
    @autoreleasepool {
        NSString *title = show_len == 0u ? @"Show Sigil" : sigil_string_from_bytes(show_title, show_len);
        if (!title) return false;
        sigil_show_item.title = title;
        return true;
    }
}

bool sigil_desktop_teardown(void) {
    if (![NSThread isMainThread] || !sigil_status_item) return false;
    [[NSStatusBar systemStatusBar] removeStatusItem:sigil_status_item];
    sigil_status_item = nil;
    sigil_show_item = nil;
    sigil_settings_item = nil;
    sigil_letterbox_items = nil;
    sigil_desktop_target = nil;
    return true;
}

bool sigil_desktop_reopen_install(uint64_t host, uint32_t event_kind, uint32_t id) {
    if (![NSThread isMainThread] || host == 0u || id == 0u || sigil_reopen_target) return false;
    @autoreleasepool {
        SigilReopenTarget *target = [[SigilReopenTarget alloc] initWithHost:host eventKind:event_kind id:id];
        [[NSAppleEventManager sharedAppleEventManager] setEventHandler:target
                                                            andSelector:@selector(sigilReopen:withReplyEvent:)
                                                          forEventClass:SIGIL_AEVT
                                                           andEventID:SIGIL_RAPP];
        sigil_reopen_target = target;
        return true;
    }
}

bool sigil_desktop_reopen_remove(void) {
    if (![NSThread isMainThread] || !sigil_reopen_target) return false;
    [[NSAppleEventManager sharedAppleEventManager] removeEventHandlerForEventClass:SIGIL_AEVT andEventID:SIGIL_RAPP];
    sigil_reopen_target = nil;
    return true;
}

bool sigil_desktop_watch_launch(void) {
    if (![NSThread isMainThread] || sigil_launch_watch || sigil_launch_state != 0) return false;
    sigil_launch_watch = [[SigilLaunchWatch alloc] init];
    [[NSNotificationCenter defaultCenter] addObserver:sigil_launch_watch
                                             selector:@selector(sigilDidFinishLaunching:)
                                                 name:NSApplicationDidFinishLaunchingNotification
                                               object:nil];
    return true;
}

bool sigil_desktop_manual_launch(void) {
    return sigil_launch_state == 2;
}

static NSString *sigil_running_path_string(void) {
    NSBundle *bundle = [NSBundle mainBundle];
    NSString *exe = [bundle executablePath];
    if (!exe || [exe length] == 0) exe = [bundle bundlePath];
    if (!exe || [exe length] == 0) return nil;
    NSString *macos = [exe stringByDeletingLastPathComponent];
    NSString *contents = [macos stringByDeletingLastPathComponent];
    NSString *parent = [contents stringByDeletingLastPathComponent];
    if ([[macos lastPathComponent] isEqualToString:@"MacOS"] &&
        [[contents lastPathComponent] isEqualToString:@"Contents"] &&
        [[parent pathExtension] isEqualToString:@"app"]) {
        return parent;
    }
    return exe;
}

uint64_t sigil_desktop_running_path(uint8_t *out, uint64_t capacity) {
    @autoreleasepool {
        NSString *path = sigil_running_path_string();
        if (!path) return 0;
        NSUInteger needed = [path lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
        if (!out || capacity == 0) return (uint64_t)needed;
        if (needed == 0 || needed > capacity) return 0;
        return [path getBytes:out maxLength:(NSUInteger)capacity usedLength:NULL
                     encoding:NSUTF8StringEncoding options:0
                        range:NSMakeRange(0, [path length]) remainingRange:NULL]
                   ? (uint64_t)needed
                   : 0;
    }
}

// Login codes: 0 not found, 1 off, 2 requires approval, 3 on, 4 unavailable.
static BOOL sigil_in_app_bundle(void) {
    NSBundle *bundle = [NSBundle mainBundle];
    NSString *path = [bundle bundlePath];
    return path != nil && [[path pathExtension] isEqualToString:@"app"] && [bundle bundleIdentifier] != nil;
}

static uint32_t sigil_login_code(SMAppServiceStatus status) {
    switch (status) {
        case SMAppServiceStatusNotFound: return 0u;
        case SMAppServiceStatusNotRegistered: return 1u;
        case SMAppServiceStatusRequiresApproval: return 2u;
        case SMAppServiceStatusEnabled: return 3u;
        default: return 4u;
    }
}

uint32_t sigil_desktop_login_status(void) {
    @autoreleasepool {
        if (!sigil_in_app_bundle()) return 4u;
        return sigil_login_code([[SMAppService mainAppService] status]);
    }
}

uint32_t sigil_desktop_login_set(bool enabled) {
    @autoreleasepool {
        if (!sigil_in_app_bundle()) return 4u;
        SMAppService *service = [SMAppService mainAppService];
        NSError *error = nil;
        BOOL done = NO;
        @try {
            done = enabled ? [service registerAndReturnError:&error] : [service unregisterAndReturnError:&error];
        } @catch (NSException *exception) {
            (void)exception;
            return 4u;
        }
        if (!done || error) return 4u;
        return sigil_login_code([service status]);
    }
}

bool sigil_desktop_reduce_motion(void) {
    if (![NSThread isMainThread]) return true;
    @autoreleasepool {
        return [[NSWorkspace sharedWorkspace] accessibilityDisplayShouldReduceMotion];
    }
}
