#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif

// Linux counterparts to the macOS-only services in mac/: unsupported
// capabilities fail closed. running_path is readlink("/proc/self/exe"),
// copied only whole (capacity 0 probes the length, a deleted target
// fails). A Linux cold open is manual; the runner suppresses the
// update-relaunch marker itself, so no launch watch is installed here.

#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <unistd.h>

#include "clipboard.h"

void sigil_appearance_shutdown(void);

#define SIGIL_EXE_PROBE_MIN 256u
#define SIGIL_EXE_PROBE_MAX (4u << 20)

uint64_t sigil_desktop_running_path(uint8_t *out, uint64_t capacity) {
    size_t size = SIGIL_EXE_PROBE_MIN;
    char *buf = NULL;
    ssize_t n;
    for (;;) {
        buf = (char *)malloc(size);
        if (!buf) return 0;
        n = readlink("/proc/self/exe", buf, size);
        if (n < 0) {
            free(buf);
            return 0;
        }
        if ((size_t)n < size) break;
        free(buf);
        buf = NULL;
        if (size >= SIGIL_EXE_PROBE_MAX) return 0;
        size *= 2;
    }
    size_t len = (size_t)n;
    static const char deleted_suffix[] = " (deleted)";
    if (len == 0 || (len >= sizeof(deleted_suffix) - 1 &&
                     memcmp(buf + len - (sizeof(deleted_suffix) - 1),
                            deleted_suffix, sizeof(deleted_suffix) - 1) == 0)) {
        free(buf);
        return 0;
    }
    if (capacity == 0) {
        free(buf);
        return (uint64_t)len;
    }
    if (!out || (uint64_t)len > capacity) {
        free(buf);
        return 0;
    }
    memcpy(out, buf, len);
    free(buf);
    return (uint64_t)len;
}

bool sigil_desktop_watch_launch(void) {
    return false;
}

bool sigil_desktop_manual_launch(void) {
    return true;
}

bool sigil_desktop_install(uint64_t host, uint32_t event_kind,
                           const uint8_t *icon_path, uint64_t icon_len,
                           const uint8_t *show_title, uint64_t show_len,
                           uint32_t id_show, uint32_t id_settings,
                           uint32_t id_finder, uint32_t id_quit) {
    (void)host;
    (void)event_kind;
    (void)icon_path;
    (void)icon_len;
    (void)show_title;
    (void)show_len;
    (void)id_show;
    (void)id_settings;
    (void)id_finder;
    (void)id_quit;
    return false;
}

bool sigil_desktop_set_show_title(const uint8_t *show_title, uint64_t show_len) {
    (void)show_title;
    (void)show_len;
    return false;
}

static bool sigil_use_wayland(void) {
    const char *display = getenv("WAYLAND_DISPLAY");
    if (display && *display != '\0') return true;
    const char *socket = getenv("WAYLAND_SOCKET");
    return socket && *socket != '\0';
}

uint64_t sigil_selection_publish(SigilClip *clip) {
    return sigil_use_wayland() ? sigil_wl_publish(clip) : sigil_x11_publish(clip);
}
uint64_t sigil_selection_revision(void) {
    return sigil_use_wayland() ? sigil_wl_revision() : sigil_x11_revision();
}
bool sigil_selection_read(uint64_t expected, bool explicit_text, SigilClip *out) {
    return sigil_use_wayland() ? sigil_wl_read(expected, explicit_text, out)
                               : sigil_x11_read(expected, explicit_text, out);
}

bool sigil_desktop_teardown(void) {
    sigil_x11_shutdown();
    sigil_wl_shutdown();
    sigil_appearance_shutdown();
    return false;
}

bool sigil_desktop_reopen_install(uint64_t host, uint32_t event_kind, uint32_t id) {
    (void)host;
    (void)event_kind;
    (void)id;
    return false;
}

bool sigil_desktop_reopen_remove(void) {
    return false;
}

uint32_t sigil_desktop_login_status(void) {
    return 4u;
}

uint32_t sigil_desktop_login_set(bool enabled) {
    (void)enabled;
    return 4u;
}

int64_t sigil_calendar_access(void) {
    return 5;
}

int64_t sigil_calendar_request_begin(uint64_t *token_out) {
    if (token_out) *token_out = 0;
    return -1;
}

int64_t sigil_calendar_request_poll(uint64_t token) {
    (void)token;
    return -1;
}

bool sigil_calendar_request_cancel(uint64_t token) {
    (void)token;
    return false;
}

int64_t sigil_calendar_events(int64_t from, int64_t until, uint8_t *out, uint64_t cap) {
    (void)from;
    (void)until;
    (void)out;
    (void)cap;
    return -1;
}

bool sigil_meeting_open(const uint8_t *url, uint64_t len) {
    (void)url;
    (void)len;
    return false;
}

// Linux reports no source app or frontmost pid, has no Accessibility
// trust to grant, and never sends synthetic input.
uint64_t sigil_capture_frontmost_bundle(uint8_t *buf, uint64_t cap) {
    (void)buf;
    (void)cap;
    return 0;
}

int32_t sigil_clipboard_frontmost_pid(void) {
    return 0;
}

bool sigil_clipboard_ax_trusted(bool prompt) {
    (void)prompt;
    return false;
}

bool sigil_clipboard_post_cmd_v(int32_t expected_pid, uint64_t expected_revision) {
    (void)expected_pid;
    (void)expected_revision;
    return false;
}
