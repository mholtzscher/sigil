//! The shell's colour palette: neutral near-black chrome with the app icon's amber
//! (`assets/icon/sigil.svg`, `#F4B740`) as the only accent. Selection is a neutral grey
//! marked by an amber rail. Views use these names instead of raw hex so the launcher,
//! Settings and toasts stay in one family. Symbol and letter tiles keep their own
//! categorical colours (`symbols.rs`).

/// The icon's amber: the selection rail, focus rings, switches, the primary button.
pub const ACCENT: u32 = 0xf4b740;
/// Text drawn on an `ACCENT` fill (the icon's background).
pub const ON_ACCENT: u32 = 0x15131c;

/// Launcher panel and Settings window background.
pub const WINDOW: u32 = 0x0e0e11;
/// Settings navigation sidebar.
pub const SIDEBAR: u32 = 0x121215;
/// Cards, toasts and other raised surfaces.
pub const SURFACE: u32 = 0x18181c;
/// Popovers drawn over the panel (the action menu, the HUD).
pub const POPOVER: u32 = 0x1f1f24;
/// Text field background, an inset well below every surface.
pub const FIELD: u32 = 0x0a0a0c;

/// Card outline.
pub const BORDER: u32 = 0x27272d;
/// Hairline separators.
pub const DIVIDER: u32 = 0x1d1d22;
/// Unfocused text field outline.
pub const FIELD_BORDER: u32 = 0x34343c;

/// Selected row or navigation entry, drawn with an `ACCENT` rail on its leading edge.
pub const SELECTION: u32 = 0x222227;
/// Selected entry inside a `POPOVER`.
pub const POPOVER_SELECTION: u32 = 0x2a2a30;

/// Headings and emphasised text.
pub const TEXT_STRONG: u32 = 0xf4f4f5;
/// Secondary labels and descriptions.
pub const TEXT_MUTED: u32 = 0xa1a1aa;
/// Text field placeholders.
pub const PLACEHOLDER: u32 = 0x8b8b94;

/// Attention sweep and badge for `Attention::Important` rows.
pub const ATTENTION_IMPORTANT: u32 = 0xffc766;
/// Attention sweep and badge for `Attention::TimeSensitive` rows.
pub const ATTENTION_TIME_SENSITIVE: u32 = 0x93c5fd;
/// Attention sweep and badge for `Attention::Critical` rows.
pub const ATTENTION_CRITICAL: u32 = 0xfca5a5;

/// Error text.
pub const ERROR: u32 = 0xff9f8f;
/// Outline of a field with an error.
pub const ERROR_BORDER: u32 = 0xe0806f;
/// Background behind an error message.
pub const ERROR_SURFACE: u32 = 0x2e1a1a;

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(rgb: u32) -> f64 {
        let channel = |shift: u32| {
            let c = f64::from((rgb >> shift) & 0xff) / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// `rgb` with white at `alpha` painted over it.
    fn over_white(rgb: u32, alpha: f64) -> u32 {
        [16, 8, 0].iter().fold(0, |out, shift| {
            let c = f64::from((rgb >> shift) & 0xff);
            out | (((c + (255.0 - c) * alpha).round() as u32) << shift)
        })
    }

    /// Every text colour stays readable (WCAG AA, 4.5:1) on every background it is drawn on.
    #[test]
    fn text_meets_aa_contrast_on_its_backgrounds() {
        let backgrounds = [
            WINDOW,
            SIDEBAR,
            SURFACE,
            POPOVER,
            FIELD,
            SELECTION,
            POPOVER_SELECTION,
        ];
        let texts = [
            0xffffff,
            TEXT_STRONG,
            TEXT_MUTED,
            ERROR,
            ACCENT,
            ATTENTION_IMPORTANT,
            ATTENTION_TIME_SENSITIVE,
            ATTENTION_CRITICAL,
        ];
        for bg in backgrounds {
            for fg in texts {
                let ratio = contrast(fg, bg);
                assert!(ratio >= 4.5, "{fg:06x} on {bg:06x} is {ratio:.2}:1");
            }
        }
        for bg in [WINDOW, FIELD] {
            assert!(contrast(PLACEHOLDER, bg) >= 4.5, "placeholder on {bg:06x}");
        }
        assert!(contrast(ON_ACCENT, ACCENT) >= 4.5);
        assert!(contrast(ERROR, ERROR_SURFACE) >= 4.5);
        assert!(contrast(TEXT_MUTED, ERROR_SURFACE) >= 4.5);
        // Accessory tags draw muted text on an 8% white pill over the row.
        for row in [WINDOW, SELECTION] {
            let pill = over_white(row, 0.08);
            assert!(contrast(TEXT_MUTED, pill) >= 4.5, "tag on {pill:06x}");
        }
    }
}
