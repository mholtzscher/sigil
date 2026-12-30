#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
// Linux async single-file chooser over the XDG FileChooser portal.
// Main thread only, mirroring appearance.c: one private GMainContext
// pumped bounded-nonblocking from begin/poll, no thread, no sync calls.
// OpenFile is issued only to the current portal owner (the name watch
// auto-starts it), with the Response subscribed on the predicted
// request path before the call and sender-pinned to that owner. The
// shared g_bus_get connection is never closed. URI validation and the
// profile gate stay in Blood; a completed poll returns the one raw
// URI once. No shutdown entry in the ABI: context and connection live
// for the process lifetime.
#include <gio/gio.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define PORTAL_DEST "org.freedesktop.portal.Desktop"
#define PORTAL_PATH "/org/freedesktop/portal/desktop"
#define FILECHOOSER_IFACE "org.freedesktop.portal.FileChooser"
#define REQUEST_IFACE "org.freedesktop.portal.Request"
#define TIMEOUT_US (120LL * 1000000LL)
#define URI_MAX 16384u

enum { CH_NONE = 0, CH_QUEUED, CH_OPEN, CH_DONE, CH_CANCELLED, CH_UNAVAILABLE };

static GMainContext *ctx;
static GDBusConnection *conn;
static guint resp_sub;
static char *owner_unique;
static bool bus_failed, absent_known;
static uint64_t cur_token, next_token;
static int state;
static char *title_copy, *dir_copy, *req_path, *result_uri;
static int64_t deadline_us;

static void pump_bounded(void) {
    if (!ctx) return;
    int n = 0;
    while (n < 16 && g_main_context_pending(ctx)) {
        g_main_context_push_thread_default(ctx);
        g_main_context_iteration(ctx, FALSE);
        g_main_context_pop_thread_default(ctx);
        n++;
    }
}

static void clear_dialog(void) {
    if (resp_sub && conn) g_dbus_connection_signal_unsubscribe(conn, resp_sub);
    resp_sub = 0;
    g_clear_pointer(&req_path, g_free);
    g_clear_pointer(&title_copy, g_free);
    g_clear_pointer(&dir_copy, g_free);
    g_clear_pointer(&result_uri, g_free);
    state = CH_NONE;
    cur_token = 0;
}

// Fire-and-forget Close to the exact portal owner (no reply tracked).
static void send_close(const char *path, const char *iface) {
    if (!conn || !owner_unique || !path) return;
    GDBusMessage *msg = g_dbus_message_new_method_call(owner_unique, path, iface, "Close");
    g_dbus_connection_send_message(conn, msg, G_DBUS_SEND_MESSAGE_FLAGS_NONE, NULL, NULL);
    g_object_unref(msg);
}

static void on_response(GDBusConnection *c, const char *sender, const char *path,
                        const char *iface, const char *signal, GVariant *params, gpointer data) {
    (void)c; (void)iface; (void)signal;
    if ((uint64_t)(uintptr_t)data != cur_token) return;
    if (!g_variant_is_of_type(params, G_VARIANT_TYPE("(ua{sv})"))) return;
    if (state != CH_OPEN || !req_path || strcmp(path, req_path) != 0 ||
        !owner_unique || !sender || strcmp(sender, owner_unique) != 0)
        return;
    if (g_get_monotonic_time() > deadline_us) { state = CH_UNAVAILABLE; return; }
    guint32 code = 0;
    GVariant *results = NULL;
    g_variant_get(params, "(u@a{sv})", &code, &results);
    if (resp_sub) { g_dbus_connection_signal_unsubscribe(conn, resp_sub); resp_sub = 0; }
    free(req_path); req_path = NULL;
    if (code == 1) {
        state = CH_CANCELLED;
    } else if (code != 0 || !results) {
        state = CH_UNAVAILABLE;
    } else {
        GVariant *uris = g_variant_lookup_value(results, "uris", G_VARIANT_TYPE("as"));
        if (uris && g_variant_n_children(uris) == 1) {
            GVariant *one = g_variant_get_child_value(uris, 0);
            gsize sz = 0;
            const char *s = g_variant_get_string(one, &sz);
            if (sz > 0 && sz <= URI_MAX) result_uri = g_strndup(s, sz);
            g_variant_unref(one);
        }
        if (uris) g_variant_unref(uris);
        state = result_uri ? CH_DONE : CH_UNAVAILABLE;
    }
    if (results) g_variant_unref(results);
}

