#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif

// X11 CLIPBOARD selection owner and reader over XCB + XFixes. A
// dedicated connection owns the published clip and serves transfers
// (INCR past 1 MiB) from its pump thread; XFixes owner notifications
// drive a monotonic revision. Reads use a fresh connection per call
// on the caller's thread: preflight TARGETS, choose types before any
// data, then fetch only while owner and revision stay unchanged.

#include "clipboard.h"
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <xcb/xcb.h>
#include <xcb/xcbext.h>
#include <xcb/xfixes.h>

#define SIGIL_INCR_THRESHOLD (1u << 20)
#define SIGIL_INCR_CHUNK (256u << 10)
#define SIGIL_READ_TIMEOUT_MS 2000u
#define SIGIL_ATOM_NAME_MAX 256u
#define SIGIL_TARGETS_MAX_BYTES (64u << 10)

static pthread_mutex_t sigil_lock = PTHREAD_MUTEX_INITIALIZER;
static _Atomic uint64_t sigil_revision;
static _Atomic uint32_t sigil_own_window;

static xcb_connection_t *sigil_conn;
static xcb_window_t sigil_root;
static uint8_t sigil_xfixes_event_base;
static xcb_atom_t sigil_a_clipboard;
static xcb_atom_t sigil_a_targets;
static xcb_atom_t sigil_a_incr;
static xcb_atom_t sigil_a_timestamp;
static SigilClip sigil_owned;
static bool sigil_owned_valid;
static uint32_t sigil_owner_sequence;
static uint32_t sigil_owner_timestamp;

static pthread_t sigil_pump;
static bool sigil_pump_active;
static atomic_bool sigil_pump_stop;
static int sigil_wake_read = -1;
static int sigil_wake_write = -1;

// One INCR transfer (pump thread); fields touched under sigil_lock.
static bool sigil_incr_active;
static xcb_window_t sigil_incr_requestor;
static xcb_atom_t sigil_incr_property;
static xcb_atom_t sigil_incr_target;
static const uint8_t *sigil_incr_data;
static size_t sigil_incr_len;
static size_t sigil_incr_offset;
static uint64_t sigil_incr_deadline_ms;

// Pump-only atom-name cache for served TARGETS.
static char *sigil_atom_names[16];
static xcb_atom_t sigil_atom_ids[16];
static size_t sigil_atom_count;

static void sigil_secure_wipe(void *p, size_t n) {
    if (!p) return;
    volatile uint8_t *v = (volatile uint8_t *)p;
    for (size_t i = 0; i < n; i++) v[i] = 0;
}

static uint64_t sigil_now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000u + (uint64_t)ts.tv_nsec / 1000000u;
}

static void sigil_wake_pump(void) {
    if (sigil_wake_write < 0) return;
    char wake = 1;
    ssize_t ignored;
    do {
        ignored = write(sigil_wake_write, &wake, 1);
    } while (ignored < 0 && errno == EINTR);
    (void)ignored;
}

static uint64_t sigil_bump_revision(void) {
    return atomic_fetch_add(&sigil_revision, 1) + 1;
}

static bool sigil_set_nonblock_cloexec(int fd) {
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0 || fcntl(fd, F_SETFL, flags | O_NONBLOCK) != 0) return false;
    int fdflags = fcntl(fd, F_GETFD, 0);
    return fdflags >= 0 && fcntl(fd, F_SETFD, fdflags | FD_CLOEXEC) == 0;
}

static bool sigil_intern(xcb_connection_t *conn, const char *name, xcb_atom_t *out) {
    xcb_intern_atom_reply_t *reply =
        xcb_intern_atom_reply(conn, xcb_intern_atom(conn, 0, (uint16_t)strlen(name), name), NULL);
    if (!reply) return false;
    *out = reply->atom;
    free(reply);
    return *out != XCB_ATOM_NONE;
}

static xcb_atom_t sigil_intern_cached(const char *name) {
    for (size_t i = 0; i < sigil_atom_count; i++) {
        if (strcmp(sigil_atom_names[i], name) == 0) return sigil_atom_ids[i];
    }
    xcb_atom_t atom = XCB_ATOM_NONE;
    if (!sigil_intern(sigil_conn, name, &atom)) return XCB_ATOM_NONE;
    if (sigil_atom_count >= 16) return atom;
    char *copy = malloc(strlen(name) + 1);
    if (!copy) return atom;
    strcpy(copy, name);
    sigil_atom_names[sigil_atom_count] = copy;
    sigil_atom_ids[sigil_atom_count] = atom;
    sigil_atom_count++;
    return atom;
}

