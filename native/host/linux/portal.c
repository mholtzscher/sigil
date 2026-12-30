#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
// Linux Wayland GlobalShortcuts portal over GIO: one live + one pending
// shortcut set. CreateSession then BindShortcuts, predicted request paths
// subscribed before each call, actual session_handle string accepted after
// namespace validation. Activated/ShortcutsChanged are subscribed once per
// owner at the portal object; Session.Closed is per session path. A single
// private-context worker thread owns the connection; the UI thread stages
// and finishes through a mutex and polls without blocking. The previous
// live set stays bound until finish(true) promotes a fully granted
// candidate; promotion closes the old session. Deadline 120 s from submit;
// a cold submit waits for the name to appear instead of failing instantly.
// g_bus_get returns the shared connection: unref only, never close.
#include <gio/gio.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern bool sigil_use_wayland(void);
extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);

#define PORTAL_DEST "org.freedesktop.portal.Desktop"
#define PORTAL_PATH "/org/freedesktop/portal/desktop"
#define PORTAL_IFACE "org.freedesktop.portal.GlobalShortcuts"
#define REQUEST_IFACE "org.freedesktop.portal.Request"
#define SESSION_IFACE "org.freedesktop.portal.Session"
#define CONSENT_TIMEOUT_US (120LL * 1000000LL)
#define MAX_ENTRIES 64

typedef struct { char *canonical; char *trigger; uint32_t numeric; } Entry;
enum { PH_STAGED = 0, PH_CREATING, PH_BINDING, PH_FULL, PH_CANCELLED, PH_LOST, PH_PARTIAL, PH_TIMEOUT };

typedef struct {
    bool present;
    uint64_t token, host;
    uint32_t event_kind;
    int phase;
    bool create_started;
    char *session_path, *req_path;
    guint req_sub, close_sub;
    Entry *entries; size_t n_entries;
} ShortcutSet;

static GMutex lock;
static ShortcutSet live_set, pending_set;
static uint64_t next_token, req_counter;
static int64_t deadline_us;
static GMainContext *ctx;
static GThread *worker;
static GDBusConnection *conn;
static char *owner_unique;
static guint watch_id, act_sub, chg_sub;
static volatile gint running;
static bool shutdown_done;
static bool owner_absent_seen;

static void free_entries(Entry *e, size_t n) {
    if (!e) return;
    for (size_t i = 0; i < n; i++) { g_free(e[i].canonical); g_free(e[i].trigger); }
    free(e);
}
static void set_free_bodies(ShortcutSet *s) {
    g_free(s->session_path); g_free(s->req_path);
    free_entries(s->entries, s->n_entries);
}
static char *dup_slice(const uint8_t *b, uint64_t len) {
    if (!b || !len || len > 1024 || !g_utf8_validate((const char *)b, (gssize)len, NULL)) return NULL;
    return g_strndup((const char *)b, (gsize)len);
}
// Exact set match between a variant string array's ids and the set's
// canonicals, via borrowed ids and a bounded used[] bitmap.
static bool ids_match(GVariant *arr, ShortcutSet *s) {
    guint n = g_variant_n_children(arr);
    if (n != s->n_entries || n > MAX_ENTRIES) return false;
    bool used[MAX_ENTRIES] = {0};
    for (guint i = 0; i < n; i++) {
        GVariant *entry = g_variant_get_child_value(arr, (gsize)i);
        GVariant *id_v = g_variant_get_child_value(entry, 0);
        const char *id = g_variant_get_string(id_v, NULL);
        bool found = false;
        for (size_t j = 0; j < s->n_entries; j++) {
            if (!used[j] && strcmp(id, s->entries[j].canonical) == 0) { used[j] = true; found = true; break; }
        }
        g_variant_unref(id_v);
        g_variant_unref(entry);
        if (!found) return false;
    }
    return true;
}

