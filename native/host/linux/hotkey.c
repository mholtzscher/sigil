#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif

// Exclusive X11 global hotkeys over a private XCB connection: checked
// root grabs for the registered keysym+modifiers (cmd = Mod4) plus
// CapsLock and discovered NumLock variants. A pump thread on the same
// connection posts presses to the Blood host inbox and is stopped and
// joined at the last unbind. Main thread only, like mac/hotkey.c.
// Wayland (display or socket) fails closed: no XWayland grabs.

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>
#include <xcb/xcb.h>

extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);

#define SIGIL_NUM_LOCK_KEYSYM 0xff7fu

typedef struct SigilHotkeyEntry {
    uint32_t id;
    uint32_t keysym;
    uint16_t modifiers;
    xcb_keycode_t keycode;
    uint64_t host;
    uint32_t event_kind;
} SigilHotkeyEntry;

static pthread_mutex_t sigil_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_t sigil_main_thread;
static SigilHotkeyEntry *sigil_entries;
static size_t sigil_count;
static size_t sigil_capacity;
static xcb_connection_t *sigil_conn;
static xcb_window_t sigil_root;
static uint16_t sigil_numlock_mask;
static xcb_get_keyboard_mapping_reply_t *sigil_mapping;
static xcb_keysym_t *sigil_keysyms;
static uint8_t sigil_per_keycode;
static xcb_keycode_t sigil_first_keycode;
static pthread_t sigil_pump;
static bool sigil_pump_active;
static atomic_bool sigil_pump_stop;
static int sigil_wake_read = -1;
static int sigil_wake_write = -1;

static void sigil_capture_main_thread(void) __attribute__((constructor));
static void sigil_capture_main_thread(void) {
    sigil_main_thread = pthread_self();
}

static bool sigil_on_main_thread(void) {
    return pthread_equal(pthread_self(), sigil_main_thread) != 0;
}

// Nonblocking write end: a full pipe means a wakeup is already pending.
static void sigil_wake_pump(void) {
    if (sigil_wake_write < 0) return;
    char wake = 1;
    ssize_t ignored;
    do {
        ignored = write(sigil_wake_write, &wake, 1);
    } while (ignored < 0 && errno == EINTR);
    (void)ignored;
}

static bool sigil_ensure_capacity(size_t needed) {
    if (sigil_count + needed <= sigil_capacity) return true;
    size_t next = sigil_capacity ? sigil_capacity : 8u;
    while (next < sigil_count + needed) next *= 2u;
    SigilHotkeyEntry *grown = realloc(sigil_entries, next * sizeof(*grown));
    if (!grown) return false;
    sigil_entries = grown;
    sigil_capacity = next;
    return true;
}

static size_t sigil_variants(uint16_t base, uint16_t out[4]) {
    const uint16_t extras[4] = {0u, (uint16_t)XCB_MOD_MASK_LOCK, sigil_numlock_mask,
                                (uint16_t)(XCB_MOD_MASK_LOCK | sigil_numlock_mask)};
    size_t n = 0;
    for (size_t i = 0; i < 4; i++) {
        uint16_t mods = (uint16_t)(base | extras[i]);
        bool seen = false;
        for (size_t j = 0; j < n; j++) seen = seen || out[j] == mods;
        if (!seen) out[n++] = mods;
    }
    return n;
}

static void sigil_post_press(const xcb_key_press_event_t *event) {
    uint16_t normalized = (uint16_t)(event->state & ~(uint16_t)(XCB_MOD_MASK_LOCK | sigil_numlock_mask));
    uint64_t host = 0;
    uint32_t event_kind = 0;
    uint32_t id = 0;
    pthread_mutex_lock(&sigil_lock);
    for (size_t i = 0; i < sigil_count; i++) {
        if (sigil_entries[i].keycode == event->detail && sigil_entries[i].modifiers == normalized) {
            host = sigil_entries[i].host;
            event_kind = sigil_entries[i].event_kind;
            id = sigil_entries[i].id;
            break;
        }
    }
    pthread_mutex_unlock(&sigil_lock);
    if (id != 0u) (void)blood_ui_post_event(host, event_kind, 0u, (int64_t)id, 0);
}

