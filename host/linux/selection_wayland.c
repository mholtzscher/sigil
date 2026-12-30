// Dedicated Wayland clipboard transport over ext_data_control_v1 (preferred) or
// zwlr_data_control_v1, on a private libwayland-client connection owned by one
// pump thread. No input grabs, no primary selection. Missing protocol/seat or
// any transport error fails closed (publish returns 0, read returns false).
//
// The pump thread owns every wl_proxy and the published clip, serves outgoing
// source requests with bounded poll/write loops off the caller's thread, and
// only receives clipboard data inside a read request. Offer MIME lists are
// tracked per selection event; a read preflights the full list through
// sigil_clip_choose before any receive, requires the exact expected revision
// before and after, and wipes its output on any failure. sigil_wl_shutdown
// must not run concurrently with publish/read. Interface definitions below
// follow the ext/wlr data-control wire signatures (no generated files).

#ifndef _GNU_SOURCE
#define _GNU_SOURCE 1
#endif
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
#include "clipboard.h"

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>

#define WL_MAX_OFFERS 16
#define WL_MAX_MIMES 64
#define WL_MAX_MIME_LEN 255
#define WL_SYNC_MS 2000
#define WL_IO_MS 2000

// --- ext/zwlr data-control interfaces (set_selection takes no serial) ---

static const struct wl_interface ext_manager_iface, ext_device_iface, ext_source_iface, ext_offer_iface;
static const struct wl_interface zwlr_manager_iface, zwlr_device_iface, zwlr_source_iface, zwlr_offer_iface;

static const struct wl_message dc_source_methods[] = {{"offer", "s", NULL}, {"destroy", "", NULL}};
static const struct wl_message dc_source_events[] = {{"send", "sh", NULL}, {"cancelled", "", NULL}};
static const struct wl_message dc_offer_methods[] = {{"receive", "sh", NULL}, {"destroy", "", NULL}};
static const struct wl_message dc_offer_events[] = {{"offer", "s", NULL}};

static const struct wl_interface *ext_mgr_src[] = {&ext_source_iface};
static const struct wl_interface *ext_mgr_dev[] = {&ext_device_iface, &wl_seat_interface};
static const struct wl_interface *ext_dev_src[] = {&ext_source_iface};
static const struct wl_interface *ext_dev_offer[] = {&ext_offer_iface};
static const struct wl_message ext_manager_methods[] = {
    {"create_data_source", "n", ext_mgr_src}, {"get_data_device", "no", ext_mgr_dev}, {"destroy", "", NULL}};
static const struct wl_message ext_device_methods[] = {
    {"set_selection", "?o", ext_dev_src}, {"destroy", "", NULL}, {"set_primary_selection", "?o", ext_dev_src}};
static const struct wl_message ext_device_events[] = {
    {"data_offer", "n", ext_dev_offer}, {"selection", "?o", ext_dev_offer},
    {"finished", "", NULL}, {"primary_selection", "?o", ext_dev_offer}};

static const struct wl_interface *zwlr_mgr_src[] = {&zwlr_source_iface};
static const struct wl_interface *zwlr_mgr_dev[] = {&zwlr_device_iface, &wl_seat_interface};
static const struct wl_interface *zwlr_dev_src[] = {&zwlr_source_iface};
static const struct wl_interface *zwlr_dev_offer[] = {&zwlr_offer_iface};
static const struct wl_message zwlr_manager_methods[] = {
    {"create_data_source", "n", zwlr_mgr_src}, {"get_data_device", "no", zwlr_mgr_dev}, {"destroy", "", NULL}};
static const struct wl_message zwlr_device_methods[] = {
    {"set_selection", "?o", zwlr_dev_src}, {"destroy", "", NULL}, {"set_primary_selection", "?o", zwlr_dev_src}};
static const struct wl_message zwlr_device_events[] = {
    {"data_offer", "n", zwlr_dev_offer}, {"selection", "?o", zwlr_dev_offer},
    {"finished", "", NULL}, {"primary_selection", "?o", zwlr_dev_offer}};

static const struct wl_interface ext_manager_iface = {"ext_data_control_manager_v1", 1, 3, ext_manager_methods, 0, NULL};
static const struct wl_interface ext_device_iface = {"ext_data_control_device_v1", 1, 3, ext_device_methods, 4, ext_device_events};
static const struct wl_interface ext_source_iface = {"ext_data_control_source_v1", 1, 2, dc_source_methods, 2, dc_source_events};
static const struct wl_interface ext_offer_iface = {"ext_data_control_offer_v1", 1, 2, dc_offer_methods, 1, dc_offer_events};
static const struct wl_interface zwlr_manager_iface = {"zwlr_data_control_manager_v1", 2, 3, zwlr_manager_methods, 0, NULL};
static const struct wl_interface zwlr_device_iface = {"zwlr_data_control_device_v1", 2, 3, zwlr_device_methods, 4, zwlr_device_events};
static const struct wl_interface zwlr_source_iface = {"zwlr_data_control_source_v1", 1, 2, dc_source_methods, 2, dc_source_events};
static const struct wl_interface zwlr_offer_iface = {"zwlr_data_control_offer_v1", 1, 2, dc_offer_methods, 1, dc_offer_events};

