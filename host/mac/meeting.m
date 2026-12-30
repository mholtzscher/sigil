// macOS 15+ in-process meeting opener. Stock Blood 0.0.26 has no
// NSWorkspace opener with a redacted failure, and spawning
// /usr/bin/open would expose the meeting URL (passcode included)
// in the child argv to every local process. This adapter instead
// calls -[NSWorkspace openURL:] directly, in-process, mirroring
// Rune's macOS openURL path: the synchronous BOOL form, no
// completion handler and no callbacks into Blood. The caller
// gets one bool: YES only when NSWorkspace accepted the URL.
// Every rejection, nil and exception fails closed as NO, and
// nothing is logged -- no URL, no error text, no exception detail.
//
// Defense in depth (MeetingOpener.Live checks the same rules in
// Blood before calling): the URL arrives as (bytes, len), the
// length is bounded, interior NUL/control/space/DEL/backslash
// bytes fail, the bytes must be valid UTF-8 (initWithBytes...
// returns nil otherwise, never a lossy repair), the form must
// be https://<authority> (hostless WHATWG oddities like
// https:///j/1 fail here even though NSURL would read a host
// into them), and the parsed NSURL must be absolute HTTPS with
// a host and no userinfo. Provider allowlisting stays in
// sigil_calendar; this adapter only enforces the transport shape.
#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#include <stdint.h>
#include <string.h>

#define SIGIL_MEETING_MAX_URL_BYTES 8192u

bool sigil_meeting_open(const uint8_t *url, uint64_t len) {
    @autoreleasepool {
        if (url == NULL || len == 0 || len > SIGIL_MEETING_MAX_URL_BYTES) {
            return NO;
        }
        for (uint64_t i = 0; i < len; i++) {
            uint8_t b = url[i];
            if (b == 0 || b <= 0x20 || b == 0x7f || b == '\\') {
                return NO;
            }
        }
        if (len <= 8) {
            return NO;
        }
        static const char sigil_meeting_prefix[] = "https://";
        for (uint64_t i = 0; i < 8; i++) {
            uint8_t b = url[i];
            if (b >= 'A' && b <= 'Z') {
                b = (uint8_t)(b + ('a' - 'A'));
            }
            if (b != (uint8_t)sigil_meeting_prefix[i]) {
                return NO;
            }
        }
        if (url[8] == '/' || url[8] == '?' || url[8] == '#') {
            return NO;
        }
        @try {
            NSString *text = [[NSString alloc] initWithBytes:url
                                                      length:(NSUInteger)len
                                                    encoding:NSUTF8StringEncoding];
            if (text == nil) {
                return NO;
            }
            NSURL *absolute = [NSURL URLWithString:text];
            if (absolute == nil) {
                return NO;
            }
            NSURLComponents *parts = [NSURLComponents componentsWithURL:absolute
                                                  resolvingAgainstBaseURL:NO];
            if (parts == nil || parts.scheme == nil ||
                [parts.scheme caseInsensitiveCompare:@"https"] != NSOrderedSame ||
                parts.host == nil || parts.host.length == 0 ||
                parts.user != nil || parts.password != nil) {
                return NO;
            }
            NSWorkspace *workspace = [NSWorkspace sharedWorkspace];
            if (workspace == nil) {
                return NO;
            }
            return [workspace openURL:absolute] ? YES : NO;
        } @catch (NSException *exception) {
            (void)exception;
            return NO;
        }
    }
}