static void *sigil_pump_main(void *unused) {
    (void)unused;
    while (!atomic_load(&sigil_pump_stop)) {
        struct pollfd fds[2] = {
            {xcb_get_file_descriptor(sigil_conn), POLLIN, 0},
            {sigil_wake_read, POLLIN, 0},
        };
        int ready = poll(fds, 2, -1);
        if (ready < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (fds[1].revents & POLLIN) {
            char drain[64];
            ssize_t n;
            do {
                n = read(sigil_wake_read, drain, sizeof(drain));
            } while (n > 0 || (n < 0 && errno == EINTR));
        }
        if (atomic_load(&sigil_pump_stop)) break;
        xcb_generic_event_t *event;
        while (!atomic_load(&sigil_pump_stop) && (event = xcb_poll_for_event(sigil_conn)) != NULL) {
            if (event->response_type == XCB_KEY_PRESS) {
                sigil_post_press((const xcb_key_press_event_t *)event);
            }
            free(event);
        }
        if (xcb_connection_has_error(sigil_conn)) break;
    }
    return NULL;
}

static void sigil_close_connection_locked(void) {
    if (sigil_wake_read >= 0) close(sigil_wake_read);
    if (sigil_wake_write >= 0) close(sigil_wake_write);
    sigil_wake_read = -1;
    sigil_wake_write = -1;
    free(sigil_mapping);
    sigil_mapping = NULL;
    sigil_keysyms = NULL;
    if (sigil_conn) xcb_disconnect(sigil_conn);
    sigil_conn = NULL;
    sigil_root = 0;
    sigil_numlock_mask = 0u;
}

// Caller holds the lock; the join happens outside it so a pump busy
// copying an entry (or draining a flood) can finish and exit.
static void sigil_stop_pump_locked(void) {
    if (sigil_pump_active) {
        atomic_store(&sigil_pump_stop, true);
        sigil_wake_pump();
        pthread_mutex_unlock(&sigil_lock);
        pthread_join(sigil_pump, NULL);
        pthread_mutex_lock(&sigil_lock);
        sigil_pump_active = false;
    }
    sigil_close_connection_locked();
}

static bool sigil_set_nonblock_cloexec(int fd) {
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0 || fcntl(fd, F_SETFL, flags | O_NONBLOCK) != 0) return false;
    int fdflags = fcntl(fd, F_GETFD, 0);
    return fdflags >= 0 && fcntl(fd, F_SETFD, fdflags | FD_CLOEXEC) == 0;
}