static char *sigil_atom_name_dup(xcb_atom_t atom) {
    xcb_get_atom_name_reply_t *reply =
        xcb_get_atom_name_reply(sigil_conn, xcb_get_atom_name(sigil_conn, atom), NULL);
    if (!reply) return NULL;
    int len = xcb_get_atom_name_name_length(reply);
    char *name = NULL;
    if (len >= 0 && (size_t)len <= SIGIL_ATOM_NAME_MAX) {
        name = malloc((size_t)len + 1);
        if (name) {
            memcpy(name, xcb_get_atom_name_name(reply), (size_t)len);
            name[len] = '\0';
        }
    }
    free(reply);
    return name;
}

static void sigil_send_notify(xcb_window_t requestor, const xcb_selection_request_event_t *req,
                              xcb_atom_t property) {
    xcb_selection_notify_event_t notify;
    memset(&notify, 0, sizeof(notify));
    notify.response_type = XCB_SELECTION_NOTIFY;
    notify.time = req->time;
    notify.requestor = requestor;
    notify.selection = req->selection;
    notify.target = req->target;
    notify.property = property;
    xcb_send_event(sigil_conn, 0, requestor, 0, (const char *)&notify);
    (void)xcb_flush(sigil_conn);
}

// Compare under the same lock as the ownership change. An event can
// already be in the pump's hands when a new publication acquires it.
static bool sigil_stale_locked(uint32_t full_sequence) {
    return (int32_t)(full_sequence - sigil_owner_sequence) < 0;
}

static void sigil_handle_request(const xcb_selection_request_event_t *req, uint32_t full_sequence) {
    xcb_atom_t reply_property = req->property;
    bool served = false;
    pthread_mutex_lock(&sigil_lock);
    if (!sigil_stale_locked(full_sequence) && req->selection == sigil_a_clipboard &&
        req->owner == atomic_load(&sigil_own_window) &&
        sigil_owned_valid) {
        if (req->target == sigil_a_targets) {
            if (reply_property == XCB_ATOM_NONE) reply_property = req->target;
            const char *names[10];
            size_t want = sigil_clip_offered_mimes(&sigil_owned, names, 10);
            xcb_atom_t atoms[11];
            size_t count = 0;
            atoms[count++] = sigil_a_targets;
            for (size_t i = 0; i < want && count < 11; i++) {
                xcb_atom_t atom = sigil_intern_cached(names[i]);
                if (atom != XCB_ATOM_NONE) atoms[count++] = atom;
            }
            xcb_change_property(sigil_conn, XCB_PROP_MODE_REPLACE, req->requestor, reply_property,
                                XCB_ATOM_ATOM, 32, (uint32_t)count, atoms);
            served = true;
        } else if (req->target == sigil_a_timestamp && sigil_owner_timestamp != 0 &&
                   reply_property != XCB_ATOM_NONE) {
            uint32_t stamp = sigil_owner_timestamp;
            xcb_change_property(sigil_conn, XCB_PROP_MODE_REPLACE, req->requestor, reply_property,
                                sigil_a_timestamp, 32, 1, &stamp);
            served = true;
        } else if (!sigil_incr_active && reply_property != XCB_ATOM_NONE) {
            char *name = sigil_atom_name_dup(req->target);
            SigilBytes slice;
            memset(&slice, 0, sizeof(slice));
            if (name && sigil_clip_slice_for_mime(&sigil_owned, name, &slice)) {
                if (slice.len > SIGIL_INCR_THRESHOLD) {
                    uint32_t total = (uint32_t)slice.len;
                    xcb_change_property(sigil_conn, XCB_PROP_MODE_REPLACE, req->requestor,
                                        reply_property, sigil_a_incr, 32, 1, &total);
                    uint32_t mask = XCB_EVENT_MASK_PROPERTY_CHANGE;
                    uint32_t values[1] = {mask};
                    xcb_change_window_attributes(sigil_conn, req->requestor, XCB_CW_EVENT_MASK, values);
                    sigil_incr_active = true;
                    sigil_incr_requestor = req->requestor;
                    sigil_incr_property = reply_property;
                    sigil_incr_target = req->target;
                    sigil_incr_data = slice.data;
                    sigil_incr_len = slice.len;
                    sigil_incr_offset = 0;
                    sigil_incr_deadline_ms = sigil_now_ms() + 5000u;
                } else {
                    xcb_change_property(sigil_conn, XCB_PROP_MODE_REPLACE, req->requestor,
                                        reply_property, req->target, 8, (uint32_t)slice.len, slice.data);
                }
                served = true;
            }
            free(name);
        }
    }
    pthread_mutex_unlock(&sigil_lock);
    sigil_send_notify(req->requestor, req, served ? reply_property : XCB_ATOM_NONE);
}