// --- pump-owned state (only the pump thread touches proxies/offers) ---

enum { WL_PROTO_EXT = 0, WL_PROTO_ZWLR = 1 };

typedef struct {
    bool used, bad;
    struct wl_proxy *proxy;
    char *mimes[WL_MAX_MIMES];
    size_t count;
} WlOffer;

static struct wl_display *display_;
static struct wl_proxy *registry_, *manager_, *seat_, *device_, *source_;
static const struct wl_interface *iface_manager_, *iface_device_;
static int proto_;
static bool connected_, collecting_;
static uint32_t manager_name_, seat_name_;
static uint32_t cand_ext_name_, cand_ext_ver_, cand_zwlr_name_, cand_zwlr_ver_, cand_seat_name_, cand_seat_ver_;
static bool flag_manager_gone_, flag_seat_gone_;
static SigilClip published_;
static struct wl_proxy *pending_src_, *own_offer_;
static bool pending_acked_, pending_cancelled_;
static uint64_t pending_ack_rev_;
static const char *pending_names_[10];
static size_t pending_n_;
static WlOffer offers_[WL_MAX_OFFERS];
static int current_offer_ = -1;
// Published revision: 0 while unavailable (no connection/device), else the
// current generation. counter_ is pump-local and monotonic across epochs
// (never reset), so a generation published after a loss can never equal
// any pre-loss revision an old request might present.
static _Atomic uint64_t revision_;
static uint64_t counter_; // pump-local only: issues the next published value

// --- request mailbox (callers block until the pump answers) ---

enum { REQ_NONE = 0, REQ_PUBLISH, REQ_READ };
static pthread_mutex_t lock_ = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t cond_ = PTHREAD_COND_INITIALIZER;
static pthread_t pump_thread_;
static bool pump_started_, shutting_;
enum { MB_EMPTY = 0, MB_BUSY, MB_DONE };
static int mailbox_;
static uint64_t req_gen_, done_gen_;
static int req_kind_;
static SigilClip *req_clip_;
static uint64_t req_expected_, req_result_rev_;
static bool req_explicit_, req_ok_;
static SigilClip *req_out_;
static _Atomic bool stop_;
static int wake_r_ = -1, wake_w_ = -1;

static uint64_t published_rev(void) { return atomic_load_explicit(&revision_, memory_order_relaxed); }
static void publish_generation(void) { // pump thread only
    atomic_store_explicit(&revision_, ++counter_, memory_order_relaxed);
}
static void invalidate_generation(void) { // pump thread only: unavailable != a new clipboard
    atomic_store_explicit(&revision_, 0, memory_order_relaxed);
}

static uint64_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000u + (uint64_t)ts.tv_nsec / 1000000u;
}

// Milliseconds until deadline, clamped at 0 (never negative, so poll never sees -1 here).
static int ms_left(uint64_t deadline) {
    uint64_t now = now_ms();
    if (now >= deadline) return 0;
    uint64_t r = deadline - now;
    return r > 0x3fffffffu ? 0x3fffffff : (int)r;
}

static void secure_wipe(void *p, size_t n) {
    volatile uint8_t *v = (volatile uint8_t *)p;
    for (size_t i = 0; i < n; i++) v[i] = 0;
}

static void destroy_request(struct wl_proxy *p, uint32_t opcode) {
    if (!p) return;
    wl_proxy_marshal(p, opcode);
    wl_proxy_destroy(p);
}

static void free_offer(int idx, bool destroy_proxy) {
    if (idx < 0 || idx >= WL_MAX_OFFERS || !offers_[idx].used) return;
    if (destroy_proxy && offers_[idx].proxy) destroy_request(offers_[idx].proxy, 1);
    for (size_t i = 0; i < offers_[idx].count; i++) {
        if (offers_[idx].mimes[i]) { secure_wipe(offers_[idx].mimes[i], strlen(offers_[idx].mimes[i])); free(offers_[idx].mimes[i]); }
    }
    memset(&offers_[idx], 0, sizeof(offers_[idx]));
    if (current_offer_ == idx) current_offer_ = -1;
}

static void cleanup_connection(void) {
    if (source_) { destroy_request(source_, 1); source_ = NULL; }
    sigil_clip_wipe(&published_);
    for (int i = 0; i < WL_MAX_OFFERS; i++) free_offer(i, true);
    current_offer_ = -1;
    if (device_) { destroy_request(device_, 1); device_ = NULL; }
    if (seat_) { wl_proxy_destroy(seat_); seat_ = NULL; }
    if (manager_) { destroy_request(manager_, 2); manager_ = NULL; }
    if (registry_) { wl_proxy_destroy(registry_); registry_ = NULL; }
    if (display_) { wl_display_disconnect(display_); display_ = NULL; }
    connected_ = collecting_ = false;
    pending_src_ = own_offer_ = NULL;
    pending_acked_ = pending_cancelled_ = false;
    pending_ack_rev_ = 0;
    pending_n_ = 0;
    flag_manager_gone_ = flag_seat_gone_ = false;
    manager_name_ = seat_name_ = 0;
    cand_ext_name_ = cand_ext_ver_ = cand_zwlr_name_ = cand_zwlr_ver_ = cand_seat_name_ = cand_seat_ver_ = 0;
    iface_manager_ = iface_device_ = NULL;
    invalidate_generation();
}

