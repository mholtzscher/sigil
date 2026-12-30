#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif

// X11 borrowed-screen HUD presentation behind native/host/x11_hud.blood:
// one dedicated XCB connection and one override-redirect ARGB window
// per handle, never any other window. The window is unkeyed (no event
// mask at all) and carries an empty checked XFixes Input shape set
// before it is mapped, so pointer input falls through while a
// compositor blends its premultiplied frames. Main thread only (the
// Blood service contract); the single static slot is unsynchronized.
// One active HUD ever: a second create while one is live refuses.
// Refusal is fail-closed everywhere: no display, no standard-mask
// ARGB visual, no XFixes, or no _NET_WM_CM_S<screen> compositor
// selection owner (checked before map and at every present) -> 0/false.

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <xcb/xcb.h>
#include <xcb/xfixes.h>

enum {
    HUD_DISPLAY_DIM_MAX = 8192,
    HUD_DISPLAY_PIXELS_MAX = 16777216, /* 4096 * 4096 display pixels */
    HUD_INPUT_DIM_MAX = 4096,
    HUD_INPUT_PIXELS_MAX = 2073600, /* input frame cap, as sigil_fx */
    HUD_STRIP_BYTES_TARGET = 65536, /* per PutImage strip, under XCB request limits */
};

typedef struct {
    bool live;
    uint64_t gen; /* handle generation for this HUD; 0 is never a handle */
    xcb_connection_t *conn;
    xcb_window_t window;
    xcb_gcontext_t gc;
    xcb_colormap_t colormap;
    xcb_atom_t cm_selection; /* _NET_WM_CM_S<screen> */
    uint32_t w; /* display pixels */
    uint32_t h;
    xcb_pixmap_t pixmap; /* depth-32 staging pixmap, copied to the window */
    uint32_t strip_rows;
    uint8_t *scratch; /* premultiplied BGRA strip */
} Hud;

static Hud hud_one;
static uint64_t hud_next_gen = 1u; /* nonzero, strictly monotonic per create */

static bool hud_checked(xcb_connection_t *conn, xcb_void_cookie_t cookie) {
    xcb_generic_error_t *error = xcb_request_check(conn, cookie);
    bool ok = error == NULL;
    free(error);
    return ok && !xcb_connection_has_error(conn);
}

static bool hud_has_compositor(xcb_connection_t *conn, xcb_atom_t cm_selection) {
    xcb_get_selection_owner_reply_t *reply =
        xcb_get_selection_owner_reply(conn, xcb_get_selection_owner(conn, cm_selection), NULL);
    if (!reply) return false;
    xcb_window_t owner = reply->owner;
    free(reply);
    return owner != XCB_WINDOW_NONE && !xcb_connection_has_error(conn);
}

static void hud_teardown(Hud *hud) {
    if (hud->conn) {
        if (hud->gc != XCB_NONE) xcb_free_gc(hud->conn, hud->gc);
        if (hud->pixmap != XCB_NONE) xcb_free_pixmap(hud->conn, hud->pixmap);
        if (hud->window != XCB_WINDOW_NONE) xcb_destroy_window(hud->conn, hud->window);
        if (hud->colormap != XCB_NONE) xcb_free_colormap(hud->conn, hud->colormap);
        xcb_disconnect(hud->conn);
    }
    free(hud->scratch);
    uint64_t gen = hud->gen;
    memset(hud, 0, sizeof(*hud));
    hud->gen = gen; /* stale handles keep mismatching the live flag/gen */
}

static Hud *hud_from_handle(uint64_t handle) {
    if (handle == 0u || !hud_one.live || handle != hud_one.gen) return NULL;
    return &hud_one;
}

static xcb_visualid_t hud_argb_visual(xcb_screen_t *screen) {
    /* Standard 0xAARRGGBB masks only; anything else is refused. */
    for (xcb_depth_iterator_t d = xcb_screen_allowed_depths_iterator(screen); d.rem; xcb_depth_next(&d)) {
        if (d.data->depth != 32) continue;
        for (xcb_visualtype_iterator_t v = xcb_depth_visuals_iterator(d.data); v.rem; xcb_visualtype_next(&v)) {
            if (v.data->_class == XCB_VISUAL_CLASS_TRUE_COLOR && v.data->red_mask == 0xff0000u &&
                v.data->green_mask == 0xff00u && v.data->blue_mask == 0xffu) return v.data->visual_id;
        }
    }
    return XCB_NONE;
}