static void sigil_incr_end_locked(void) {
    if (!sigil_incr_active) return;
    if (sigil_conn) {
        uint32_t zero = 0;
        xcb_change_window_attributes(sigil_conn, sigil_incr_requestor, XCB_CW_EVENT_MASK, &zero);
    }
    sigil_incr_active = false;
}

static void sigil_handle_incr_notify(const xcb_property_notify_event_t *event) {
    if (event->state != XCB_PROPERTY_DELETE) return;
    pthread_mutex_lock(&sigil_lock);
    if (sigil_incr_active && event->window == sigil_incr_requestor &&
        event->atom == sigil_incr_property && sigil_owned_valid) {
        if (sigil_incr_offset >= sigil_incr_len) {
            xcb_change_property(sigil_conn, XCB_PROP_MODE_REPLACE, sigil_incr_requestor,
                                sigil_incr_property, sigil_incr_target, 8, 0, NULL);
            sigil_incr_end_locked();
        } else {
            size_t chunk = sigil_incr_len - sigil_incr_offset;
            if (chunk > SIGIL_INCR_CHUNK) chunk = SIGIL_INCR_CHUNK;
            xcb_change_property(sigil_conn, XCB_PROP_MODE_REPLACE, sigil_incr_requestor,
                                sigil_incr_property, sigil_incr_target, 8, (uint32_t)chunk,
                                sigil_incr_data + sigil_incr_offset);
            sigil_incr_offset += chunk;
            sigil_incr_deadline_ms = sigil_now_ms() + 5000u;
        }
        (void)xcb_flush(sigil_conn);
    }
    pthread_mutex_unlock(&sigil_lock);
}

static void sigil_clear_owned_locked(void) {
    sigil_incr_end_locked();
    sigil_owner_timestamp = 0;
    if (sigil_owned_valid) {
        sigil_clip_wipe(&sigil_owned);
        sigil_owned_valid = false;
    }
}

static void *sigil_pump_main(void *unused) {
    (void)unused;
    while (!atomic_load(&sigil_pump_stop)) {
        struct pollfd fds[2] = {
            {xcb_get_file_descriptor(sigil_conn), POLLIN, 0},
            {sigil_wake_read, POLLIN, 0},
        };
        int timeout_ms = -1;
        pthread_mutex_lock(&sigil_lock);
        if (sigil_incr_active) {
            uint64_t now = sigil_now_ms();
            if (now >= sigil_incr_deadline_ms) {
                sigil_incr_end_locked();
            } else {
                uint64_t left = sigil_incr_deadline_ms - now;
                timeout_ms = left > 1000u ? 1000 : (int)left;
            }
        }
        pthread_mutex_unlock(&sigil_lock);
        int ready = poll(fds, 2, timeout_ms);
        if (ready < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (ready == 0) continue;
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
            uint8_t type = (uint8_t)(event->response_type & 0x7fu); // SendEvent sets 0x80
            uint32_t full = event->full_sequence;
            if (type == XCB_SELECTION_REQUEST) {
                sigil_handle_request((const xcb_selection_request_event_t *)event, full);
            } else if (type == XCB_SELECTION_CLEAR) {
                const xcb_selection_clear_event_t *clear = (const xcb_selection_clear_event_t *)event;
                if (clear->selection == sigil_a_clipboard) {
                    pthread_mutex_lock(&sigil_lock);
                    if (!sigil_stale_locked(full)) sigil_clear_owned_locked();
                    pthread_mutex_unlock(&sigil_lock);
                }
            } else if (type == XCB_PROPERTY_NOTIFY) {
                sigil_handle_incr_notify((const xcb_property_notify_event_t *)event);
            } else if (type == (uint8_t)(sigil_xfixes_event_base + XCB_XFIXES_SELECTION_NOTIFY)) {
                const xcb_xfixes_selection_notify_event_t *notify =
                    (const xcb_xfixes_selection_notify_event_t *)event;
                if (notify->selection == sigil_a_clipboard) {
                    pthread_mutex_lock(&sigil_lock);
                    if (notify->owner == atomic_load(&sigil_own_window)) {
                        if (!sigil_stale_locked(full)) sigil_owner_timestamp = notify->selection_timestamp;
                    } else if (!sigil_stale_locked(full)) {
                        (void)sigil_bump_revision();
                        sigil_clear_owned_locked();
                    }
                    pthread_mutex_unlock(&sigil_lock);
                }
            }
            free(event);
        }
        if (xcb_connection_has_error(sigil_conn)) break;
    }
    return NULL;
}

