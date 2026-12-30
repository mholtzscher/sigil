// macOS rich clipboard write: one synchronous staging operation on
// a single private current collection (main thread only, no public
// handles). The first representation set lands on one main item:
// plain/html/png/custom data, the independent URL as an
// absoluteString under NSPasteboardTypeURL, and the first file URL
// as a file absoluteString under NSPasteboardTypeFileURL on that
// same item; additional files each get their own item. Commit
// clears the general pasteboard, writes the collection, and
// returns the new change count; abort only releases staging.
// Original code for Sigil; no clipboard restore, no reactivation.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#include <Carbon/Carbon.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>

static NSMutableArray<NSPasteboardItem *> *sigil_clipboard_items;
static NSPasteboardItem *sigil_clipboard_main_item;
static BOOL sigil_clipboard_main_has_file;

static void sigil_clipboard_reset(void) {
    sigil_clipboard_items = nil;
    sigil_clipboard_main_item = nil;
    sigil_clipboard_main_has_file = NO;
}

static NSPasteboardItem *sigil_clipboard_main(void) {
    if (!sigil_clipboard_items) {
        sigil_clipboard_items = [NSMutableArray array];
        sigil_clipboard_main_item = nil;
        sigil_clipboard_main_has_file = NO;
    }
    if (!sigil_clipboard_main_item) {
        sigil_clipboard_main_item = [[NSPasteboardItem alloc] init];
        [sigil_clipboard_items addObject:sigil_clipboard_main_item];
    }
    return sigil_clipboard_main_item;
}

static NSData *sigil_clipboard_data(const uint8_t *bytes, uint64_t len) {
    if (len == 0) return [NSData data];
    if (!bytes) return nil;
    return [NSData dataWithBytes:bytes length:(NSUInteger)len];
}