// GDBus queues these calls without waiting for a reply. Hold lock so a
// delayed close never addresses a new process owning the desktop name.
static void call_close(const char *path, const char *iface) {
    if (!owner_unique || !path) return;
    g_dbus_connection_call(conn, owner_unique, path, iface, "Close", NULL, NULL,
                           G_DBUS_CALL_FLAGS_NONE, -1, NULL, NULL, NULL);
}
static void unsub_slot(ShortcutSet *s) {
    if (s->req_sub) { g_dbus_connection_signal_unsubscribe(conn, s->req_sub); s->req_sub = 0; }
    if (s->close_sub) { g_dbus_connection_signal_unsubscribe(conn, s->close_sub); s->close_sub = 0; }
}
static void clear_slot_locked(ShortcutSet *s) {
    unsub_slot(s);
    call_close(s->req_path, REQUEST_IFACE);
    call_close(s->session_path, SESSION_IFACE);
    set_free_bodies(s);
    *s = (ShortcutSet){0};
}

static char *object_path(const char *kind, const char *token) {
    const char *unique = g_dbus_connection_get_unique_name(conn);
    if (!unique || *unique != ':') return NULL;
    char *sender = g_strdelimit(g_strdup(unique + 1), ".", '_');
    char *path = g_strdup_printf(PORTAL_PATH "/%s/%s/%s", kind, sender, token);
    g_free(sender);
    return path;
}

static bool valid_session_path(const char *path) {
    if (!g_variant_is_object_path(path)) return false;
    char *prefix = object_path("session", "");
    bool valid = prefix && g_str_has_prefix(path, prefix) && !strchr(path + strlen(prefix), '/');
    g_free(prefix);
    return valid && g_strcmp0(path, live_set.session_path) != 0;
}

static void on_response(GDBusConnection *c, const char *sender, const char *path,
                        const char *iface, const char *signal, GVariant *params, gpointer data);
static void on_activated(GDBusConnection *c, const char *sender, const char *path,
                         const char *iface, const char *signal, GVariant *params, gpointer data);
static void on_changed(GDBusConnection *c, const char *sender, const char *path,
                       const char *iface, const char *signal, GVariant *params, gpointer data);
static void on_session_closed(GDBusConnection *c, const char *sender, const char *path,
                              const char *iface, const char *signal, GVariant *params, gpointer data);

static void subscribe_response(ShortcutSet *p) {
    if (p->req_sub) g_dbus_connection_signal_unsubscribe(conn, p->req_sub);
    p->req_sub = g_dbus_connection_signal_subscribe(
        conn, owner_unique, REQUEST_IFACE, "Response", p->req_path, NULL,
        G_DBUS_SIGNAL_FLAGS_NONE, on_response, NULL, NULL);
}
static void subscribe_closed(ShortcutSet *p) {
    if (p->close_sub) g_dbus_connection_signal_unsubscribe(conn, p->close_sub);
    p->close_sub = g_dbus_connection_signal_subscribe(
        conn, owner_unique, SESSION_IFACE, "Closed", p->session_path, NULL,
        G_DBUS_SIGNAL_FLAGS_NONE, on_session_closed, NULL, NULL);
}

static bool past_deadline_locked(void) {
    return g_get_monotonic_time() >= deadline_us;
}

// Response may be delivered before the method reply. Only the matching
// phase may change its subscription, never the next request's.
static void method_reply(GObject *source, GAsyncResult *res, gpointer data, int phase) {
    uint64_t token = (uint64_t)(uintptr_t)data;
    GVariant *reply = g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), res, NULL);
    g_mutex_lock(&lock);
    ShortcutSet *p = &pending_set;
    if (p->present && p->token == token && p->phase == phase) {
        if (past_deadline_locked()) p->phase = PH_TIMEOUT;
        else if (!reply) p->phase = PH_LOST;
        else {
            const char *handle;
            g_variant_get(reply, "(&o)", &handle);
            if (g_strcmp0(handle, p->req_path) != 0) {
                g_free(p->req_path);
                p->req_path = g_strdup(handle);
                subscribe_response(p);
            }
        }
    }
    g_mutex_unlock(&lock);
    if (reply) g_variant_unref(reply);
}