static void sigil_close_locked(void) {
    if (sigil_wake_read >= 0) close(sigil_wake_read);
    if (sigil_wake_write >= 0) close(sigil_wake_write);
    sigil_wake_read = -1;
    sigil_wake_write = -1;
    for (size_t i = 0; i < sigil_atom_count; i++) free(sigil_atom_names[i]);
    sigil_atom_count = 0;
    if (sigil_conn && atomic_load(&sigil_own_window) != 0) {
        xcb_destroy_window(sigil_conn, atomic_load(&sigil_own_window));
    }
    atomic_store(&sigil_own_window, 0);
    sigil_owner_sequence = 0;
    if (sigil_conn) xcb_disconnect(sigil_conn);
    sigil_conn = NULL;
}

static void sigil_stop_pump_locked(void) {
    if (sigil_pump_active) {
        atomic_store(&sigil_pump_stop, true);
        sigil_wake_pump();
        pthread_mutex_unlock(&sigil_lock);
        pthread_join(sigil_pump, NULL);
        pthread_mutex_lock(&sigil_lock);
        sigil_pump_active = false;
    }
    sigil_close_locked();
}

static bool sigil_ensure_connected_locked(void) {
    // A second caller may enter while the first joins a failed pump.
    if (sigil_pump_active && atomic_load(&sigil_pump_stop)) return false;
    if (sigil_conn && xcb_connection_has_error(sigil_conn)) {
        sigil_stop_pump_locked();
        sigil_clear_owned_locked();
        (void)sigil_bump_revision();
    }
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
        sigil_close_locked();
        return false;
    }
    const xcb_setup_t *setup = xcb_get_setup(sigil_conn);
    xcb_screen_iterator_t screens = xcb_setup_roots_iterator(setup);
    for (int i = 0; i < screen && screens.rem > 0; i++) xcb_screen_next(&screens);
    if (screens.rem <= 0) {
        sigil_close_locked();
        return false;
    }
    sigil_root = screens.data->root;
    const xcb_query_extension_reply_t *ext = xcb_get_extension_data(sigil_conn, &xcb_xfixes_id);
    if (!ext || !ext->present) {
        sigil_close_locked();
        return false;
    }
    sigil_xfixes_event_base = ext->first_event;
    xcb_generic_error_t *error = NULL;
    xcb_xfixes_query_version_reply_t *version = xcb_xfixes_query_version_reply(
        sigil_conn, xcb_xfixes_query_version(sigil_conn, 5, 0), &error);
    free(error);
    bool version_failed = version == NULL;
    free(version);
    if (version_failed || xcb_connection_has_error(sigil_conn)) {
        sigil_close_locked();
        return false;
    }
    if (!sigil_intern(sigil_conn, "CLIPBOARD", &sigil_a_clipboard) ||
        !sigil_intern(sigil_conn, "TARGETS", &sigil_a_targets) ||
        !sigil_intern(sigil_conn, "INCR", &sigil_a_incr) ||
        !sigil_intern(sigil_conn, "TIMESTAMP", &sigil_a_timestamp)) {
        sigil_close_locked();
        return false;
    }
    xcb_generic_error_t *sel_error = xcb_request_check(
        sigil_conn,
        xcb_xfixes_select_selection_input_checked(sigil_conn, sigil_root, sigil_a_clipboard,
                                                  XCB_XFIXES_SELECTION_EVENT_MASK_SET_SELECTION_OWNER));
    bool sel_failed = sel_error != NULL;
    free(sel_error);
    if (sel_failed || xcb_connection_has_error(sigil_conn)) {
        sigil_close_locked();
        return false;
    }
    uint32_t window = xcb_generate_id(sigil_conn);
    uint32_t mask = XCB_CW_EVENT_MASK;
    uint32_t values[1] = {0};
    xcb_void_cookie_t cookie = xcb_create_window_checked(
        sigil_conn, XCB_COPY_FROM_PARENT, window, sigil_root, 0, 0, 1, 1, 0,
        XCB_WINDOW_CLASS_INPUT_OUTPUT, XCB_COPY_FROM_PARENT, mask, values);
    error = xcb_request_check(sigil_conn, cookie);
    bool window_failed = error != NULL;
    free(error);
    if (window_failed || xcb_connection_has_error(sigil_conn)) {
        if (sigil_conn) xcb_destroy_window(sigil_conn, window);
        sigil_close_locked();
        return false;
    }
    atomic_store(&sigil_own_window, window);
    atomic_store(&sigil_pump_stop, false);
    if (pthread_create(&sigil_pump, NULL, sigil_pump_main, NULL) != 0) {
        sigil_close_locked();
        return false;
    }
    sigil_pump_active = true;
    return true;
}