// --- listeners ---

static void offer_mime_event(void *data, struct wl_proxy *proxy, const char *mime) {
    (void)proxy;
    WlOffer *o = (WlOffer *)data;
    if (!o || !o->used) return;
    if (!mime || o->count >= WL_MAX_MIMES || strlen(mime) > WL_MAX_MIME_LEN) { o->bad = true; return; }
    char *copy = strdup(mime);
    if (!copy) { o->bad = true; return; }
    o->mimes[o->count++] = copy;
}
static const struct { void (*offer)(void *, struct wl_proxy *, const char *); } offer_listener_ = {offer_mime_event};

static int find_offer(struct wl_proxy *proxy) {
    for (int i = 0; i < WL_MAX_OFFERS; i++)
        if (offers_[i].used && offers_[i].proxy == proxy) return i;
    return -1;
}

static void device_data_offer(void *data, struct wl_proxy *proxy, struct wl_proxy *offer);
static void device_selection(void *data, struct wl_proxy *proxy, struct wl_proxy *offer);
static void device_finished(void *data, struct wl_proxy *proxy);
// The common outgoing list already includes both marker names.
static bool offer_matches_pending(int idx) {
    if (offers_[idx].bad || offers_[idx].count != pending_n_) return false;
    for (size_t i = 0; i < pending_n_; i++) {
        bool found = false;
        for (size_t k = 0; k < offers_[idx].count; k++)
            if (strcasecmp(offers_[idx].mimes[k], pending_names_[i]) == 0) found = true;
        if (!found) return false;
    }
    return true;
}
static void device_primary(void *data, struct wl_proxy *proxy, struct wl_proxy *offer) {
    (void)data; (void)proxy;
    if (!offer) return; // primary selection is out of scope; always release its offer
    int idx = find_offer(offer);
    if (idx >= 0) free_offer(idx, true);
    else destroy_request(offer, 1);
}
typedef struct {
    void (*data_offer)(void *, struct wl_proxy *, struct wl_proxy *);
    void (*selection)(void *, struct wl_proxy *, struct wl_proxy *);
    void (*finished)(void *, struct wl_proxy *);
    void (*primary_selection)(void *, struct wl_proxy *, struct wl_proxy *);
} WlDeviceListener;
static const WlDeviceListener device_listener_ = {device_data_offer, device_selection, device_finished, device_primary};

static void device_data_offer(void *data, struct wl_proxy *proxy, struct wl_proxy *offer) {
    (void)data; (void)proxy;
    int idx = -1;
    for (int i = 0; i < WL_MAX_OFFERS; i++) if (!offers_[i].used) { idx = i; break; }
    if (idx < 0 || !offer) { if (offer) destroy_request(offer, 1); return; }
    memset(&offers_[idx], 0, sizeof(offers_[idx]));
    offers_[idx].used = true;
    offers_[idx].proxy = offer;
    wl_proxy_set_user_data(offer, &offers_[idx]);
    wl_proxy_add_listener(offer, (void (**)(void))&offer_listener_, &offers_[idx]);
}

static void device_selection(void *data, struct wl_proxy *proxy, struct wl_proxy *offer) {
    (void)data; (void)proxy;
    int next = -1;
    if (offer) {
        next = find_offer(offer);
        if (next < 0) destroy_request(offer, 1);
    }
    if (current_offer_ >= 0 && current_offer_ != next) free_offer(current_offer_, true);
    current_offer_ = next;
    publish_generation();
    if (next >= 0 && pending_src_ && !pending_acked_ && offer_matches_pending(next)) {
        pending_acked_ = true;
        pending_ack_rev_ = published_rev();
        own_offer_ = offers_[next].proxy;
    } else if (next < 0 || offers_[next].proxy != own_offer_) {
        own_offer_ = NULL;
    }
}

static void device_finished(void *data, struct wl_proxy *proxy) {
    (void)data; (void)proxy;
    own_offer_ = NULL;
    pending_cancelled_ = true;
    for (int i = 0; i < WL_MAX_OFFERS; i++) free_offer(i, true);
    current_offer_ = -1;
    if (device_) { destroy_request(device_, 1); device_ = NULL; }
    invalidate_generation();
}

static bool write_all_bounded(int fd, const uint8_t *data, size_t len) {
    int flags = fcntl(fd, F_GETFL);
    if (flags < 0 || fcntl(fd, F_SETFL, flags | O_NONBLOCK) < 0) return false;
    uint64_t deadline = now_ms() + WL_IO_MS;
    size_t off = 0;
    while (off < len) {
        if (atomic_load_explicit(&stop_, memory_order_relaxed)) return false;
        struct pollfd pfd = {fd, POLLOUT, 0};
        int remain = ms_left(deadline);
        if (remain <= 0) return false;
        int pr = poll(&pfd, 1, remain > 50 ? 50 : remain);
        if (pr < 0) { if (errno == EINTR) continue; return false; }
        if (pr == 0) continue;
        if (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) return false;
        if (!(pfd.revents & POLLOUT)) continue;
        size_t chunk = len - off > 4096 ? 4096 : len - off;
        ssize_t n = write(fd, data + off, chunk);
        if (n < 0) { if (errno == EINTR || errno == EAGAIN) continue; return false; }
        if (n == 0) return false;
        off += (size_t)n;
    }
    return true;
}

