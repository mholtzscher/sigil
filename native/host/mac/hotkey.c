// Sigil D1 global hotkey: one exclusive Carbon registration
// (Ctrl+Option+Shift+Space, key code 49) forwarding presses to the
// Blood UI host inbox. Stock options=0 registration is non-exclusive
// and may silently never deliver; exclusive registration fails closed.
// Main thread only, one process-wide slot, no event tap.
#include <Carbon/Carbon.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

// Blood UI 0.0.26 macOS host inbox, matching ui.WindowHost.post_event.
extern uint64_t blood_ui_post_event(uint64_t host, uint64_t kind, uint64_t mods, int64_t a, int64_t b);

#define SIGIL_HOTKEY_ID 1u
#define SIGIL_HOTKEY_KEY_CODE 49u // kVK_Space
#define SIGIL_HOTKEY_SIGNATURE 'SGHK'

typedef struct SigilHotkeyState {
    uint64_t host;
    uint32_t event_kind;
    EventHotKeyRef hotkey;
    EventHandlerRef handler;
    bool active;
} SigilHotkeyState;

static SigilHotkeyState sigil_hotkey_state;

static OSStatus sigil_hotkey_on_press(EventHandlerCallRef next, EventRef event, void *user_data) {
    (void)next;
    (void)user_data;
    SigilHotkeyState *state = &sigil_hotkey_state;
    if (!state->active) return eventNotHandledErr;
    EventHotKeyID pressed;
    if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL,
                          sizeof(pressed), NULL, &pressed) != noErr) {
        return eventNotHandledErr;
    }
    if (pressed.signature != SIGIL_HOTKEY_SIGNATURE || pressed.id != SIGIL_HOTKEY_ID) {
        return eventNotHandledErr;
    }
    // Consumed even when the queue refuses: this slot is the only
    // registration, so no other handler can take the press.
    (void)blood_ui_post_event(state->host, state->event_kind, 0u, 1, 0);
    return noErr;
}

bool sigil_hotkey_register(uint64_t host, uint32_t event_kind) {
    SigilHotkeyState *state = &sigil_hotkey_state;
    if (!pthread_main_np() || host == 0u || state->active) return false;

    EventTypeSpec spec = { .eventClass = kEventClassKeyboard, .eventKind = kEventHotKeyPressed };
    EventHandlerRef handler = NULL;
    if (InstallApplicationEventHandler(sigil_hotkey_on_press, 1, &spec, NULL, &handler) != noErr || !handler) {
        return false;
    }

    const UInt32 modifiers = controlKey | optionKey | shiftKey;
    const EventHotKeyID hotkey_id = { .signature = SIGIL_HOTKEY_SIGNATURE, .id = SIGIL_HOTKEY_ID };
    EventHotKeyRef hotkey = NULL;
    OSStatus status = RegisterEventHotKey(SIGIL_HOTKEY_KEY_CODE, modifiers, hotkey_id,
                                          GetApplicationEventTarget(), kEventHotKeyExclusive, &hotkey);
    if (status != noErr || !hotkey) {
        RemoveEventHandler(handler);
        return false;
    }

    state->host = host;
    state->event_kind = event_kind;
    state->hotkey = hotkey;
    state->handler = handler;
    state->active = true;
    return true;
}

bool sigil_hotkey_unregister(void) {
    SigilHotkeyState *state = &sigil_hotkey_state;
    if (!pthread_main_np()) return false;
    bool was_active = state->active;
    if (state->hotkey) {
        UnregisterEventHotKey(state->hotkey);
        state->hotkey = NULL;
    }
    if (state->handler) {
        RemoveEventHandler(state->handler);
        state->handler = NULL;
    }
    memset(state, 0, sizeof(*state));
    return was_active;
}