static void on_create_reply(GObject *source, GAsyncResult *res, gpointer data) {
    method_reply(source, res, data, PH_CREATING);
}
static void on_bind_reply(GObject *source, GAsyncResult *res, gpointer data) {
    method_reply(source, res, data, PH_BINDING);
}

static void issue_bind(uint64_t token) {
    char tok[48];
    snprintf(tok, sizeof(tok), "sigil_shortcuts_bind_%llu", (unsigned long long)++req_counter);
    GVariant *params = NULL;
    g_mutex_lock(&lock);
    ShortcutSet *p = &pending_set;
    if (!p->present || p->token != token || p->phase != PH_BINDING || !owner_unique || past_deadline_locked()) {
        g_mutex_unlock(&lock);
        return;
    }
    g_free(p->req_path);
    p->req_path = object_path("request", tok);
    if (!p->req_path) { p->phase = PH_LOST; g_mutex_unlock(&lock); return; }
    subscribe_response(p);
    GVariantBuilder arr;
    g_variant_builder_init(&arr, G_VARIANT_TYPE("a(sa{sv})"));
    for (size_t i = 0; i < p->n_entries; i++) {
        GVariantBuilder info;
        g_variant_builder_init(&info, G_VARIANT_TYPE("a{sv}"));
        g_variant_builder_add(&info, "{sv}", "description", g_variant_new_string(p->entries[i].canonical));
        g_variant_builder_add(&info, "{sv}", "preferred_trigger", g_variant_new_string(p->entries[i].trigger));
        g_variant_builder_add_value(&arr, g_variant_new("(sa{sv})", p->entries[i].canonical, &info));
    }
    GVariantBuilder opts;
    g_variant_builder_init(&opts, G_VARIANT_TYPE("a{sv}"));
    g_variant_builder_add(&opts, "{sv}", "handle_token", g_variant_new_string(tok));
    params = g_variant_new("(oa(sa{sv})sa{sv})", p->session_path, &arr, "", &opts);
    g_dbus_connection_call(conn, owner_unique, PORTAL_PATH, PORTAL_IFACE, "BindShortcuts", params,
                           G_VARIANT_TYPE("(o)"), G_DBUS_CALL_FLAGS_NONE, -1, NULL,
                           on_bind_reply, (gpointer)(uintptr_t)token);
    g_mutex_unlock(&lock);
}

static gboolean start_create(gpointer data) {
    uint64_t token = (uint64_t)(uintptr_t)data;
    g_mutex_lock(&lock);
    ShortcutSet *p = &pending_set;
    if (!p->present || p->token != token || p->phase != PH_CREATING || p->create_started) {
        g_mutex_unlock(&lock);
        return G_SOURCE_REMOVE;
    }
    if (!owner_unique) { // cold start: queue until on_appeared, unless the
        // initial vanish already proved the portal absent
        if (owner_absent_seen) p->phase = PH_LOST;
        g_mutex_unlock(&lock);
        return G_SOURCE_REMOVE;
    }
    p->create_started = true;
    char tok[48], sess_tok[48];
    snprintf(tok, sizeof(tok), "sigil_shortcuts_create_%llu", (unsigned long long)++req_counter);
    snprintf(sess_tok, sizeof(sess_tok), "sigil_shortcuts_session_%llu", (unsigned long long)++req_counter);
    g_free(p->req_path);
    p->req_path = object_path("request", tok);
    if (!p->req_path) { p->phase = PH_LOST; g_mutex_unlock(&lock); return G_SOURCE_REMOVE; }
    subscribe_response(p);
    GVariantBuilder opts;
    g_variant_builder_init(&opts, G_VARIANT_TYPE("a{sv}"));
    g_variant_builder_add(&opts, "{sv}", "handle_token", g_variant_new_string(tok));
    g_variant_builder_add(&opts, "{sv}", "session_handle_token", g_variant_new_string(sess_tok));
    GVariant *params = g_variant_new("(a{sv})", &opts);
    g_dbus_connection_call(conn, owner_unique, PORTAL_PATH, PORTAL_IFACE, "CreateSession", params,
                           G_VARIANT_TYPE("(o)"), G_DBUS_CALL_FLAGS_NONE, -1, NULL,
                           on_create_reply, (gpointer)(uintptr_t)token);
    g_mutex_unlock(&lock);
    return G_SOURCE_REMOVE;
}