static void source_send(void *data, struct wl_proxy *proxy, const char *mime, int32_t fd) {
    (void)data;
    if (fd < 0) return;
    if (proxy != source_ || !mime) { close(fd); return; }
    SigilBytes slice;
    memset(&slice, 0, sizeof(slice));
    if (sigil_clip_slice_for_mime(&published_, mime, &slice))
        (void)write_all_bounded(fd, slice.data, slice.len);
    close(fd);
}

static void source_cancelled(void *data, struct wl_proxy *proxy) {
    (void)data;
    if (proxy != source_) return;
    if (pending_src_ && proxy == pending_src_) { pending_cancelled_ = true; return; } // publish executor restores
    struct wl_proxy *old = source_;
    source_ = NULL;
    own_offer_ = NULL;
    destroy_request(old, 1);
    sigil_clip_wipe(&published_);
}

typedef struct {
    void (*send)(void *, struct wl_proxy *, const char *, int32_t);
    void (*cancelled)(void *, struct wl_proxy *);
} WlSourceListener;
static const WlSourceListener source_listener_ = {source_send, source_cancelled};

static void seat_capabilities(void *data, struct wl_seat *seat, uint32_t caps) { (void)data; (void)seat; (void)caps; }
static void seat_name_event(void *data, struct wl_seat *seat, const char *name) { (void)data; (void)seat; (void)name; }
static const struct wl_seat_listener seat_listener_ = {seat_capabilities, seat_name_event};

static bool bind_seat_and_device(uint32_t name, uint32_t version) {
    uint32_t v = version > 5 ? 5 : version;
    if (v == 0 || !manager_ || !registry_) return false;
    struct wl_proxy *seat = (struct wl_proxy *)wl_registry_bind((struct wl_registry *)registry_, name, &wl_seat_interface, v);
    if (!seat) return false;
    wl_proxy_add_listener(seat, (void (**)(void))&seat_listener_, NULL);
    struct wl_proxy *dev = wl_proxy_marshal_constructor_versioned(manager_, 1, iface_device_, wl_proxy_get_version(manager_), NULL, seat);
    if (!dev) { wl_proxy_destroy(seat); return false; }
    wl_proxy_add_listener(dev, (void (**)(void))&device_listener_, NULL);
    seat_ = seat;
    device_ = dev;
    seat_name_ = name;
    return true;
}

static void registry_global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
    (void)data; (void)registry;
    if (!interface) return;
    if (collecting_) {
        if (strcmp(interface, "ext_data_control_manager_v1") == 0 && !cand_ext_name_) { cand_ext_name_ = name; cand_ext_ver_ = version; }
        else if (strcmp(interface, "zwlr_data_control_manager_v1") == 0 && !cand_zwlr_name_) { cand_zwlr_name_ = name; cand_zwlr_ver_ = version; }
        else if (strcmp(interface, "wl_seat") == 0 && !cand_seat_name_) { cand_seat_name_ = name; cand_seat_ver_ = version; }
        return;
    }
    if (connected_ && !seat_ && strcmp(interface, "wl_seat") == 0) (void)bind_seat_and_device(name, version);
}

static void registry_global_remove(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data; (void)registry;
    if (collecting_) {
        if (name == cand_ext_name_) cand_ext_name_ = cand_ext_ver_ = 0;
        if (name == cand_zwlr_name_) cand_zwlr_name_ = cand_zwlr_ver_ = 0;
        if (name == cand_seat_name_) cand_seat_name_ = cand_seat_ver_ = 0;
        return;
    }
    if (name != 0 && name == manager_name_) flag_manager_gone_ = true;
    else if (name != 0 && name == seat_name_) flag_seat_gone_ = true;
}
static const struct wl_registry_listener registry_listener_ = {registry_global, registry_global_remove};

static void sync_done(void *data, struct wl_callback *proxy, uint32_t callback_data) {
    (void)proxy; (void)callback_data;
    if (data) *(bool *)data = true;
}
static const struct wl_callback_listener sync_listener_ = {sync_done};

static bool wait_for_sync(const bool *done) {
    uint64_t deadline = now_ms() + WL_SYNC_MS;
    for (;;) {
        if (*done) return true;
        if (atomic_load_explicit(&stop_, memory_order_relaxed) || now_ms() >= deadline) return false;
        if (wl_display_prepare_read(display_) != 0) {
            if (wl_display_dispatch_pending(display_) < 0) return false;
            continue;
        }
        int fr = wl_display_flush(display_); // >=0: bytes flushed; -1/EAGAIN: partial
        if (fr < 0 && errno != EAGAIN) { wl_display_cancel_read(display_); return false; }
        int remain = ms_left(deadline);
        if (remain <= 0) { wl_display_cancel_read(display_); continue; }
        struct pollfd pfd = {wl_display_get_fd(display_), (short)(POLLIN | (fr < 0 ? POLLOUT : 0)), 0};
        int pr = poll(&pfd, 1, remain > 50 ? 50 : remain);
        if ((pr < 0 && errno != EINTR) || (pr > 0 && (pfd.revents & (POLLERR | POLLNVAL | POLLHUP)))) {
            wl_display_cancel_read(display_);
            return false;
        }
        if (pr > 0 && (pfd.revents & POLLIN)) {
            if (wl_display_read_events(display_) < 0) return false;
        } else {
            wl_display_cancel_read(display_);
        }
        if (wl_display_dispatch_pending(display_) < 0) return false;
    }
}