static bool sigil_ensure_connected_locked(void) {
    if (sigil_conn) return true;
    const char *wayland_display = getenv("WAYLAND_DISPLAY");
    const char *wayland_socket = getenv("WAYLAND_SOCKET");
    if ((wayland_display && wayland_display[0] != '\0') ||
        (wayland_socket && wayland_socket[0] != '\0')) {
        return false;
    }
    int wake[2] = {-1, -1};
    if (pipe(wake) != 0 || !sigil_set_nonblock_cloexec(wake[0]) || !sigil_set_nonblock_cloexec(wake[1])) {
        if (wake[0] >= 0) close(wake[0]);
        if (wake[1] >= 0) close(wake[1]);
        return false;
    }
    sigil_wake_read = wake[0];
    sigil_wake_write = wake[1];
    int screen = 0;
    sigil_conn = xcb_connect(NULL, &screen);
    if (!sigil_conn || xcb_connection_has_error(sigil_conn)) {
        sigil_close_connection_locked();
        return false;
    }
    const xcb_setup_t *setup = xcb_get_setup(sigil_conn);
    xcb_screen_iterator_t screens = xcb_setup_roots_iterator(setup);
    for (int i = 0; i < screen && screens.rem > 0; i++) xcb_screen_next(&screens);
    if (screens.rem <= 0) {
        sigil_close_connection_locked();
        return false;
    }
    sigil_root = screens.data->root;
    sigil_first_keycode = setup->min_keycode;
    uint8_t count = (uint8_t)(setup->max_keycode - setup->min_keycode + 1u);
    xcb_generic_error_t *error = NULL;
    sigil_mapping = xcb_get_keyboard_mapping_reply(
        sigil_conn, xcb_get_keyboard_mapping(sigil_conn, sigil_first_keycode, count), &error);
    free(error);
    if (!sigil_mapping || xcb_connection_has_error(sigil_conn)) {
        sigil_close_connection_locked();
        return false;
    }
    sigil_keysyms = xcb_get_keyboard_mapping_keysyms(sigil_mapping);
    sigil_per_keycode = sigil_mapping->keysyms_per_keycode;
    if (sigil_per_keycode == 0) {
        sigil_close_connection_locked();
        return false;
    }
    // NumLock is whichever modifier row owns its column-0 keycode.
    xcb_keycode_t numlock_keycode = 0;
    int total = xcb_get_keyboard_mapping_keysyms_length(sigil_mapping);
    for (int i = 0; i < total; i += sigil_per_keycode) {
        if (sigil_keysyms[i] == SIGIL_NUM_LOCK_KEYSYM) {
            numlock_keycode = (xcb_keycode_t)(sigil_first_keycode + i / sigil_per_keycode);
        }
    }
    if (numlock_keycode != 0) {
        xcb_get_modifier_mapping_reply_t *mods = xcb_get_modifier_mapping_reply(
            sigil_conn, xcb_get_modifier_mapping(sigil_conn), &error);
        free(error);
        if (mods) {
            xcb_keycode_t *codes = xcb_get_modifier_mapping_keycodes(mods);
            for (size_t row = 0; row < 8; row++) {
                for (size_t col = 0; col < mods->keycodes_per_modifier; col++) {
                    if (codes[row * mods->keycodes_per_modifier + col] == numlock_keycode) {
                        sigil_numlock_mask = (uint16_t)(1u << row);
                    }
                }
            }
            free(mods);
        }
    }
    atomic_store(&sigil_pump_stop, false);
    if (pthread_create(&sigil_pump, NULL, sigil_pump_main, NULL) != 0) {
        sigil_close_connection_locked();
        return false;
    }
    sigil_pump_active = true;
    return true;
}

