#ifndef SIGIL_LINUX_CLIPBOARD_H
#define SIGIL_LINUX_CLIPBOARD_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

// Portable Linux clipboard common codec: staging, packing, offered-type
// choice and MIME mapping shared by the XCB/Wayland transports (later).
// No system access or threads; staging is main-thread only. URI encoding
// and decoding live in Blood: stage_file_url takes an already-encoded
// file:///... URI, stage_url an already-validated URL, and capture
// packs the raw text/uri-list bytes in the URL slot (file count 0).

typedef struct { uint8_t *data; size_t len; } SigilBytes; // NULL = absent, non-NULL len 0 = allocated empty
typedef struct { SigilBytes text, html, png, uris, gif; } SigilClip;

#define SIGIL_CLIP_TEXT_MAX (1u << 20)
#define SIGIL_CLIP_EXPLICIT_TEXT_MAX (4u << 20)
#define SIGIL_CLIP_HTML_MAX (1u << 20)
#define SIGIL_CLIP_PNG_MAX (25u << 20)
#define SIGIL_CLIP_TOTAL_MAX (32u << 20)

// Borrowed chosen offered-type names (point into the caller's list).
typedef struct { const char *text, *html, *png, *uris; } SigilChoice;

// Chooses offered types by exact case-insensitive name. Fails on a
// malformed list (NULL/empty entry), any of the four named sensitive
// types, or (unless explicit_text) either own-write marker. May
// return true with all fields NULL for harmless types. Text priority:
// UTF8_STRING, then text/plain;charset=utf-8, then text/plain.
// explicit_text selects text only.
bool sigil_clip_choose(const char *const *types, size_t count, bool explicit_text, SigilChoice *out);

bool sigil_bytes_set(SigilBytes *out, const void *data, size_t len); // bounded alloc+copy, wipes previous
void sigil_bytes_wipe(SigilBytes *b);
void sigil_clip_wipe(SigilClip *c);
bool sigil_clip_slice_for_mime(const SigilClip *c, const char *mime, SigilBytes *out); // borrowed slice
size_t sigil_clip_offered_mimes(const SigilClip *c, const char **out, size_t cap); // total count

// Transport (one owner later): publish takes ownership on success
// only; read fills owned bytes after preflight + exact revision.
// The generic selection entry points are routed by desktop.c to
// exactly one of these per platform (never both, no fallback).
uint64_t sigil_selection_publish(SigilClip *clip);
uint64_t sigil_selection_revision(void);
bool sigil_selection_read(uint64_t expected, bool explicit_text, SigilClip *out);
uint64_t sigil_x11_publish(SigilClip *clip);
uint64_t sigil_x11_revision(void);
bool sigil_x11_read(uint64_t expected, bool explicit_text, SigilClip *out);
void sigil_x11_shutdown(void);
uint64_t sigil_wl_publish(SigilClip *clip);
uint64_t sigil_wl_revision(void);
bool sigil_wl_read(uint64_t expected, bool explicit_text, SigilClip *out);
void sigil_wl_shutdown(void);

// Blood ABI (macOS parity): staging, then packed capture
// (u32le(text,html,png,url,file_count=0), text, html, png, raw
// uri-list in the URL slot). Oversize-buffer calls return the
// exact required length copying nothing; aborts return 0.
bool sigil_clipboard_begin(void);
bool sigil_clipboard_stage_text(const uint8_t *bytes, uint64_t len);
bool sigil_clipboard_stage_html(const uint8_t *bytes, uint64_t len);
bool sigil_clipboard_stage_png(const uint8_t *bytes, uint64_t len);
bool sigil_clipboard_stage_file_url(const uint8_t *bytes, uint64_t len);
bool sigil_clipboard_stage_url(const uint8_t *bytes, uint64_t len);
bool sigil_clipboard_stage_custom(const uint8_t *kind, uint64_t kind_len, const uint8_t *bytes, uint64_t len);
uint64_t sigil_clipboard_commit(bool mark_own);
bool sigil_clipboard_abort(void);
uint64_t sigil_clipboard_change_count(void);
uint64_t sigil_capture_read(uint64_t expected, uint8_t *buf, uint64_t cap);
uint64_t sigil_capture_text(uint64_t expected, uint8_t *buf, uint64_t cap);

#ifdef __cplusplus
}
#endif
#endif