static bool flush_bounded(int timeout_ms) {
    if (!display_) return false;
    uint64_t deadline = now_ms() + (uint64_t)timeout_ms;
    for (;;) {
        int r = wl_display_flush(display_); // >=0: bytes flushed, success
        if (r >= 0) return true;
        if (errno != EAGAIN) return false;
        if (atomic_load_explicit(&stop_, memory_order_relaxed)) return false;
        int remain = ms_left(deadline);
        if (remain <= 0) return false;
        struct pollfd pfd = {wl_display_get_fd(display_), POLLOUT, 0};
        if (poll(&pfd, 1, remain > 50 ? 50 : remain) < 0 && errno != EINTR) return false;
    }
}

static bool sync_roundtrip(void) {
    bool done = false;
    struct wl_callback *cb = wl_display_sync(display_);
    if (!cb) return false;
    bool ok = wl_proxy_add_listener((struct wl_proxy *)cb, (void (**)(void))&sync_listener_, &done) == 0 &&
              wait_for_sync(&done);
    wl_proxy_destroy((struct wl_proxy *)cb);
    return ok;
}

static bool ensure_connected(void) {
    if (connected_) return true;
    if (display_) cleanup_connection();
    display_ = wl_display_connect(NULL);
    if (!display_) return false;
    registry_ = (struct wl_proxy *)wl_display_get_registry(display_);
    if (!registry_) { cleanup_connection(); return false; }
    wl_proxy_add_listener(registry_, (void (**)(void))&registry_listener_, NULL);
    collecting_ = true;
    if (!sync_roundtrip()) { collecting_ = false; cleanup_connection(); return false; }
    collecting_ = false;
    uint32_t ver = 0;
    if (cand_ext_name_) { proto_ = WL_PROTO_EXT; manager_name_ = cand_ext_name_; ver = 1; iface_manager_ = &ext_manager_iface; iface_device_ = &ext_device_iface; }
    else if (cand_zwlr_name_) {
        proto_ = WL_PROTO_ZWLR; manager_name_ = cand_zwlr_name_;
        ver = cand_zwlr_ver_ > 2 ? 2 : cand_zwlr_ver_;
        iface_manager_ = &zwlr_manager_iface; iface_device_ = &zwlr_device_iface;
    } else { cleanup_connection(); return false; }
    if (ver == 0 || !cand_seat_name_) { cleanup_connection(); return false; }
    manager_ = (struct wl_proxy *)wl_registry_bind((struct wl_registry *)registry_, manager_name_, iface_manager_, ver);
    if (!manager_) { cleanup_connection(); return false; }
    if (!bind_seat_and_device(cand_seat_name_, cand_seat_ver_)) { cleanup_connection(); return false; }
    connected_ = true;
    if (!sync_roundtrip()) { cleanup_connection(); return false; }
    // A confirmed empty selection is a valid capture baseline, unlike
    // the zero returned while unavailable. Synthesize it only when no
    // selection event published a generation this epoch (still zero);
    // the counter keeps it newer than any pre-loss generation.
    if (device_ && published_rev() == 0) publish_generation();
    return true;
}

static void check_flags(void) {
    if (flag_manager_gone_) { cleanup_connection(); return; }
    if (flag_seat_gone_) {
        flag_seat_gone_ = false;
        for (int i = 0; i < WL_MAX_OFFERS; i++) free_offer(i, true);
        current_offer_ = -1;
        if (device_) { destroy_request(device_, 1); device_ = NULL; }
        if (seat_) { wl_proxy_destroy(seat_); seat_ = NULL; }
        seat_name_ = 0;
        invalidate_generation();
    }
}

// --- request execution (pump thread) ---