static void on_response(GDBusConnection *c, const char *sender, const char *path,
                        const char *iface, const char *signal, GVariant *params, gpointer data) {
    (void)c; (void)iface; (void)signal; (void)data;
    if (!g_variant_is_of_type(params, G_VARIANT_TYPE("(ua{sv})"))) return;
    guint32 code = 0;
    GVariant *results = NULL;
    g_variant_get(params, "(u@a{sv})", &code, &results);
    bool do_bind = false;
    uint64_t bind_token = 0;
    g_mutex_lock(&lock);
    ShortcutSet *p = &pending_set;
    if (!p->present || !p->req_path || strcmp(path, p->req_path) != 0 ||
        !owner_unique || !sender || strcmp(sender, owner_unique) != 0 ||
        (p->phase != PH_CREATING && p->phase != PH_BINDING)) {
        if (results) g_variant_unref(results);
        g_mutex_unlock(&lock);
        return;
    }
    int phase = p->phase;
    if (p->req_sub) { g_dbus_connection_signal_unsubscribe(conn, p->req_sub); p->req_sub = 0; }
    g_free(p->req_path); p->req_path = NULL;
    if (past_deadline_locked()) {
        p->phase = PH_TIMEOUT;
    } else if (phase == PH_CREATING) {
        char *session = NULL;
        if (code == 0 && results && g_variant_lookup(results, "session_handle", "&s", &session) &&
            session && valid_session_path(session))
            p->session_path = g_strdup(session);
        if (p->session_path) {
            subscribe_closed(p);
            p->phase = PH_BINDING;
            do_bind = true;
            bind_token = p->token;
        } else {
            p->phase = code == 1 ? PH_CANCELLED : PH_LOST;
        }
    } else {
        if (code == 1) p->phase = PH_CANCELLED;
        else if (code != 0) p->phase = PH_LOST;
        else {
            GVariant *arr = results ? g_variant_lookup_value(results, "shortcuts",
                                                            G_VARIANT_TYPE("a(sa{sv})")) : NULL;
            bool ok = arr && ids_match(arr, p);
            if (arr) g_variant_unref(arr);
            p->phase = ok ? PH_FULL : PH_PARTIAL;
        }
    }
    if (results) g_variant_unref(results);
    g_mutex_unlock(&lock);
    if (do_bind) issue_bind(bind_token);
}

static void on_activated(GDBusConnection *c, const char *sender, const char *path,
                         const char *iface, const char *signal, GVariant *params, gpointer data) {
    (void)c; (void)path; (void)iface; (void)signal; (void)data;
    if (!g_variant_is_of_type(params, G_VARIANT_TYPE("(osta{sv})"))) return;
    const char *session = NULL, *canonical = NULL;
    uint64_t ts = 0;
    GVariant *opts = NULL;
    g_variant_get(params, "(&o&st@a{sv})", &session, &canonical, &ts, &opts);
    if (opts) g_variant_unref(opts);
    uint64_t host = 0;
    uint32_t kind = 0, numeric = 0;
    bool hit = false;
    g_mutex_lock(&lock);
    if (live_set.present && live_set.session_path && session &&
        strcmp(session, live_set.session_path) == 0 &&
        owner_unique && sender && strcmp(sender, owner_unique) == 0) {
        for (size_t i = 0; i < live_set.n_entries; i++) {
            if (strcmp(canonical, live_set.entries[i].canonical) == 0) {
                numeric = live_set.entries[i].numeric;
                host = live_set.host;
                kind = live_set.event_kind;
                hit = true;
                break;
            }
        }
    }
    g_mutex_unlock(&lock);
    if (hit) (void)blood_ui_post_event(host, kind, 0, (int64_t)numeric, 0);
}

// A zero id wakes the UI to retire the lost session without routing a key.
static void lose_live_locked(void) {
    uint64_t host = live_set.host;
    uint32_t kind = live_set.event_kind;
    clear_slot_locked(&live_set);
    (void)blood_ui_post_event(host, kind, 0, 0, 0);
}