bool sigil_hotkey_bind(uint64_t host, uint32_t event_kind, uint32_t id, uint32_t key_code,
                       bool cmd, bool ctrl, bool alt, bool shift) {
    if (!sigil_on_main_thread()) return false;
    if (host == 0u || id == 0u) return false;
    const uint16_t modifiers = (uint16_t)((cmd ? XCB_MOD_MASK_4 : 0u) | (ctrl ? XCB_MOD_MASK_CONTROL : 0u) |
                                          (alt ? XCB_MOD_MASK_1 : 0u) | (shift ? XCB_MOD_MASK_SHIFT : 0u));
    pthread_mutex_lock(&sigil_lock);
    for (size_t i = 0; i < sigil_count; i++) {
        if (sigil_entries[i].id == id ||
            (sigil_entries[i].keysym == key_code && sigil_entries[i].modifiers == modifiers)) {
            pthread_mutex_unlock(&sigil_lock);
            return false;
        }
    }
    bool failed = !sigil_ensure_connected_locked();
    // Column 0 (unshifted) only: a shifted-column match could grab an
    // unrelated key on this layout, so it never registers.
    xcb_keycode_t keycodes[256];
    size_t keycode_count = 0;
    uint16_t variants[4];
    size_t variant_count = 0;
    size_t done_keycodes = 0;
    size_t done_variants = 0;
    if (!failed) {
        int total = xcb_get_keyboard_mapping_keysyms_length(sigil_mapping);
        for (int i = 0; i < total; i += sigil_per_keycode) {
            if (sigil_keysyms[i] == key_code && keycode_count < 256) {
                keycodes[keycode_count++] =
                    (xcb_keycode_t)(sigil_first_keycode + i / sigil_per_keycode);
            }
        }
        failed = keycode_count == 0 || !sigil_ensure_capacity(keycode_count);
    }
    if (!failed) {
        for (size_t i = 0; i < sigil_count && !failed; i++) {
            for (size_t j = 0; j < keycode_count; j++) {
                if (sigil_entries[i].keycode == keycodes[j] && sigil_entries[i].modifiers == modifiers) {
                    failed = true;
                }
            }
        }
    }
    if (!failed) {
        variant_count = sigil_variants(modifiers, variants);
        for (size_t i = 0; i < keycode_count && !failed; i++) {
            for (size_t v = 0; v < variant_count; v++) {
                xcb_void_cookie_t cookie = xcb_grab_key_checked(
                    sigil_conn, 0, sigil_root, variants[v], keycodes[i],
                    XCB_GRAB_MODE_ASYNC, XCB_GRAB_MODE_ASYNC);
                xcb_generic_error_t *error = xcb_request_check(sigil_conn, cookie);
                if (error || xcb_connection_has_error(sigil_conn)) {
                    free(error);
                    done_keycodes = i;
                    done_variants = v;
                    failed = true;
                    break;
                }
            }
            if (!failed) done_keycodes = i + 1;
        }
    }
    if (failed) {
        // Ungrab exactly the completed prefix of this bind.
        for (size_t i = 0; i < done_keycodes; i++) {
            for (size_t v = 0; v < variant_count; v++) {
                xcb_ungrab_key(sigil_conn, keycodes[i], sigil_root, variants[v]);
            }
        }
        for (size_t v = 0; v < done_variants; v++) {
            xcb_ungrab_key(sigil_conn, keycodes[done_keycodes], sigil_root, variants[v]);
        }
        if (sigil_conn && variant_count > 0) (void)xcb_flush(sigil_conn);
        if (sigil_conn) sigil_wake_pump();
        if (sigil_count == 0 && sigil_conn) sigil_stop_pump_locked();
        pthread_mutex_unlock(&sigil_lock);
        return false;
    }
    for (size_t i = 0; i < keycode_count; i++) {
        SigilHotkeyEntry *entry = &sigil_entries[sigil_count++];
        entry->id = id;
        entry->keysym = key_code;
        entry->modifiers = modifiers;
        entry->keycode = keycodes[i];
        entry->host = host;
        entry->event_kind = event_kind;
    }
    (void)xcb_flush(sigil_conn);
    // request_check may have read events into XCB's queue where the
    // socket no longer looks readable; wake the pump to drain them.
    sigil_wake_pump();
    pthread_mutex_unlock(&sigil_lock);
    return true;
}

bool sigil_hotkey_unbind(uint32_t id) {
    if (!sigil_on_main_thread()) return false;
    if (id == 0u) return false;
    pthread_mutex_lock(&sigil_lock);
    bool found = false;
    for (size_t i = 0; i < sigil_count; i++) {
        if (sigil_entries[i].id != id) continue;
        found = true;
        uint16_t variants[4];
        size_t variant_count = sigil_variants(sigil_entries[i].modifiers, variants);
        for (size_t v = 0; v < variant_count; v++) {
            xcb_ungrab_key(sigil_conn, sigil_entries[i].keycode, sigil_root, variants[v]);
        }
    }
    if (!found) {
        pthread_mutex_unlock(&sigil_lock);
        return false;
    }
    (void)xcb_flush(sigil_conn);
    size_t kept = 0;
    for (size_t i = 0; i < sigil_count; i++) {
        if (sigil_entries[i].id != id) sigil_entries[kept++] = sigil_entries[i];
    }
    sigil_count = kept;
    if (sigil_count == 0) sigil_stop_pump_locked();
    pthread_mutex_unlock(&sigil_lock);
    return true;
}