static char *predicted_request_path(const char *handle_token) {
    const char *unique = g_dbus_connection_get_unique_name(conn);
    if (!unique) return NULL;
    const char *seg = unique[0] == ':' ? unique + 1 : unique;
    char *clean = g_strdup(seg);
    for (char *c = clean; *c; c++) if (*c == '.') *c = '_';
    char *out = g_strdup_printf(PORTAL_PATH "/request/%s/%s", clean, handle_token);
    g_free(clean);
    return out;
}

static void on_open_reply(GObject *source, GAsyncResult *res, gpointer data) {
    uint64_t token = (uint64_t)(uintptr_t)data;
    GError *err = NULL;
    GVariant *reply = g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), res, &err);
    if (err) g_error_free(err);
    if (state != CH_OPEN || cur_token != token) {
        if (reply) g_variant_unref(reply);
        return;
    }
    if (!reply) { state = CH_UNAVAILABLE; return; }
    const char *handle = NULL;
    g_variant_get(reply, "(&o)", &handle);
    if (g_get_monotonic_time() > deadline_us) {
        state = CH_UNAVAILABLE;
    } else if (strcmp(handle, req_path) != 0) {
        // Older portals may return a different request path.
        if (resp_sub) g_dbus_connection_signal_unsubscribe(conn, resp_sub);
        g_free(req_path);
        req_path = g_strdup(handle);
        resp_sub = g_dbus_connection_signal_subscribe(
            conn, owner_unique, REQUEST_IFACE, "Response", req_path, NULL,
            G_DBUS_SIGNAL_FLAGS_NONE, on_response,
            data, NULL);
    }
    g_variant_unref(reply);
}

static void start_open(void) {
    if (!conn || !owner_unique) return;
    state = CH_OPEN;
    char tok[48];
    snprintf(tok, sizeof(tok), "sigil_chooser_%llu", (unsigned long long)cur_token);
    req_path = predicted_request_path(tok);
    if (!req_path) { state = CH_UNAVAILABLE; return; }
    g_main_context_push_thread_default(ctx);
    resp_sub = g_dbus_connection_signal_subscribe(
        conn, owner_unique, REQUEST_IFACE, "Response", req_path, NULL,
        G_DBUS_SIGNAL_FLAGS_NONE, on_response, (gpointer)(uintptr_t)cur_token, NULL);
    GVariantBuilder opts;
    g_variant_builder_init(&opts, G_VARIANT_TYPE("a{sv}"));
    g_variant_builder_add(&opts, "{sv}", "handle_token", g_variant_new_string(tok));
    g_variant_builder_add(&opts, "{sv}", "current_folder", g_variant_new_bytestring(dir_copy));
    g_variant_builder_add(&opts, "{sv}", "multiple", g_variant_new_boolean(FALSE));
    g_variant_builder_add(&opts, "{sv}", "directory", g_variant_new_boolean(FALSE));
    g_variant_builder_add(&opts, "{sv}", "accept_label", g_variant_new_string("Choose"));
    GVariant *params = g_variant_new("(ssa{sv})", "", title_copy, &opts);
    g_dbus_connection_call(conn, owner_unique, PORTAL_PATH, FILECHOOSER_IFACE, "OpenFile", params,
                           G_VARIANT_TYPE("(o)"), G_DBUS_CALL_FLAGS_NONE, -1, NULL,
                           on_open_reply, (gpointer)(uintptr_t)cur_token);
    g_main_context_pop_thread_default(ctx);
}

static void on_appeared(GDBusConnection *c, const char *name, const char *owner, gpointer data) {
    (void)c; (void)name; (void)data;
    g_free(owner_unique);
    owner_unique = g_strdup(owner);
    absent_known = false;
    if (state == CH_QUEUED) start_open();
}