static void on_changed(GDBusConnection *c, const char *sender, const char *path,
                       const char *iface, const char *signal, GVariant *params, gpointer data) {
    (void)c; (void)path; (void)iface; (void)signal; (void)data;
    if (!g_variant_is_of_type(params, G_VARIANT_TYPE("(oa(sa{sv}))"))) return;
    const char *session = NULL;
    GVariant *arr = NULL;
    g_variant_get(params, "(&o@a(sa{sv}))", &session, &arr);
    if (!arr) return;
    g_mutex_lock(&lock);
    if (session && owner_unique && sender && strcmp(sender, owner_unique) == 0) {
        if (live_set.present && live_set.session_path &&
            strcmp(session, live_set.session_path) == 0 && !ids_match(arr, &live_set)) {
            lose_live_locked();
        } else if (pending_set.present && pending_set.session_path &&
                   strcmp(session, pending_set.session_path) == 0 &&
                   pending_set.phase == PH_FULL && !ids_match(arr, &pending_set)) {
            pending_set.phase = PH_LOST;
        }
    }
    g_mutex_unlock(&lock);
    g_variant_unref(arr);
}

static void on_session_closed(GDBusConnection *c, const char *sender, const char *path,
                              const char *iface, const char *signal, GVariant *params, gpointer data) {
    (void)c; (void)iface; (void)signal; (void)data; (void)params;
    g_mutex_lock(&lock);
    if (!owner_unique || !sender || strcmp(sender, owner_unique) != 0) {
        g_mutex_unlock(&lock);
        return;
    }
    if (live_set.present && live_set.session_path && strcmp(path, live_set.session_path) == 0) {
        g_clear_pointer(&live_set.session_path, g_free);
        lose_live_locked();
    } else if (pending_set.present && pending_set.session_path &&
               strcmp(path, pending_set.session_path) == 0) {
        unsub_slot(&pending_set);
        g_clear_pointer(&pending_set.session_path, g_free);
        if (pending_set.phase == PH_CREATING || pending_set.phase == PH_BINDING || pending_set.phase == PH_FULL)
            pending_set.phase = PH_LOST;
    }
    g_mutex_unlock(&lock);
}

static void on_appeared(GDBusConnection *c, const char *name, const char *owner, gpointer data) {
    (void)c; (void)name; (void)data;
    uint64_t token = 0;
    bool queued = false;
    g_mutex_lock(&lock);
    g_free(owner_unique);
    owner_unique = g_strdup(owner);
    owner_absent_seen = false;
    if (act_sub) g_dbus_connection_signal_unsubscribe(conn, act_sub);
    if (chg_sub) g_dbus_connection_signal_unsubscribe(conn, chg_sub);
    act_sub = g_dbus_connection_signal_subscribe(
        conn, owner, PORTAL_IFACE, "Activated", PORTAL_PATH, NULL,
        G_DBUS_SIGNAL_FLAGS_NONE, on_activated, NULL, NULL);
    chg_sub = g_dbus_connection_signal_subscribe(
        conn, owner, PORTAL_IFACE, "ShortcutsChanged", PORTAL_PATH, NULL,
        G_DBUS_SIGNAL_FLAGS_NONE, on_changed, NULL, NULL);
    if (pending_set.present && pending_set.phase == PH_CREATING && !pending_set.create_started) {
        token = pending_set.token;
        queued = true;
    }
    g_mutex_unlock(&lock);
    if (queued && ctx) g_main_context_invoke(ctx, start_create, (gpointer)(uintptr_t)token);
}