uint64_t sigil_x11_publish(SigilClip *clip) {
    if (!clip) return 0;
    if (!clip->text.data && !clip->html.data && !clip->png.data && !clip->uris.data &&
        !clip->gif.data) {
        return 0;
    }
    pthread_mutex_lock(&sigil_lock);
    if (!sigil_ensure_connected_locked()) {
        pthread_mutex_unlock(&sigil_lock);
        return 0;
    }
    xcb_void_cookie_t set_owner = xcb_set_selection_owner_checked(
        sigil_conn, atomic_load(&sigil_own_window), sigil_a_clipboard, XCB_CURRENT_TIME);
    xcb_generic_error_t *error = xcb_request_check(sigil_conn, set_owner);
    xcb_get_selection_owner_reply_t *owner = NULL;
    if (!error && !xcb_connection_has_error(sigil_conn)) {
        owner = xcb_get_selection_owner_reply(
            sigil_conn, xcb_get_selection_owner(sigil_conn, sigil_a_clipboard), &error);
    }
    free(error);
    bool ack = owner && !xcb_connection_has_error(sigil_conn) &&
               owner->owner == atomic_load(&sigil_own_window);
    free(owner);
    if (!ack) {
        pthread_mutex_unlock(&sigil_lock);
        return 0;
    }
    sigil_owner_sequence = set_owner.sequence;
    sigil_incr_end_locked();
    if (sigil_owned_valid) sigil_clip_wipe(&sigil_owned);
    sigil_owned = *clip;
    memset(clip, 0, sizeof(*clip));
    sigil_owned_valid = true;
    sigil_owner_timestamp = 0;
    uint64_t revision = sigil_bump_revision();
    (void)xcb_flush(sigil_conn);
    sigil_wake_pump();
    pthread_mutex_unlock(&sigil_lock);
    return revision;
}

uint64_t sigil_x11_revision(void) {
    pthread_mutex_lock(&sigil_lock);
    if (!sigil_ensure_connected_locked()) {
        pthread_mutex_unlock(&sigil_lock);
        return 0;
    }
    if (atomic_load(&sigil_revision) == 0) atomic_store(&sigil_revision, 1);
    uint64_t revision = atomic_load(&sigil_revision);
    pthread_mutex_unlock(&sigil_lock);
    return revision;
}

// --- Exact-revision read on a fresh connection (no lock held over I/O) ---

typedef struct {
    xcb_connection_t *conn;
    xcb_window_t window;
    xcb_atom_t a_clipboard;
    xcb_atom_t a_targets;
    xcb_atom_t a_incr;
    xcb_atom_t a_prop;
    uint64_t deadline_ms;
} SigilRead;

static int sigil_remaining_ms(const SigilRead *read) {
    uint64_t now = sigil_now_ms();
    if (now >= read->deadline_ms) return 0;
    uint64_t left = read->deadline_ms - now;
    return left > 60000u ? 60000 : (int)left;
}

static bool sigil_read_intern(SigilRead *read, const char *name, xcb_atom_t *out) {
    return sigil_intern(read->conn, name, out);
}

static bool sigil_wait_notify(SigilRead *read, xcb_atom_t target, xcb_atom_t *property_out) {
    while (!xcb_connection_has_error(read->conn)) {
        xcb_generic_event_t *event = xcb_poll_for_event(read->conn);
        if (event) {
            bool match = false;
            if ((event->response_type & 0x7fu) == XCB_SELECTION_NOTIFY) {
                const xcb_selection_notify_event_t *notify =
                    (const xcb_selection_notify_event_t *)event;
                if (notify->requestor == read->window && notify->selection == read->a_clipboard &&
                    notify->target == target) {
                    *property_out = notify->property;
                    match = true;
                }
            }
            free(event);
            if (match) return true;
            continue;
        }
        int left = sigil_remaining_ms(read);
        if (left <= 0) return false;
        struct pollfd fd = {xcb_get_file_descriptor(read->conn), POLLIN, 0};
        int ready = poll(&fd, 1, left);
        if (ready < 0 && errno == EINTR) continue;
        if (ready <= 0) return false;
    }
    return false;
}

static bool sigil_wait_property_new(SigilRead *read, xcb_atom_t property) {
    while (!xcb_connection_has_error(read->conn)) {
        xcb_generic_event_t *event = xcb_poll_for_event(read->conn);
        if (event) {
            bool match = false;
            if ((event->response_type & 0x7fu) == XCB_PROPERTY_NOTIFY) {
                const xcb_property_notify_event_t *notify =
                    (const xcb_property_notify_event_t *)event;
                match = notify->window == read->window && notify->atom == property &&
                        notify->state == XCB_PROPERTY_NEW_VALUE;
            }
            free(event);
            if (match) return true;
            continue;
        }
        int left = sigil_remaining_ms(read);
        if (left <= 0) return false;
        struct pollfd fd = {xcb_get_file_descriptor(read->conn), POLLIN, 0};
        int ready = poll(&fd, 1, left);
        if (ready < 0 && errno == EINTR) continue;
        if (ready <= 0) return false;
    }
    return false;
}