static void on_vanished(GDBusConnection *c, const char *name, gpointer data) {
    (void)c; (void)name; (void)data;
    g_clear_pointer(&owner_unique, g_free);
    absent_known = true;
    if (resp_sub && conn) { g_dbus_connection_signal_unsubscribe(conn, resp_sub); resp_sub = 0; }
    if (state == CH_QUEUED || state == CH_OPEN) state = CH_UNAVAILABLE;
}

static void on_bus_ready(GObject *source, GAsyncResult *res, gpointer data) {
    (void)source; (void)data;
    GError *err = NULL;
    GDBusConnection *c = g_bus_get_finish(res, &err);
    if (err) g_error_free(err);
    if (!c) {
        bus_failed = true;
        if (state == CH_QUEUED || state == CH_OPEN) state = CH_UNAVAILABLE;
        return;
    }
    g_dbus_connection_set_exit_on_close(c, FALSE);
    conn = c; // shared connection: never close
    g_bus_watch_name_on_connection(conn, PORTAL_DEST, G_BUS_NAME_WATCHER_FLAGS_AUTO_START,
                                   on_appeared, on_vanished, NULL, NULL);
}

static void ensure_started(void) {
    if (ctx) return;
    ctx = g_main_context_new();
    g_main_context_push_thread_default(ctx);
    g_bus_get(G_BUS_TYPE_SESSION, NULL, on_bus_ready, NULL);
    g_main_context_pop_thread_default(ctx);
}

static char *dup_slice(const uint8_t *b, uint64_t len) {
    if (!b && len > 0) return NULL;
    if (len > 0 && memchr(b, '\0', (size_t)len)) return NULL;
    return g_strndup(b ? (const char *)b : "", (gsize)len);
}

uint64_t sigil_chooser_begin(const uint8_t *title, uint64_t title_len,
                             const uint8_t *directory, uint64_t directory_len) {
    if (title_len > 4096 || directory_len > URI_MAX) return 0;
    char *t = dup_slice(title, title_len);
    char *d = dup_slice(directory, directory_len);
    if (!t || !d || !g_utf8_validate(t, -1, NULL)) { g_free(t); g_free(d); return 0; }
    ensure_started();
    pump_bounded();
    if (state != CH_NONE) { g_free(t); g_free(d); return 0; }
    uint64_t token = ++next_token;
    if (token == 0) token = ++next_token;
    cur_token = token;
    title_copy = t;
    dir_copy = d;
    deadline_us = g_get_monotonic_time() + TIMEOUT_US;
    if (bus_failed || absent_known) {
        state = CH_UNAVAILABLE;
        return token;
    }
    state = CH_QUEUED;
    if (conn && owner_unique) start_open();
    return token;
}

int64_t sigil_chooser_poll(uint64_t token, uint8_t *uri, uint64_t uri_cap) {
    pump_bounded();
    if (token == 0 || token != cur_token || state == CH_NONE) return -1;
    if ((state == CH_QUEUED || state == CH_OPEN) && g_get_monotonic_time() > deadline_us) {
        if (state == CH_OPEN && req_path) send_close(req_path, REQUEST_IFACE);
        state = CH_UNAVAILABLE;
    }
    if (state == CH_DONE) {
        size_t len = strlen(result_uri);
        if (!uri || uri_cap < (uint64_t)len) return (int64_t)len;
        memcpy(uri, result_uri, len);
        clear_dialog();
        return (int64_t)len;
    }
    if (state == CH_CANCELLED) { clear_dialog(); return -2; }
    if (state == CH_UNAVAILABLE) { clear_dialog(); return -1; }
    return 0;
}

bool sigil_chooser_cancel(uint64_t token) {
    if (token == 0 || state == CH_NONE || token != cur_token) return false;
    if (state == CH_OPEN && req_path) send_close(req_path, REQUEST_IFACE);
    clear_dialog();
    pump_bounded();
    return true;
}
