#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
// Linux reduced motion via the XDG portal Settings interface, mirroring
// Rune portal_appearance: reduced when org.freedesktop.appearance
// reduced-motion is 1 or org.gnome.desktop.interface enable-animations
// is false; no answer, portal gone, or any error reads as reduced.
// One async connection on a private GMainContext: the getter pushes
// that context as thread-default for bounded nonblocking iterations
// (callbacks that start new async work inherit it), subscribes and
// ReadAlls only when the portal name appears, and drops any reply
// from an older generation than the newest signal/vanish. No sync
// calls, no thread. g_bus_get returns the shared connection, so
// shutdown only unrefs it. Main thread only; shutdown idempotent.
#include <gio/gio.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#define PORTAL_PATH "/org/freedesktop/portal/desktop"

enum { AP_NOT_STARTED, AP_RUNNING, AP_STOPPED };
static GMainContext *ctx;
static GDBusConnection *conn;
static guint signal_id, watch_id;
static int state;
static uint64_t generation = 1;
static bool has_appearance, appearance_reduced;
static bool has_animations, animations_enabled;

static bool reduced_cached(void) {
    if (has_appearance && appearance_reduced) return true;
    if (has_animations && !animations_enabled) return true;
    return !has_appearance && !has_animations;
}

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

static void on_read_all(GObject *source, GAsyncResult *res, gpointer data);

static void read_all(void) {
    if (!conn || state != AP_RUNNING) return;
    static const char *const namespaces[] = {"org.freedesktop.appearance",
                                             "org.gnome.desktop.interface", NULL};
    GVariant *params = g_variant_new("(^as)", namespaces);
    g_dbus_connection_call(conn, "org.freedesktop.portal.Desktop", PORTAL_PATH,
                           "org.freedesktop.portal.Settings", "ReadAll", params,
                           G_VARIANT_TYPE("(a{sa{sv}})"), G_DBUS_CALL_FLAGS_NONE, -1, NULL,
                           on_read_all, (gpointer)(uintptr_t)generation);
}

static void apply_dict(GVariant *results) {
    GVariant *dict = g_variant_get_child_value(results, 0);
    GVariant *ns = g_variant_lookup_value(dict, "org.freedesktop.appearance", G_VARIANT_TYPE("a{sv}"));
    if (ns) {
        guint32 u = 0;
        has_appearance = g_variant_lookup(ns, "reduced-motion", "u", &u);
        if (has_appearance) appearance_reduced = u == 1;
        g_variant_unref(ns);
    }
    ns = g_variant_lookup_value(dict, "org.gnome.desktop.interface", G_VARIANT_TYPE("a{sv}"));
    if (ns) {
        gboolean b = FALSE;
        has_animations = g_variant_lookup(ns, "enable-animations", "b", &b);
        if (has_animations) animations_enabled = b;
        g_variant_unref(ns);
    }
    g_variant_unref(dict);
}

static void on_read_all(GObject *source, GAsyncResult *res, gpointer data) {
    (void)data;
    GError *err = NULL;
    GVariant *results = g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), res, &err);
    if (err) g_error_free(err);
    if (state != AP_RUNNING || (uint64_t)(uintptr_t)data != generation) {
        if (results) g_variant_unref(results);
        return;
    }
    if (!results) { has_appearance = false; has_animations = false; return; }
    apply_dict(results);
    g_variant_unref(results);
}

static void on_setting_changed(GDBusConnection *c, const char *sender, const char *path,
                               const char *iface, const char *signal, GVariant *params,
                               gpointer data) {
    (void)c; (void)sender; (void)path; (void)iface; (void)signal; (void)data;
    if (!g_variant_is_of_type(params, G_VARIANT_TYPE("(ssv)"))) return;
    GVariant *ns_v = g_variant_get_child_value(params, 0);
    GVariant *key_v = g_variant_get_child_value(params, 1);
    GVariant *val = g_variant_get_child_value(params, 2);
    const char *ns = g_variant_get_string(ns_v, NULL);
    const char *key = g_variant_get_string(key_v, NULL);
    GVariant *inner = val ? g_variant_get_variant(val) : NULL;
    if (ns && key && inner) {
        if (strcmp(ns, "org.freedesktop.appearance") == 0 && strcmp(key, "reduced-motion") == 0 &&
            g_variant_is_of_type(inner, G_VARIANT_TYPE_UINT32)) {
            has_appearance = true;
            appearance_reduced = g_variant_get_uint32(inner) == 1;
            generation++;
        } else if (strcmp(ns, "org.gnome.desktop.interface") == 0 &&
                   strcmp(key, "enable-animations") == 0 &&
                   g_variant_is_of_type(inner, G_VARIANT_TYPE_BOOLEAN)) {
            has_animations = true;
            animations_enabled = g_variant_get_boolean(inner);
            generation++;
        }
    }
    if (inner) g_variant_unref(inner);
    g_variant_unref(val);
    g_variant_unref(key_v);
    g_variant_unref(ns_v);
}

static void on_appeared(GDBusConnection *c, const char *name, const char *owner, gpointer data) {
    (void)c; (void)name; (void)data;
    generation++;
    if (signal_id) g_dbus_connection_signal_unsubscribe(conn, signal_id);
    signal_id = g_dbus_connection_signal_subscribe(
        conn, owner, "org.freedesktop.portal.Settings", "SettingChanged",
        PORTAL_PATH, NULL, G_DBUS_SIGNAL_FLAGS_NONE,
        on_setting_changed, NULL, NULL);
    read_all();
}

static void on_vanished(GDBusConnection *c, const char *name, gpointer data) {
    (void)c; (void)name; (void)data;
    generation++;
    if (signal_id) { g_dbus_connection_signal_unsubscribe(conn, signal_id); signal_id = 0; }
    has_appearance = false;
    has_animations = false;
}

static void on_bus_ready(GObject *source, GAsyncResult *res, gpointer data) {
    (void)source; (void)data;
    GError *err = NULL;
    GDBusConnection *c = g_bus_get_finish(res, &err);
    if (err) g_error_free(err);
    if (state != AP_RUNNING) { if (c) g_object_unref(c); return; }
    if (!c) return; // no session bus: reduced stays true, never retried
    conn = c; // shared connection: unref only, never close
    g_dbus_connection_set_exit_on_close(conn, FALSE);
    watch_id = g_bus_watch_name_on_connection(conn, "org.freedesktop.portal.Desktop",
                                              G_BUS_NAME_WATCHER_FLAGS_AUTO_START, on_appeared,
                                              on_vanished, NULL, NULL);
}

bool sigil_desktop_reduce_motion(void) {
    if (state == AP_STOPPED) return reduced_cached();
    if (state == AP_NOT_STARTED) {
        state = AP_RUNNING;
        ctx = g_main_context_new();
        g_main_context_push_thread_default(ctx);
        g_bus_get(G_BUS_TYPE_SESSION, NULL, on_bus_ready, NULL);
        g_main_context_pop_thread_default(ctx);
    }
    pump_bounded();
    return reduced_cached();
}

void sigil_appearance_shutdown(void) {
    if (state == AP_STOPPED) return;
    state = AP_STOPPED;
    if (conn && signal_id) g_dbus_connection_signal_unsubscribe(conn, signal_id);
    if (conn && watch_id) g_bus_unwatch_name(watch_id);
    signal_id = 0;
    watch_id = 0;
    pump_bounded();
    if (conn) { g_object_unref(conn); conn = NULL; }
    if (ctx) { g_main_context_unref(ctx); ctx = NULL; }
}