static void on_vanished(GDBusConnection *c, const char *name, gpointer data) {
    (void)c; (void)name; (void)data;
    g_mutex_lock(&lock);
    g_free(owner_unique);
    owner_unique = NULL;
    owner_absent_seen = true;
    if (act_sub) { g_dbus_connection_signal_unsubscribe(conn, act_sub); act_sub = 0; }
    if (chg_sub) { g_dbus_connection_signal_unsubscribe(conn, chg_sub); chg_sub = 0; }
    if (live_set.present) lose_live_locked();
    if (pending_set.present &&
        (pending_set.phase == PH_CREATING || pending_set.phase == PH_BINDING || pending_set.phase == PH_FULL)) {
        unsub_slot(&pending_set);
        g_free(pending_set.session_path); pending_set.session_path = NULL;
        g_free(pending_set.req_path); pending_set.req_path = NULL;
        pending_set.phase = PH_LOST;
    }
    g_mutex_unlock(&lock);
}

static void on_bus_ready(GObject *source, GAsyncResult *res, gpointer data) {
    (void)source; (void)data;
    GError *err = NULL;
    GDBusConnection *c = g_bus_get_finish(res, &err);
    if (err) g_error_free(err);
    if (!g_atomic_int_get(&running)) { if (c) g_object_unref(c); return; }
    if (!c) {
        g_mutex_lock(&lock);
        owner_absent_seen = true;
        if (pending_set.present && pending_set.phase == PH_CREATING) pending_set.phase = PH_LOST;
        g_mutex_unlock(&lock);
        return;
    }
    conn = c; // shared connection: unref only at thread exit, never close
    g_dbus_connection_set_exit_on_close(conn, FALSE);
    watch_id = g_bus_watch_name_on_connection(conn, PORTAL_DEST, G_BUS_NAME_WATCHER_FLAGS_AUTO_START,
                                             on_appeared, on_vanished, NULL, NULL);
}

static gpointer portal_thread(gpointer data) {
    (void)data;
    g_main_context_push_thread_default(ctx);
    g_bus_get(G_BUS_TYPE_SESSION, NULL, on_bus_ready, NULL);
    while (g_atomic_int_get(&running)) {
        g_main_context_iteration(ctx, TRUE);
    }
    // Thread-exit cleanup: close live/pending bus objects to the exact
    // owner, drain briefly, then drop subscriptions and our ref.
    g_mutex_lock(&lock);
    clear_slot_locked(&live_set);
    clear_slot_locked(&pending_set);
    if (act_sub) { g_dbus_connection_signal_unsubscribe(conn, act_sub); act_sub = 0; }
    if (chg_sub) { g_dbus_connection_signal_unsubscribe(conn, chg_sub); chg_sub = 0; }
    if (watch_id) { g_bus_unwatch_name(watch_id); watch_id = 0; }
    g_mutex_unlock(&lock);
    {
        int n = 0;
        while (n < 16 && g_main_context_pending(ctx)) {
            g_main_context_iteration(ctx, FALSE);
            n++;
        }
    }
    if (conn) { g_object_unref(conn); conn = NULL; }
    g_free(owner_unique);
    owner_unique = NULL;
    g_main_context_pop_thread_default(ctx);
    return NULL;
}

static bool ensure_started_locked(void) {
    if (shutdown_done) return false;
    if (!worker) {
        ctx = g_main_context_new();
        g_atomic_int_set(&running, 1);
        worker = g_thread_new("sigil-portal", portal_thread, NULL);
        if (!worker) return false;
    }
    return true;
}

// --- Blood ABI (main thread) ---

uint64_t sigil_portal_begin(uint64_t host, uint32_t event_kind) {
    if (!sigil_use_wayland()) return 0;
    g_mutex_lock(&lock);
    if (shutdown_done || pending_set.present || !ensure_started_locked()) {
        g_mutex_unlock(&lock);
        return 0;
    }
    uint64_t token = ++next_token;
    if (token == 0) token = ++next_token;
    memset(&pending_set, 0, sizeof(pending_set));
    pending_set.present = true;
    pending_set.token = token;
    pending_set.host = host;
    pending_set.event_kind = event_kind;
    pending_set.phase = PH_STAGED;
    g_mutex_unlock(&lock);
    return token;
}