static uint64_t execute_publish(SigilClip *clip) {
    if (!clip || !ensure_connected() || !device_) return 0;
    const SigilBytes *fields[5] = {&clip->text, &clip->html, &clip->png, &clip->uris, &clip->gif};
    size_t total = 0;
    bool any = false;
    for (int i = 0; i < 5; i++) {
        if (!fields[i]->data) continue;
        any = true;
        total += fields[i]->len;
        if (fields[i]->len > SIGIL_CLIP_TOTAL_MAX || total > SIGIL_CLIP_TOTAL_MAX) return 0;
    }
    if (!any || clip->text.len > SIGIL_CLIP_EXPLICIT_TEXT_MAX || clip->png.len > SIGIL_CLIP_PNG_MAX) return 0;
    const char *names[10];
    size_t n = sigil_clip_offered_mimes(clip, names, 10);
    if (n == 0 || n > 10) return 0;
    const struct wl_interface *src_iface = proto_ == WL_PROTO_EXT ? &ext_source_iface : &zwlr_source_iface;
    struct wl_proxy *src = wl_proxy_marshal_constructor_versioned(manager_, 0, src_iface, wl_proxy_get_version(manager_), NULL);
    if (!src) return 0;
    wl_proxy_add_listener(src, (void (**)(void))&source_listener_, NULL);
    for (size_t i = 0; i < n; i++) wl_proxy_marshal(src, 0, names[i]);
    wl_proxy_marshal(device_, 0, src);
    // Tentatively install so send requests arriving during the ack wait are
    // served the new clip; restored to the caller if the ack never comes.
    if (source_) destroy_request(source_, 1);
    source_ = src;
    sigil_clip_wipe(&published_);
    published_ = *clip;
    memset(clip, 0, sizeof(*clip));
    pending_src_ = src;
    pending_acked_ = pending_cancelled_ = false;
    pending_ack_rev_ = 0;
    pending_n_ = n;
    for (size_t i = 0; i < n; i++) pending_names_[i] = names[i];
    own_offer_ = NULL;
    // Real server ack: the sync callback is queued after set_selection, so
    // our own selection event (matching pending names) is dispatched first.
    bool ack_ok = sync_roundtrip() && pending_acked_ && !pending_cancelled_ && source_ == src &&
                  !flag_manager_gone_ && !flag_seat_gone_ &&
                  own_offer_ != NULL && current_offer_ >= 0 && offers_[current_offer_].used &&
                  offers_[current_offer_].proxy == own_offer_;
    uint64_t result = ack_ok ? pending_ack_rev_ : 0;
    pending_src_ = NULL;
    pending_acked_ = pending_cancelled_ = false;
    pending_n_ = 0;
    if (!ack_ok) {
        source_ = NULL;
        own_offer_ = NULL;
        destroy_request(src, 1);
        *clip = published_;
        memset(&published_, 0, sizeof(published_));
        return 0;
    }
    return result;
}

static bool read_one_mime(struct wl_proxy *offer, const char *mime, size_t cap, SigilBytes *field) {
    int fds[2];
    if (pipe2(fds, O_CLOEXEC) != 0) return false;
    wl_proxy_marshal(offer, 0, mime, fds[1]);
    if (!flush_bounded(WL_IO_MS)) { close(fds[0]); close(fds[1]); return false; }
    close(fds[1]);
    uint8_t *buf = NULL;
    size_t len = 0, bufcap = 0;
    uint64_t deadline = now_ms() + WL_IO_MS;
    bool ok = false;
    uint8_t tmp[8192];
    for (;;) {
        if (atomic_load_explicit(&stop_, memory_order_relaxed) || now_ms() >= deadline) break;
        struct pollfd pfd = {fds[0], POLLIN, 0};
        int remain = ms_left(deadline);
        if (remain <= 0) break;
        int pr = poll(&pfd, 1, remain > 50 ? 50 : remain);
        if (pr < 0) { if (errno == EINTR) continue; break; }
        if (pr == 0) continue;
        if (pfd.revents & POLLIN) {
            ssize_t n = read(fds[0], tmp, sizeof(tmp));
            if (n == 0) { ok = true; break; }
            if (n < 0) { if (errno == EINTR) continue; break; }
            if ((size_t)n > cap || len + (size_t)n > cap) break;
            if (len + (size_t)n > bufcap) {
                size_t need = len + (size_t)n;
                size_t ncap = bufcap ? bufcap : 4096;
                while (ncap < need) ncap *= 2;
                if (ncap > cap) ncap = cap;
                if (ncap < need) break;
                uint8_t *nb = (uint8_t *)malloc(ncap);
                if (!nb) break;
                if (buf) { memcpy(nb, buf, len); secure_wipe(buf, bufcap); free(buf); }
                buf = nb;
                bufcap = ncap;
            }
            memcpy(buf + len, tmp, (size_t)n);
            len += (size_t)n;
        } else if (pfd.revents & (POLLERR | POLLNVAL)) {
            break; // rejected: ok stays false
        } else if (pfd.revents & POLLHUP) {
            ok = true; // peer closed with nothing left to read
            break;
        }
    }
    close(fds[0]);
    secure_wipe(tmp, sizeof(tmp));
    if (ok) {
        if (!buf) return sigil_bytes_set(field, NULL, 0);
        *field = (SigilBytes){buf, len};
        return true;
    }
    if (buf) { secure_wipe(buf, bufcap); free(buf); }
    return false;
}