static NSString *sigil_clipboard_string(const uint8_t *bytes, uint64_t len) {
    if (len == 0) return @"";
    NSData *data = sigil_clipboard_data(bytes, len);
    if (!data) return nil;
    return [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
}

bool sigil_clipboard_begin(void) {
    if (![NSThread isMainThread]) return false;
    sigil_clipboard_reset();
    sigil_clipboard_items = [NSMutableArray array];
    return true;
}

bool sigil_clipboard_stage_text(const uint8_t *bytes, uint64_t len) {
    NSString *text = sigil_clipboard_string(bytes, len);
    if (!text) return false;
    return [sigil_clipboard_main() setString:text forType:NSPasteboardTypeString];
}

bool sigil_clipboard_stage_html(const uint8_t *bytes, uint64_t len) {
    NSData *data = sigil_clipboard_data(bytes, len);
    if (!data || data.length == 0) return false;
    return [sigil_clipboard_main() setData:data forType:NSPasteboardTypeHTML];
}

bool sigil_clipboard_stage_png(const uint8_t *bytes, uint64_t len) {
    NSData *data = sigil_clipboard_data(bytes, len);
    if (!data || data.length == 0) return false;
    return [sigil_clipboard_main() setData:data forType:NSPasteboardTypePNG];
}

bool sigil_clipboard_stage_file_url(const uint8_t *bytes, uint64_t len) {
    NSString *path = sigil_clipboard_string(bytes, len);
    if (!path || ![path hasPrefix:@"/"]) return false;
    NSURL *url = [NSURL fileURLWithPath:path];
    if (!url) return false;
    NSData *data = [url.absoluteString dataUsingEncoding:NSUTF8StringEncoding];
    if (!data) return false;
    NSPasteboardItem *main_item = sigil_clipboard_main();
    if (!sigil_clipboard_main_has_file) {
        if (![main_item setData:data forType:NSPasteboardTypeFileURL]) return false;
        sigil_clipboard_main_has_file = YES;
        return true;
    }
    NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
    if (![item setData:data forType:NSPasteboardTypeFileURL]) return false;
    [sigil_clipboard_items addObject:item];
    return true;
}

bool sigil_clipboard_stage_url(const uint8_t *bytes, uint64_t len) {
    NSString *text = sigil_clipboard_string(bytes, len);
    if (!text || text.length == 0) return false;
    NSURL *url = [NSURL URLWithString:text];
    if (!url || !url.scheme) return false;
    return [sigil_clipboard_main() setData:[url.absoluteString dataUsingEncoding:NSUTF8StringEncoding]
                                   forType:NSPasteboardTypeURL];
}

bool sigil_clipboard_stage_custom(const uint8_t *kind, uint64_t kind_len,
                                  const uint8_t *bytes, uint64_t len) {
    NSString *type = sigil_clipboard_string(kind, kind_len);
    NSData *data = sigil_clipboard_data(bytes, len);
    if (!type || type.length == 0 || !data || data.length == 0) return false;
    // MIME spellings are not UTIs: image/gif lands under UTTypeGIF.
    NSString *uti = [type isEqualToString:@"image/gif"] ? @"com.compuserve.gif" : type;
    return [sigil_clipboard_main() setData:data forType:uti];
}

uint64_t sigil_clipboard_commit(void) {
    NSArray<NSPasteboardItem *> *items = [sigil_clipboard_items copy];
    sigil_clipboard_reset();
    if (!items || items.count == 0) return 0;
    BOOL has_representations = NO;
    for (NSPasteboardItem *item in items) {
        if (item.types.count > 0) {
            has_representations = YES;
            break;
        }
    }
    if (!has_representations) return 0;
    // Own-write marker (private UTI; the Rune MIME spelling is not
    // a valid UTI on AppKit), added before clearing so captures
    // can recognize and skip our own writes. Aborts untouched.
    NSPasteboardItem *sigil_marker_item = items.firstObject;
    if (!sigil_marker_item
        || ![sigil_marker_item setData:[@"1" dataUsingEncoding:NSUTF8StringEncoding]
                              forType:@"com.mholtzscher.sigil.clipboard-write"]) {
        return 0;
    }
    NSPasteboard *pasteboard = [NSPasteboard generalPasteboard];
    [pasteboard clearContents];
    if (![pasteboard writeObjects:items]) return 0;
    NSInteger change_count = pasteboard.changeCount;
    if (change_count <= 0) return 0;
    return (uint64_t)change_count;
}

bool sigil_clipboard_abort(void) {
    sigil_clipboard_reset();
    return true;
}

int32_t sigil_clipboard_frontmost_pid(void) {
    pid_t pid = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    if (pid <= 0 || pid == getpid()) return 0;
    return (int32_t)pid;
}

uint64_t sigil_clipboard_change_count(void) {
    // Pooled so worker-thread callers (capture_snapshot's
    // post-read recheck) are safe without a surrounding pool.
    @autoreleasepool {
        NSInteger change_count = [NSPasteboard generalPasteboard].changeCount;
        if (change_count <= 0) return 0;
        return (uint64_t)change_count;
    }
}

bool sigil_clipboard_ax_trusted(bool prompt) {
    if (prompt) {
        NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt : @YES};
        return AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
    }
    return AXIsProcessTrusted();
}

bool sigil_clipboard_post_cmd_v(int32_t expected_pid, uint64_t expected_revision) {
    if (![NSThread isMainThread]) return false;
    if (expected_pid <= 0 || expected_pid == (int32_t)getpid()) return false;
    if (expected_revision == 0) return false;
    CGEventRef key_down = CGEventCreateKeyboardEvent(NULL, (CGKeyCode)kVK_ANSI_V, true);
    CGEventRef key_up = CGEventCreateKeyboardEvent(NULL, (CGKeyCode)kVK_ANSI_V, false);
    if (!key_down || !key_up) {
        if (key_down) CFRelease(key_down);
        if (key_up) CFRelease(key_up);
        return false;
    }
    CGEventSetFlags(key_down, kCGEventFlagMaskCommand);
    CGEventSetFlags(key_up, kCGEventFlagMaskCommand);
    BOOL still_valid = sigil_clipboard_frontmost_pid() == expected_pid
        && sigil_clipboard_change_count() == expected_revision
        && AXIsProcessTrusted();
    if (!still_valid) {
        CFRelease(key_down);
        CFRelease(key_up);
        return false;
    }
    CGEventPostToPid((pid_t)expected_pid, key_down);
    CGEventPostToPid((pid_t)expected_pid, key_up);
    CFRelease(key_down);
    CFRelease(key_up);
    return true;
}
