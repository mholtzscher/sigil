// Sigil global hotkeys: exclusive Carbon registrations forwarding presses
// to the Blood UI host inbox. Stock options=0 registration is
// non-exclusive and may silently never deliver; exclusive registration
// fails closed. Main thread only, one process-wide handler installed
// lazily and removed after the last release, no event tap. The registry
// grows dynamically (no fixed cap); ids are distinct and nonzero, and a
// press posts as (event_kind, mods 0, a = id, b 0) to the host bound to
// that id. Callers replacing a shortcut bind the fresh id first and only
// then unbind the old one, so a failed bind never loses the old shortcut.
#include <Carbon/Carbon.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

// Blood UI 0.0.26 macOS host inbox, matching ui.WindowHost.post_event.
extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);

#define SIGIL_HOTKEY_SIGNATURE 'SGHK'
// Legacy D1 shortcut: id 1, Ctrl+Option+Shift+Space (kVK_Space = 49).
#define SIGIL_HOTKEY_LEGACY_ID 1u
#define SIGIL_HOTKEY_LEGACY_KEY_CODE 49u

typedef struct SigilHotkeyEntry {
    uint32_t id;
    uint32_t key_code;
    uint32_t modifiers;
    uint64_t host;
    uint32_t event_kind;
    EventHotKeyRef hotkey;
} SigilHotkeyEntry;

static SigilHotkeyEntry *sigil_hotkey_entries;
static size_t sigil_hotkey_count;
static size_t sigil_hotkey_capacity;
static EventHandlerRef sigil_hotkey_handler;

static bool sigil_hotkey_find(uint32_t id, size_t *index_out) {
    for (size_t i = 0; i < sigil_hotkey_count; i++) {
        if (sigil_hotkey_entries[i].id == id) {
            *index_out = i;
            return true;
        }
    }
    return false;
}

static OSStatus sigil_hotkey_on_press(EventHandlerCallRef next, EventRef event, void *user_data) {
    (void)next;
    (void)user_data;
    EventHotKeyID pressed;
    if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL,
                          sizeof(pressed), NULL, &pressed) != noErr) {
        return eventNotHandledErr;
    }
    if (pressed.signature != SIGIL_HOTKEY_SIGNATURE) return eventNotHandledErr;
    size_t index;
    if (!sigil_hotkey_find(pressed.id, &index)) return eventNotHandledErr;
    SigilHotkeyEntry *entry = &sigil_hotkey_entries[index];
    // Consumed even when the queue refuses: this entry owns the press.
    (void)blood_ui_post_event(entry->host, entry->event_kind, 0u, (int64_t)entry->id, 0);
    return noErr;
}

// Grow the registry for one more entry. On allocation failure the old
// array is untouched and nothing else has been touched yet.
static bool sigil_hotkey_ensure_capacity(void) {
    if (sigil_hotkey_count < sigil_hotkey_capacity) return true;
    size_t next_capacity = sigil_hotkey_capacity ? sigil_hotkey_capacity * 2u : 8u;
    SigilHotkeyEntry *grown = realloc(sigil_hotkey_entries, next_capacity * sizeof(*grown));
    if (!grown) return false;
    sigil_hotkey_entries = grown;
    sigil_hotkey_capacity = next_capacity;
    return true;
}

// Install the single handler if absent. *installed_now records a handler
// installed by this call so a failed bind can drop exactly that handler.
static bool sigil_hotkey_ensure_handler(bool *installed_now) {
    *installed_now = false;
    if (sigil_hotkey_handler) return true;
    EventTypeSpec spec = { .eventClass = kEventClassKeyboard, .eventKind = kEventHotKeyPressed };
    EventHandlerRef handler = NULL;
    if (InstallApplicationEventHandler(sigil_hotkey_on_press, 1, &spec, NULL, &handler) != noErr || !handler) {
        return false;
    }
    sigil_hotkey_handler = handler;
    *installed_now = true;
    return true;
}

static void sigil_hotkey_drop_handler_if_unused(bool installed_now) {
    if (!installed_now || sigil_hotkey_count != 0 || !sigil_hotkey_handler) return;
    if (RemoveEventHandler(sigil_hotkey_handler) == noErr) sigil_hotkey_handler = NULL;
}

bool sigil_hotkey_bind(uint64_t host, uint32_t event_kind, uint32_t id, uint32_t key_code,
                       bool cmd, bool ctrl, bool alt, bool shift) {
    if (!pthread_main_np() || host == 0u || id == 0u) return false;
    const uint32_t modifiers = (cmd ? (uint32_t)cmdKey : 0u) | (ctrl ? (uint32_t)controlKey : 0u) |
                               (alt ? (uint32_t)optionKey : 0u) | (shift ? (uint32_t)shiftKey : 0u);
    // No silent conflicts or overwrites: a live id, or a live
    // key-code+modifiers combination, refuses the new bind outright.
    for (size_t i = 0; i < sigil_hotkey_count; i++) {
        SigilHotkeyEntry *entry = &sigil_hotkey_entries[i];
        if (entry->id == id) return false;
        if (entry->key_code == key_code && entry->modifiers == modifiers) return false;
    }
    if (!sigil_hotkey_ensure_capacity()) return false;

    bool installed_now = false;
    if (!sigil_hotkey_ensure_handler(&installed_now)) return false;

    const EventHotKeyID hotkey_id = { .signature = SIGIL_HOTKEY_SIGNATURE, .id = id };
    EventHotKeyRef hotkey = NULL;
    OSStatus status = RegisterEventHotKey(key_code, modifiers, hotkey_id,
                                          GetApplicationEventTarget(), kEventHotKeyExclusive, &hotkey);
    if (status != noErr || !hotkey) {
        // Existing registrations keep their handler and shortcuts.
        sigil_hotkey_drop_handler_if_unused(installed_now);
        return false;
    }

    SigilHotkeyEntry *entry = &sigil_hotkey_entries[sigil_hotkey_count];
    entry->id = id;
    entry->key_code = key_code;
    entry->modifiers = modifiers;
    entry->host = host;
    entry->event_kind = event_kind;
    entry->hotkey = hotkey;
    sigil_hotkey_count++;
    return true;
}

bool sigil_hotkey_unbind(uint32_t id) {
    if (!pthread_main_np() || id == 0u) return false;
    size_t index;
    if (!sigil_hotkey_find(id, &index)) return false;
    // A failed release keeps the registration (and handler) fully live.
    if (UnregisterEventHotKey(sigil_hotkey_entries[index].hotkey) != noErr) return false;
    sigil_hotkey_count--;
    if (index != sigil_hotkey_count) sigil_hotkey_entries[index] = sigil_hotkey_entries[sigil_hotkey_count];
    if (sigil_hotkey_count == 0 && sigil_hotkey_handler) {
        if (RemoveEventHandler(sigil_hotkey_handler) == noErr) {
            sigil_hotkey_handler = NULL;
        }
        // Removal failed: keep the reference. The handler still resolves
        // no ids, and the next bind reuses it instead of stacking another.
    }
    return true;
}

bool sigil_hotkey_register(uint64_t host, uint32_t event_kind) {
    return sigil_hotkey_bind(host, event_kind, SIGIL_HOTKEY_LEGACY_ID, SIGIL_HOTKEY_LEGACY_KEY_CODE,
                             false, true, true, true);
}

bool sigil_hotkey_unregister(void) {
    return sigil_hotkey_unbind(SIGIL_HOTKEY_LEGACY_ID);
}