static bool execute_read(uint64_t expected, bool explicit_text, SigilClip *out) {
    sigil_clip_wipe(out);
    if (expected == 0 || expected != published_rev()) return false;
    if (!ensure_connected()) return false;
    if (!sync_roundtrip()) { sigil_clip_wipe(out); return false; } // barrier: drain all prior events first
    check_flags();
    if (expected != published_rev()) return false;
    int idx = current_offer_;
    if (idx < 0 || idx >= WL_MAX_OFFERS || !offers_[idx].used || offers_[idx].bad) return false;
    struct wl_proxy *offer_proxy = offers_[idx].proxy;
    const char *types[WL_MAX_MIMES];
    size_t ntypes = offers_[idx].count;
    for (size_t i = 0; i < ntypes; i++) types[i] = offers_[idx].mimes[i];
    SigilChoice choice;
    if (!sigil_clip_choose(types, ntypes, explicit_text, &choice)) return false;

    typedef struct { const char *mime; SigilBytes *field; size_t cap; } Job;
    Job jobs[4];
    size_t njobs = 0;
    size_t text_cap = explicit_text ? SIGIL_CLIP_EXPLICIT_TEXT_MAX : SIGIL_CLIP_TEXT_MAX;
    if (choice.text) jobs[njobs++] = (Job){choice.text, &out->text, text_cap};
    if (!explicit_text) {
        if (choice.html) jobs[njobs++] = (Job){choice.html, &out->html, SIGIL_CLIP_HTML_MAX};
        if (choice.png) jobs[njobs++] = (Job){choice.png, &out->png, SIGIL_CLIP_PNG_MAX};
        if (choice.uris) jobs[njobs++] = (Job){choice.uris, &out->uris, SIGIL_CLIP_TOTAL_MAX};
    }
    if (njobs == 0) return false;
    // Own confirmed offer: never receive through our own source pipe on this
    // same pump thread (it would deadlock); serve explicit text locally.
    // Job mime pointers borrow offer strings, stable until the next dispatch.
    if (offer_proxy == own_offer_) {
        return published_rev() == expected && explicit_text && choice.text && source_ &&
               published_.text.data && published_.text.len <= text_cap &&
               sigil_bytes_set(&out->text, published_.text.data, published_.text.len);
    }
    size_t total = 0;
    bool ok = true;
    for (size_t i = 0; i < njobs && ok; i++) {
        if (published_rev() != expected) { ok = false; break; }
        if (current_offer_ != idx || !offers_[idx].used || offers_[idx].proxy != offer_proxy) { ok = false; break; }
        size_t remain = SIGIL_CLIP_TOTAL_MAX - total;
        size_t cap = jobs[i].cap < remain ? jobs[i].cap : remain;
        ok = read_one_mime(offer_proxy, jobs[i].mime, cap, jobs[i].field);
        if (ok) total += jobs[i].field->len;
    }
    if (!ok) { sigil_clip_wipe(out); return false; }
    if (!sync_roundtrip()) { sigil_clip_wipe(out); return false; }
    check_flags();
    if (published_rev() != expected ||
        current_offer_ != idx || !offers_[idx].used || offers_[idx].proxy != offer_proxy) {
        sigil_clip_wipe(out);
        return false;
    }
    return true;
}

static void execute_current_request(void) {
    SigilClip *clip;
    SigilClip *out;
    uint64_t expected, rev = 0, gen;
    bool explicit_text, ok = false;
    int kind;
    pthread_mutex_lock(&lock_);
    if (mailbox_ != MB_BUSY) { pthread_mutex_unlock(&lock_); return; }
    kind = req_kind_;
    clip = req_clip_;
    out = req_out_;
    expected = req_expected_;
    explicit_text = req_explicit_;
    gen = req_gen_;
    pthread_mutex_unlock(&lock_);
    check_flags();
    if (kind == REQ_PUBLISH) {
        rev = execute_publish(clip);
        ok = rev != 0;
    } else if (kind == REQ_READ) {
        ok = execute_read(expected, explicit_text, out);
    }
    pthread_mutex_lock(&lock_);
    if (mailbox_ == MB_BUSY && req_gen_ == gen) {
        req_ok_ = ok;
        req_result_rev_ = rev;
        done_gen_ = gen;
        mailbox_ = MB_DONE; // stays until the owning caller consumes it
    }
    pthread_cond_broadcast(&cond_);
    pthread_mutex_unlock(&lock_);
}

// --- pump thread ---

static void drain_wake(void) {
    char buf[64];
    while (read(wake_r_, buf, sizeof(buf)) > 0) { }
}

static void *pump_main(void *unused) {
    (void)unused;
    sigset_t set; // pump-local SIGPIPE block: writes fail with EPIPE, process disposition untouched
    sigemptyset(&set);
    sigaddset(&set, SIGPIPE);
    (void)pthread_sigmask(SIG_BLOCK, &set, NULL);
    (void)ensure_connected();
    while (!atomic_load_explicit(&stop_, memory_order_relaxed)) {
        pthread_mutex_lock(&lock_);
        bool has_req = mailbox_ == MB_BUSY;
        pthread_mutex_unlock(&lock_);
        if (has_req) { execute_current_request(); continue; }
        if (!display_) {
            struct pollfd pfd = {wake_r_, POLLIN, 0};
            if (poll(&pfd, 1, -1) > 0 && (pfd.revents & POLLIN)) drain_wake();
            continue;
        }
        if (wl_display_prepare_read(display_) != 0) {
            (void)wl_display_dispatch_pending(display_);
            check_flags();
            continue;
        }
        int fr = wl_display_flush(display_);
        if (fr < 0 && errno != EAGAIN) {
            wl_display_cancel_read(display_);
            cleanup_connection();
            continue;
        }
        struct pollfd fds[2] = {
            {wl_display_get_fd(display_), (short)(POLLIN | (fr < 0 ? POLLOUT : 0)), 0},
            {wake_r_, POLLIN, 0},
        };
        int pr = poll(fds, 2, -1);
        if (pr > 0 && (fds[0].revents & (POLLERR | POLLHUP | POLLNVAL)) && !(fds[0].revents & POLLIN)) {
            wl_display_cancel_read(display_);
            cleanup_connection();
            continue;
        }
        if (pr > 0 && (fds[0].revents & POLLIN)) {
            if (wl_display_read_events(display_) < 0) { cleanup_connection(); continue; }
        } else {
            wl_display_cancel_read(display_);
        }
        (void)wl_display_dispatch_pending(display_);
        if (pr > 0 && (fds[1].revents & POLLIN)) drain_wake();
        check_flags();
    }
    cleanup_connection();
    return NULL;
}