// Bounded fetch: fails (wiping the reply) on oversize/bytes_after or
// malformed replies. On success *out is a fresh allocation to wipe+free.
static bool sigil_fetch_property(SigilRead *read, xcb_atom_t property, size_t max_bytes,
                                 uint8_t **out, size_t *out_len, xcb_atom_t *type_out,
                                 uint8_t *format_out) {
    uint32_t words = (uint32_t)(max_bytes / 4u + 1u);
    xcb_generic_error_t *error = NULL;
    xcb_get_property_reply_t *reply = xcb_get_property_reply(
        read->conn,
        xcb_get_property(read->conn, 0, read->window, property, XCB_ATOM_ANY, 0, words), &error);
    free(error);
    if (!reply || xcb_connection_has_error(read->conn)) {
        free(reply);
        return false;
    }
    *type_out = reply->type;
    *format_out = reply->format;
    // value_length is already the value size in bytes.
    size_t len = (size_t)xcb_get_property_value_length(reply);
    bool format_ok = reply->format == 8 || reply->format == 16 || reply->format == 32;
    bool ok = format_ok && reply->bytes_after == 0 && len <= max_bytes;
    uint8_t *copy = NULL;
    if (ok) {
        copy = malloc(len > 0 ? len : 1);
        if (!copy) ok = false;
        else if (len > 0) memcpy(copy, xcb_get_property_value(reply), len);
    }
    sigil_secure_wipe(xcb_get_property_value(reply), len != SIZE_MAX ? len : 0);
    free(reply);
    if (!ok) return false;
    *out = copy;
    *out_len = len;
    return true;
}

static bool sigil_convert(SigilRead *read, xcb_atom_t target) {
    xcb_convert_selection(read->conn, read->window, read->a_clipboard, target, read->a_prop,
                          XCB_CURRENT_TIME);
    return xcb_flush(read->conn) >= 0;
}

static bool sigil_fetch_target(SigilRead *read, xcb_atom_t target, size_t cap,
                               SigilBytes *field) {
    sigil_bytes_wipe(field);
    xcb_atom_t property = XCB_ATOM_NONE;
    if (!sigil_convert(read, target) || !sigil_wait_notify(read, target, &property) ||
        property == XCB_ATOM_NONE) {
        return false;
    }
    uint8_t *data = NULL;
    size_t len = 0;
    xcb_atom_t type = XCB_ATOM_NONE;
    uint8_t format = 0;
    if (!sigil_fetch_property(read, property, cap, &data, &len, &type, &format)) return false;
    if (type != read->a_incr) {
        if (format != 8) {
            sigil_secure_wipe(data, len);
            free(data);
            return false;
        }
        field->data = data;
        field->len = len;
        return true;
    }
    if (format != 32 || len != 4) {
        sigil_secure_wipe(data, len);
        free(data);
        return false;
    }
    uint32_t total = 0;
    memcpy(&total, data, 4);
    sigil_secure_wipe(data, len);
    free(data);
    // The advertised INCR size is a lower bound: grow to cap as
    // chunks arrive, but never copy past cap or the allocation.
    if (total > cap) return false;
    size_t capacity = total > 0 ? total : 1;
    uint8_t *buf = malloc(capacity);
    if (!buf) return false;
    size_t filled = 0;
    bool ok = true;
    while (ok) {
        xcb_delete_property(read->conn, read->window, property);
        (void)xcb_flush(read->conn);
        if (!sigil_wait_property_new(read, property)) {
            ok = false;
            break;
        }
        uint8_t *chunk = NULL;
        size_t chunk_len = 0;
        xcb_atom_t chunk_type = XCB_ATOM_NONE;
        uint8_t chunk_format = 0;
        if (!sigil_fetch_property(read, property, cap - filled, &chunk, &chunk_len,
                                  &chunk_type, &chunk_format) ||
            chunk_format != 8) {
            sigil_secure_wipe(chunk, chunk_len);
            free(chunk);
            ok = false;
            break;
        }
        if (chunk_len == 0) {
            free(chunk);
            break;
        }
        if (chunk_len > cap - filled) {
            sigil_secure_wipe(chunk, chunk_len);
            free(chunk);
            ok = false;
            break;
        }
        if (filled + chunk_len > capacity) {
            size_t grown = capacity;
            while (grown < filled + chunk_len) grown = grown > cap / 2 ? cap : grown * 2u;
            uint8_t *next = malloc(grown);
            if (!next) {
                sigil_secure_wipe(chunk, chunk_len);
                free(chunk);
                ok = false;
                break;
            }
            memcpy(next, buf, filled);
            sigil_secure_wipe(buf, filled);
            free(buf);
            buf = next;
            capacity = grown;
        }
        memcpy(buf + filled, chunk, chunk_len);
        filled += chunk_len;
        sigil_secure_wipe(chunk, chunk_len);
        free(chunk);
    }
    if (!ok || filled < (size_t)total) {
        sigil_secure_wipe(buf, filled);
        free(buf);
        return false;
    }
    field->data = buf;
    field->len = filled;
    return true;
}