uint64_t sigil_x11_hud_create(int32_t x, int32_t y, uint64_t w, uint64_t h) {
    if (w < 1u || w > HUD_DISPLAY_DIM_MAX || h < 1u || h > HUD_DISPLAY_DIM_MAX) return 0u;
    if (w * h > HUD_DISPLAY_PIXELS_MAX) return 0u;
    if (x < -32768 || x > 32767 || y < -32768 || y > 32767) return 0u; /* X window coords are int16 */

    if (hud_one.live) return 0u; /* one active HUD ever */
    Hud *hud = &hud_one;
    if (hud_next_gen == 0u) hud_next_gen = 1u; /* wrap: 0 is never a handle */
    uint64_t gen = hud_next_gen++;
    memset(hud, 0, sizeof(*hud));
    hud->gen = gen;

    int screen_num = 0;
    hud->conn = xcb_connect(NULL, &screen_num);
    if (!hud->conn || xcb_connection_has_error(hud->conn)) goto fail;
    const xcb_setup_t *setup = xcb_get_setup(hud->conn);
    if (!setup || setup->image_byte_order != XCB_IMAGE_ORDER_LSB_FIRST) goto fail;
    xcb_screen_iterator_t screens = xcb_setup_roots_iterator(setup);
    for (int i = 0; i < screen_num && screens.rem > 0; i++) xcb_screen_next(&screens);
    if (screens.rem <= 0 || !screens.data) goto fail;
    xcb_screen_t *screen = screens.data;

    xcb_visualid_t visual = hud_argb_visual(screen);
    if (visual == XCB_NONE) goto fail;

    /* _NET_WM_CM_S<screen> is the compositor selection (the WM_S<screen>
       selection belongs to the window manager, not a compositor). */
    char cm_name[32];
    int cm_len = snprintf(cm_name, sizeof(cm_name), "_NET_WM_CM_S%d", screen_num);
    if (cm_len < 1 || (size_t)cm_len >= sizeof(cm_name)) goto fail;
    xcb_intern_atom_reply_t *atom_reply = xcb_intern_atom_reply(hud->conn,
        xcb_intern_atom_unchecked(hud->conn, 0, (uint16_t)cm_len, cm_name), NULL);
    if (!atom_reply) goto fail;
    hud->cm_selection = atom_reply->atom;
    free(atom_reply);
    if (hud->cm_selection == XCB_ATOM_NONE) goto fail;
    if (!hud_has_compositor(hud->conn, hud->cm_selection)) goto fail;

    const xcb_query_extension_reply_t *ext = xcb_get_extension_data(hud->conn, &xcb_xfixes_id);
    if (!ext || !ext->present) goto fail;
    xcb_xfixes_query_version_reply_t *version = xcb_xfixes_query_version_reply(hud->conn,
        xcb_xfixes_query_version(hud->conn, 5, 0), NULL);
    bool version_ok = version && version->major_version >= 2;
    free(version);
    if (!version_ok || xcb_connection_has_error(hud->conn)) goto fail;

    hud->colormap = xcb_generate_id(hud->conn);
    if (!hud_checked(hud->conn, xcb_create_colormap_checked(hud->conn, XCB_COLORMAP_ALLOC_NONE,
                     hud->colormap, screen->root, visual))) goto fail;

    hud->window = xcb_generate_id(hud->conn);
    xcb_create_window_value_list_t attrs = {
        .background_pixel = 0,
        .border_pixel = 0,
        .override_redirect = 1,
        .colormap = hud->colormap,
        .event_mask = 0, /* unkeyed and pointer-transparent at the source */
        .backing_store = XCB_BACKING_STORE_ALWAYS,
    };
    uint32_t mask = XCB_CW_BACK_PIXEL | XCB_CW_BORDER_PIXEL | XCB_CW_OVERRIDE_REDIRECT |
                    XCB_CW_COLORMAP | XCB_CW_EVENT_MASK | XCB_CW_BACKING_STORE;
    if (!hud_checked(hud->conn, xcb_create_window_aux_checked(hud->conn, 32, hud->window, screen->root,
                     x, y, (uint16_t)w, (uint16_t)h, 0, XCB_WINDOW_CLASS_INPUT_OUTPUT, visual, mask, &attrs))) goto fail;

    uint32_t exposures = 0;
    hud->gc = xcb_generate_id(hud->conn);
    if (!hud_checked(hud->conn, xcb_create_gc_checked(hud->conn, hud->gc, hud->window, XCB_GC_GRAPHICS_EXPOSURES, &exposures))) goto fail;

    hud->pixmap = xcb_generate_id(hud->conn);
    if (!hud_checked(hud->conn, xcb_create_pixmap_checked(hud->conn, 32, hud->pixmap, hud->window,
                                                         (uint16_t)w, (uint16_t)h))) goto fail;

    /* Empty Input shape, checked, before the window is ever mapped:
       clicks fall through to whatever is below this window. */
    xcb_xfixes_region_t region = xcb_generate_id(hud->conn);
    if (!hud_checked(hud->conn, xcb_xfixes_create_region_checked(hud->conn, region, 0, NULL))) goto fail;
    bool shaped = hud_checked(hud->conn, xcb_xfixes_set_window_shape_region_checked(hud->conn, hud->window,
                              XCB_SHAPE_SK_INPUT, 0, 0, region));
    xcb_xfixes_destroy_region(hud->conn, region);
    if (!shaped) goto fail;

    hud->w = (uint32_t)w;
    hud->h = (uint32_t)h;
    /* ZPixmap rows are 32-bit BGRA pixels, with no left padding. */
    hud->strip_rows = HUD_STRIP_BYTES_TARGET / (4u * hud->w);
    if (hud->strip_rows > hud->h) hud->strip_rows = hud->h;
    hud->scratch = malloc((size_t)hud->w * hud->strip_rows * 4u);
    if (!hud->scratch) goto fail;

    if (!hud_checked(hud->conn, xcb_map_window_checked(hud->conn, hud->window))) goto fail;
    if (xcb_flush(hud->conn) < 0 || xcb_connection_has_error(hud->conn)) goto fail;

    hud->live = true;
    return gen;

fail:
    hud_teardown(hud);
    return 0u;
}