static void wake_pump(void) {
    if (wake_w_ < 0) return;
    char c = 1;
    ssize_t ignored = write(wake_w_, &c, 1);
    (void)ignored;
}

static bool ensure_started(void) {
    pthread_mutex_lock(&lock_);
    if (pump_started_) { pthread_mutex_unlock(&lock_); return true; }
    if (shutting_) { pthread_mutex_unlock(&lock_); return false; }
    if (wake_r_ < 0) {
        int fds[2];
        if (pipe2(fds, O_CLOEXEC | O_NONBLOCK) != 0) { pthread_mutex_unlock(&lock_); return false; }
        wake_r_ = fds[0];
        wake_w_ = fds[1];
    }
    atomic_store_explicit(&stop_, false, memory_order_relaxed);
    if (pthread_create(&pump_thread_, NULL, pump_main, NULL) != 0) {
        close(wake_r_); close(wake_w_);
        wake_r_ = wake_w_ = -1;
        pthread_mutex_unlock(&lock_);
        return false;
    }
    pump_started_ = true;
    pthread_mutex_unlock(&lock_);
    return true;
}

static bool submit_request(int kind, SigilClip *clip, uint64_t expected, bool explicit_text, SigilClip *out, uint64_t *rev_out) {
    if (!ensure_started()) return false;
    pthread_mutex_lock(&lock_);
    // Fail fast on an occupied mailbox: the UI publish path must never queue
    // behind an unrelated worker receive, and no second caller may overwrite
    // a request/result the first caller has not consumed yet.
    if (shutting_ || !pump_started_ || mailbox_ != MB_EMPTY) { pthread_mutex_unlock(&lock_); return false; }
    uint64_t gen = ++req_gen_;
    req_kind_ = kind;
    req_clip_ = clip;
    req_out_ = out;
    req_expected_ = expected;
    req_explicit_ = explicit_text;
    req_ok_ = false;
    req_result_rev_ = 0;
    mailbox_ = MB_BUSY;
    pthread_mutex_unlock(&lock_);
    wake_pump();
    pthread_mutex_lock(&lock_);
    while (!(mailbox_ == MB_DONE && done_gen_ == gen) && !shutting_) pthread_cond_wait(&cond_, &lock_);
    if (!(mailbox_ == MB_DONE && done_gen_ == gen)) { pthread_mutex_unlock(&lock_); return false; } // shutting down
    bool ok = req_ok_;
    uint64_t rev = req_result_rev_;
    mailbox_ = MB_EMPTY; // consumed: only the owning generation clears it
    pthread_cond_broadcast(&cond_);
    pthread_mutex_unlock(&lock_);
    if (rev_out) *rev_out = rev;
    return ok;
}

// --- public interface (outer platform selection calls these) ---

uint64_t sigil_wl_publish(SigilClip *clip) {
    uint64_t rev = 0;
    if (!clip) return 0;
    (void)submit_request(REQ_PUBLISH, clip, 0, false, NULL, &rev);
    return rev;
}

uint64_t sigil_wl_revision(void) {
    (void)ensure_started();
    return published_rev(); // 0 while unavailable; callers re-prime on 0
}

bool sigil_wl_read(uint64_t expected, bool explicit_text, SigilClip *out) {
    if (!out) return false;
    return submit_request(REQ_READ, NULL, expected, explicit_text, out, NULL);
}

void sigil_wl_shutdown(void) {
    pthread_t thread;
    pthread_mutex_lock(&lock_);
    if (!pump_started_) { pthread_mutex_unlock(&lock_); return; }
    shutting_ = true;
    atomic_store_explicit(&stop_, true, memory_order_relaxed);
    thread = pump_thread_;
    pthread_cond_broadcast(&cond_);
    pthread_mutex_unlock(&lock_);
    wake_pump();
    pthread_join(thread, NULL);
    pthread_mutex_lock(&lock_);
    pump_started_ = false;
    shutting_ = false;
    mailbox_ = MB_EMPTY;
    req_kind_ = REQ_NONE;
    pthread_cond_broadcast(&cond_);
    pthread_mutex_unlock(&lock_);
    if (wake_r_ >= 0) { close(wake_r_); wake_r_ = -1; }
    if (wake_w_ >= 0) { close(wake_w_); wake_w_ = -1; }
    atomic_store_explicit(&stop_, false, memory_order_relaxed);
}