bool sigil_portal_add(uint64_t token, uint32_t id, const uint8_t *name, uint64_t name_len,
                      const uint8_t *trigger, uint64_t trigger_len) {
    if (id == 0) return false;
    char *canonical = dup_slice(name, name_len);
    char *trig = dup_slice(trigger, trigger_len);
    if (!canonical || !trig) { g_free(canonical); g_free(trig); return false; }
    g_mutex_lock(&lock);
    ShortcutSet *p = &pending_set;
    bool ok = p->present && p->token == token && p->phase == PH_STAGED && p->n_entries < MAX_ENTRIES;
    for (size_t i = 0; ok && i < p->n_entries; i++)
        if (strcmp(p->entries[i].canonical, canonical) == 0) ok = false;
    if (ok) {
        Entry *ns = (Entry *)realloc(p->entries, (p->n_entries + 1) * sizeof(Entry));
        if (!ns) ok = false;
        else {
            p->entries = ns;
            p->entries[p->n_entries].canonical = canonical;
            p->entries[p->n_entries].trigger = trig;
            p->entries[p->n_entries].numeric = id;
            p->n_entries++;
            canonical = NULL; trig = NULL;
        }
    }
    g_mutex_unlock(&lock);
    g_free(canonical);
    g_free(trig);
    return ok;
}

bool sigil_portal_submit(uint64_t token) {
    g_mutex_lock(&lock);
    ShortcutSet *p = &pending_set;
    if (!p->present || p->token != token || p->phase != PH_STAGED || p->n_entries == 0 || !worker) {
        g_mutex_unlock(&lock);
        return false;
    }
    p->phase = PH_CREATING;
    deadline_us = g_get_monotonic_time() + CONSENT_TIMEOUT_US;
    g_mutex_unlock(&lock);
    g_main_context_invoke(ctx, start_create, (gpointer)(uintptr_t)token);
    return true;
}

static int poll_code_locked(uint64_t token) {
    ShortcutSet *p = &pending_set;
    if (p->present && p->token == token) {
        switch (p->phase) {
        case PH_FULL: return 1;
        case PH_CANCELLED: return 2;
        case PH_PARTIAL: return 4;
        case PH_TIMEOUT: return 5;
        case PH_LOST: return 3;
        default: return 0;
        }
    }
    if (live_set.present && live_set.token == token) return 1;
    return 3;
}

uint32_t sigil_portal_poll(uint64_t token) {
    g_mutex_lock(&lock);
    ShortcutSet *p = &pending_set;
    if (p->present && p->token == token &&
        (p->phase == PH_CREATING || p->phase == PH_BINDING) &&
        past_deadline_locked()) {
        unsub_slot(p);
        call_close(p->req_path, REQUEST_IFACE);
        call_close(p->session_path, SESSION_IFACE);
        g_clear_pointer(&p->req_path, g_free);
        g_clear_pointer(&p->session_path, g_free);
        p->phase = PH_TIMEOUT;
    }
    uint32_t code = (uint32_t)poll_code_locked(token);
    g_mutex_unlock(&lock);
    return code;
}

bool sigil_portal_finish(uint64_t token, bool accept) {
    g_mutex_lock(&lock);
    ShortcutSet *p = &pending_set;
    bool matched = p->present && p->token == token;
    bool promote = matched && accept && p->phase == PH_FULL;
    if (promote) {
        clear_slot_locked(&live_set);
        live_set = *p;
        *p = (ShortcutSet){0};
    } else if (matched) {
        clear_slot_locked(p);
    }
    g_mutex_unlock(&lock);
    return matched && (!accept || promote);
}

bool sigil_portal_shutdown(void) {
    g_mutex_lock(&lock);
    if (shutdown_done) { g_mutex_unlock(&lock); return true; }
    shutdown_done = true;
    GThread *th = worker;
    GMainContext *c = ctx;
    g_mutex_unlock(&lock);
    g_atomic_int_set(&running, 0);
    if (c) g_main_context_wakeup(c);
    if (th) g_thread_join(th);
    // Worker has exited: no callback can touch the sets now.
    g_mutex_lock(&lock);
    worker = NULL;
    ctx = NULL;
    g_mutex_unlock(&lock);
    if (c) g_main_context_unref(c);
    return true;
}