bool sigil_x11_hud_present(uint64_t handle, const uint8_t *rgba, uint64_t len, uint64_t w, uint64_t h) {
    Hud *hud = hud_from_handle(handle);
    if (!hud || !hud->conn || !rgba) return false;
    if (w < 1u || w > HUD_INPUT_DIM_MAX || h < 1u || h > HUD_INPUT_DIM_MAX) return false;
    if (w * h > HUD_INPUT_PIXELS_MAX) return false;
    if (len != w * h * 4u) return false;
    if (xcb_connection_has_error(hud->conn)) return false;
    if (!hud_has_compositor(hud->conn, hud->cm_selection)) return false;

    uint32_t iw = (uint32_t)w;
    uint32_t ih = (uint32_t)h;
    for (uint32_t dy0 = 0; dy0 < hud->h; dy0 += hud->strip_rows) {
        uint32_t rows = hud->h - dy0;
        if (rows > hud->strip_rows) rows = hud->strip_rows;
        for (uint32_t r = 0; r < rows; r++) {
            uint32_t sy = (uint32_t)(((uint64_t)(dy0 + r) * ih) / hud->h);
            const uint8_t *src_row = rgba + (size_t)sy * iw * 4u;
            uint8_t *dst_row = hud->scratch + (size_t)r * hud->w * 4u;
            for (uint32_t dx = 0; dx < hud->w; dx++) {
                uint32_t sx = (uint32_t)(((uint64_t)dx * iw) / hud->w);
                const uint8_t *s = src_row + (size_t)sx * 4u;
                uint8_t *d = dst_row + (size_t)dx * 4u;
                uint32_t a = s[3];
                d[0] = (uint8_t)(((uint32_t)s[2] * a + 127u) / 255u); /* B, premultiplied */
                d[1] = (uint8_t)(((uint32_t)s[1] * a + 127u) / 255u); /* G */
                d[2] = (uint8_t)(((uint32_t)s[0] * a + 127u) / 255u); /* R */
                d[3] = s[3];
            }
        }
        xcb_put_image(hud->conn, XCB_IMAGE_FORMAT_Z_PIXMAP, hud->pixmap, hud->gc,
                      (uint16_t)hud->w, (uint16_t)rows, 0, (int16_t)dy0, 0, 32,
                      hud->w * rows * 4u, hud->scratch);
    }
    /* This round trip also drains the strip requests. Any error on this
       private connection invalidates the frame before it reaches the window. */
    if (!hud_has_compositor(hud->conn, hud->cm_selection)) return false;
    xcb_generic_event_t *event;
    while ((event = xcb_poll_for_queued_event(hud->conn)) != NULL) {
        bool error = event->response_type == 0;
        free(event);
        if (error) return false;
    }
    return hud_checked(hud->conn, xcb_copy_area_checked(hud->conn, hud->pixmap, hud->window, hud->gc,
                       0, 0, 0, 0, (uint16_t)hud->w, (uint16_t)hud->h));
}

void sigil_x11_hud_close(uint64_t handle) {
    Hud *hud = hud_from_handle(handle);
    if (!hud) return;
    hud_teardown(hud); /* live cleared by the memset; gen preserved */
}