static bool sigil_owner_of(SigilRead *read, xcb_window_t *owner_out) {
    xcb_generic_error_t *error = NULL;
    xcb_get_selection_owner_reply_t *reply = xcb_get_selection_owner_reply(
        read->conn, xcb_get_selection_owner(read->conn, read->a_clipboard), &error);
    free(error);
    if (!reply || xcb_connection_has_error(read->conn)) {
        free(reply);
        return false;
    }
    *owner_out = reply->owner;
    free(reply);
    return true;
}

static bool sigil_wait_reply(SigilRead *read, uint64_t sequence, void **out) {
    *out = NULL;
    (void)xcb_flush(read->conn);
    while (!xcb_connection_has_error(read->conn)) {
        xcb_generic_error_t *error = NULL;
        if (xcb_poll_for_reply64(read->conn, sequence, out, &error)) {
            free(error);
            return *out != NULL;
        }
        int left = sigil_remaining_ms(read);
        if (left <= 0) return false;
        struct pollfd fd = {xcb_get_file_descriptor(read->conn), POLLIN, 0};
        int ready = poll(&fd, 1, left);
        if (ready < 0 && errno == EINTR) continue;
        if (ready <= 0) return false;
        xcb_generic_event_t *event;
        while ((event = xcb_poll_for_event(read->conn)) != NULL) free(event);
    }
    return false;
}

static bool sigil_still_same(SigilRead *read, uint64_t expected, xcb_window_t owner0) {
    if (atomic_load(&sigil_revision) != expected) return false;
    xcb_window_t owner = 0;
    return sigil_owner_of(read, &owner) && owner == owner0;
}

