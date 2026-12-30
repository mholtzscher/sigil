#![cfg(target_os = "macos")]

//! A fresh Option hold must survive device-specific low modifier bits
//! differing between the press event and the finish sample; release,
//! prior-held, extra modifiers, a changed independent bit, key input
//! and window loss must still cancel. Drives the real pure functions
//! in native/host/mac/preview.m through a tiny compiled C main.

use std::{fs, path::PathBuf, process::Command};
use tear_pbt::prelude::*;

const CAPS_LOCK: u32 = 0x1_0000;
const FUNCTION_KEY: u32 = 0x80_0000;

const SRC: &str = r#"
#include <stdio.h>
#include <stdlib.h>

#include "preview.m"

static int failures;

static SigilPreviewState pressed(unsigned begin_flags, unsigned press_flags, unsigned key_code) {
    SigilPreviewState state;
    sigil_preview_begin_state(&state, true, 0, 0, 100, 100, 100, 7, begin_flags);

    SigilPreviewInput press = {
        .kind = 0,
        .flags = press_flags,
        .key_code = (uint16_t)key_code,
        .window = 7,
    };
    sigil_preview_observe(&state, press);
    return state;
}

static unsigned finish(SigilPreviewState state, unsigned finish_flags, long long finish_window) {
    return sigil_preview_finish(&state, finish_flags, finish_window, true);
}

static unsigned after(SigilPreviewState state, SigilPreviewInput event, unsigned flags) {
    sigil_preview_observe(&state, event);
    return finish(state, flags, 7);
}

static void expect(unsigned received, unsigned wanted, const char *name) {
    if (received != wanted) {
        printf("FAIL %s got=%u want=%u\n", name, received, wanted);
        failures = 1;
    }
}

int main(int argc, char **argv) {
    if (argc != 5) return 2;

    unsigned key_code = (unsigned)atoi(argv[1]);
    unsigned press_low = (unsigned)atoi(argv[2]);
    unsigned finish_sample_low = (unsigned)atoi(argv[3]);
    unsigned changed_flag = (unsigned)atoi(argv[4]);

    unsigned option = (unsigned)NSEventModifierFlagOption;
    unsigned press_flags = option | press_low;
    unsigned held_flags = option | finish_sample_low;

    SigilPreviewState fresh = pressed(0, press_flags, key_code);

    expect(finish(fresh, held_flags, 7), 1, "fresh-held");
    expect(finish(fresh, held_flags | changed_flag, 7), 2, "changed-independent");
    expect(finish(fresh, finish_sample_low, 7), 2, "release");
    expect(finish(pressed(press_flags, held_flags, key_code), held_flags, 7), 2, "prior-held");
    expect(finish(fresh, held_flags | (unsigned)NSEventModifierFlagCommand, 7), 2, "extra-cmd");
    expect(finish(fresh, held_flags, 8), 2, "window-loss");

    // A FlagsChanged for a non-Option key (56 = left Shift) never starts a hold,
    // even though its flags look like a fresh Option press.
    expect(finish(pressed(0, press_flags, 56), held_flags, 7), 2, "non-option-key");

    SigilPreviewInput second_flags = {
        .kind = 0, .flags = held_flags | changed_flag, .key_code = (uint16_t)key_code, .window = 7,
    };
    expect(after(fresh, second_flags, second_flags.flags), 2, "second-flags");
    expect(after(fresh, (SigilPreviewInput){.kind = 1, .window = 7}, held_flags), 2, "keydown");
    expect(after(fresh, (SigilPreviewInput){.kind = 2, .window = 7}, held_flags), 2, "pointerdown");

    SigilPreviewInput wheel = {.kind = 3, .x = 50, .y = 50, .window = 7};
    expect(after(fresh, wheel, held_flags), 1, "wheel-inside");
    wheel.window = 8;
    expect(after(fresh, wheel, held_flags), 2, "wheel-other-window");
    wheel.window = 7;
    wheel.x = 150;
    expect(after(fresh, wheel, held_flags), 2, "wheel-outside");

    return failures;
}
"#;

#[tear_pbt::test]
fn mac_preview_option_blood_driver_low_device_bits() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("main.m");
    fs::write(&source, SRC).unwrap();

    let harness = dir.path().join("harness");
    let preview_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../native/host/mac");
    let clang = Command::new("clang")
        .args(["-x", "objective-c", "-I"])
        .arg(&preview_dir)
        .arg(&source)
        .args(["-framework", "AppKit", "-o"])
        .arg(&harness)
        .output()
        .unwrap();
    assert!(
        clang.status.success(),
        "clang failed: {}",
        String::from_utf8_lossy(&clang.stderr)
    );

    let cases = (
        gens::constant_from([58u16, 61u16]),
        gens::u32_range(0..=0xffffu32),
        gens::u32_range(0..=0xffffu32),
        gens::constant_from([CAPS_LOCK, FUNCTION_KEY]),
    );

    property(cases, move |_, (key_code, press_low, finish_sample_low, changed_flag)| {
        let arguments = [
            key_code.to_string(),
            press_low.to_string(),
            finish_sample_low.to_string(),
            changed_flag.to_string(),
        ];
        let outcome = Command::new(&harness).args(arguments).output().unwrap();
        assert!(
            outcome.status.success(),
            "key_code={key_code} press_low={press_low:#x} finish_sample_low={finish_sample_low:#x} changed_flag={changed_flag:#x}: {}",
            String::from_utf8_lossy(&outcome.stdout)
        );
    })
    .example((58u16, 0x20, 0, CAPS_LOCK))
    .example((61u16, 0, 0x20, FUNCTION_KEY))
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