bool sigil_x11_read(uint64_t expected, bool explicit_text, SigilClip *out) {
    if (!out || expected == 0 || atomic_load(&sigil_revision) != expected) return false;
    SigilRead read;
    memset(&read, 0, sizeof(read));
    read.deadline_ms = sigil_now_ms() + SIGIL_READ_TIMEOUT_MS;
    int screen = 0;
    read.conn = xcb_connect(NULL, &screen);
    if (!read.conn || xcb_connection_has_error(read.conn)) {
        if (read.conn) xcb_disconnect(read.conn);
        return false;
    }
    bool ok = false;
    char **names = NULL;
    size_t name_count = 0;
    uint8_t *targets_data = NULL;
    size_t targets_len = 0;
    bool any_field = false;
    xcb_window_t owner0 = 0;
    const xcb_setup_t *setup = xcb_get_setup(read.conn);
    xcb_screen_iterator_t screens = xcb_setup_roots_iterator(setup);
    for (int i = 0; i < screen && screens.rem > 0; i++) xcb_screen_next(&screens);
    if (screens.rem <= 0) goto done;
    read.window = xcb_generate_id(read.conn);
    {
        uint32_t mask = XCB_CW_EVENT_MASK;
        uint32_t values[1] = {XCB_EVENT_MASK_PROPERTY_CHANGE};
        xcb_generic_error_t *error = xcb_request_check(
            read.conn,
            xcb_create_window_checked(read.conn, XCB_COPY_FROM_PARENT, read.window, screens.data->root,
                                      0, 0, 1, 1, 0, XCB_WINDOW_CLASS_INPUT_OUTPUT, XCB_COPY_FROM_PARENT,
                                      mask, values));
        free(error);
        if (error) goto done;
    }
    if (!sigil_read_intern(&read, "CLIPBOARD", &read.a_clipboard) ||
        !sigil_read_intern(&read, "TARGETS", &read.a_targets) ||
        !sigil_read_intern(&read, "INCR", &read.a_incr) ||
        !sigil_read_intern(&read, "SIGIL_SELECTION_READ", &read.a_prop)) {
        goto done;
    }
    if (!sigil_owner_of(&read, &owner0) || owner0 == 0) goto done;
    if (!explicit_text && owner0 == atomic_load(&sigil_own_window)) goto done;
    if (!sigil_still_same(&read, expected, owner0)) goto done;
    // Preflight: offered types only, before any data transfer.
    {
        xcb_atom_t property = XCB_ATOM_NONE;
        if (!sigil_convert(&read, read.a_targets) ||
            !sigil_wait_notify(&read, read.a_targets, &property) || property == XCB_ATOM_NONE) {
            goto done;
        }
        xcb_atom_t type = XCB_ATOM_NONE;
        uint8_t format = 0;
        if (!sigil_fetch_property(&read, property, SIGIL_TARGETS_MAX_BYTES, &targets_data,
                                  &targets_len, &type, &format) ||
            type != XCB_ATOM_ATOM || format != 32 || targets_len % 4 != 0) {
            goto done;
        }
        name_count = targets_len / 4;
        names = calloc(name_count > 0 ? name_count : 1, sizeof(*names));
        if (!names) goto done;
        xcb_atom_t *atoms = (xcb_atom_t *)targets_data;
        for (size_t i = 0; i < name_count; i++) {
            if (sigil_remaining_ms(&read) <= 0) goto done;
            xcb_atom_t atom = atoms[i];
            void *reply_ptr = NULL;
            xcb_get_atom_name_cookie_t cookie = xcb_get_atom_name_unchecked(read.conn, atom);
            if (!sigil_wait_reply(&read, cookie.sequence, &reply_ptr)) goto done;
            xcb_get_atom_name_reply_t *name_reply = (xcb_get_atom_name_reply_t *)reply_ptr;
            int nlen = xcb_get_atom_name_name_length(name_reply);
            if (nlen <= 0 || (size_t)nlen > SIGIL_ATOM_NAME_MAX ||
                memchr(xcb_get_atom_name_name(name_reply), '\0', (size_t)nlen)) {
                free(name_reply);
                goto done;
            }
            names[i] = malloc((size_t)nlen + 1);
            if (!names[i]) {
                free(name_reply);
                goto done;
            }
            memcpy(names[i], xcb_get_atom_name_name(name_reply), (size_t)nlen);
            names[i][nlen] = '\0';
            free(name_reply);
        }
    }
    SigilChoice choice;
    if (!sigil_clip_choose((const char *const *)names, name_count, explicit_text, &choice)) goto done;
    if (!sigil_still_same(&read, expected, owner0)) goto done;
    {
        // Index of a chosen name in the offered list gives its atom;
        // choice pointers borrow names[i] exactly (see clipboard.c).
        struct { const char *name; SigilBytes *dst; size_t cap; } plan[4] = {
            {choice.text, &out->text,
             explicit_text ? SIGIL_CLIP_EXPLICIT_TEXT_MAX : SIGIL_CLIP_TEXT_MAX},
            {choice.html, &out->html, SIGIL_CLIP_HTML_MAX},
            {choice.png, &out->png, SIGIL_CLIP_PNG_MAX},
            {choice.uris, &out->uris, SIGIL_CLIP_TOTAL_MAX},
        };
        size_t remaining = SIGIL_CLIP_TOTAL_MAX;
        for (int f = 0; f < 4; f++) {
            if (!plan[f].name) continue;
            xcb_atom_t atom = XCB_ATOM_NONE;
            for (size_t i = 0; i < name_count; i++) {
                if (names[i] == plan[f].name) atom = ((xcb_atom_t *)targets_data)[i];
            }
            if (atom == XCB_ATOM_NONE) goto done;
            size_t limit = plan[f].cap < remaining ? plan[f].cap : remaining;
            if (!sigil_fetch_target(&read, atom, limit, plan[f].dst)) goto done;
            remaining -= plan[f].dst->len;
            any_field = true;
            if (!sigil_still_same(&read, expected, owner0)) goto done;
        }
    }
    if (atomic_load(&sigil_revision) != expected) goto done;
    ok = any_field;
done:
    if (!ok) sigil_clip_wipe(out);
    sigil_secure_wipe(targets_data, targets_len);
    free(targets_data);
    if (names) {
        for (size_t i = 0; i < name_count; i++) free(names[i]);
        free(names);
    }
    if (read.window != 0) xcb_destroy_window(read.conn, read.window);
    xcb_disconnect(read.conn);
    return ok;
}

void sigil_x11_shutdown(void) {
    pthread_mutex_lock(&sigil_lock);
    sigil_clear_owned_locked();
    if (sigil_pump_active) sigil_stop_pump_locked();
    else sigil_close_locked();
    atomic_store(&sigil_revision, 0);
    pthread_mutex_unlock(&sigil_lock);
}
