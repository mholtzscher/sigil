//! Build-time emoji data for the native (Blood) picker: one JSON row per
//! emoji, in the `emojis` crate's group order. This module only extracts
//! crate data; it adds no synonyms, ranking, or other app-specific logic
//! (the picker owns those). The pinned crate version keeps the group and
//! skin-tone orderings stable, and the guards below fail the build if the
//! data ever diverges from the orderings the Blood side indexes by.

use std::fs;
use std::path::Path;

use emojis::{Emoji, Group, SkinTone};
use serde_json::{json, Value};

/// Group order the Blood side indexes rows by (`group` is this index).
const GROUP_ORDER: [Group; 9] = [
    Group::SmileysAndEmotion,
    Group::PeopleAndBody,
    Group::AnimalsAndNature,
    Group::FoodAndDrink,
    Group::TravelAndPlaces,
    Group::Activities,
    Group::Objects,
    Group::Symbols,
    Group::Flags,
];

/// The six single skin tones, in enum order 0..=5. For every tone-capable
/// emoji the first six `skin_tones()` variants must be exactly these, so
/// the Blood side can index `variants[tone]` directly.
const SINGLE_TONES: [SkinTone; 6] = [
    SkinTone::Default,
    SkinTone::Light,
    SkinTone::MediumLight,
    SkinTone::Medium,
    SkinTone::MediumDark,
    SkinTone::Dark,
];

/// Writes `<root>/emoji.json`: a JSON array with one row per emoji, in
/// `Group::iter()` order then `group.emojis()` order. Each row is
/// `{group, shortcodes, variants:[{glyph, name}]}` where `variants` is the
/// emoji's `skin_tones()` in crate order (Default first, mixed tones last)
/// or just the base emoji when it has no skin tones. Returns
/// `(rows, variants)` written.
pub fn write(root: &Path) -> Result<(usize, usize), String> {
    let groups: Vec<Group> = Group::iter().collect();
    if groups != GROUP_ORDER {
        return Err(format!(
            "emojis Group order {groups:?} does not match the expected group indexing"
        ));
    }

    let mut rows: Vec<Value> = Vec::new();
    let mut variant_count = 0usize;
    for (index, group) in groups.iter().enumerate() {
        for emoji in group.emojis() {
            if emoji.group() != *group {
                return Err(format!(
                    "emoji {} is in group {:?} but listed under {:?}",
                    emoji.as_str(),
                    emoji.group(),
                    group
                ));
            }
            let variants = check_variants(emoji)?;
            variant_count += variants.len();
            rows.push(json!({
                "group": index,
                "shortcodes": emoji.shortcodes().collect::<Vec<_>>(),
                "variants": variants
                    .iter()
                    .map(|v| json!({"glyph": v.as_str(), "name": v.name()}))
                    .collect::<Vec<_>>(),
            }));
        }
    }
    // `group.emojis()` walks a contiguous slice of `emojis::iter()`; refuse
    // to emit data if a future crate layout would silently drop rows.
    let total = emojis::iter().count();
    if rows.len() != total {
        return Err(format!(
            "group iteration yielded {} emojis but emojis::iter() yields {total}",
            rows.len()
        ));
    }

    let mut text = serde_json::to_string_pretty(&Value::Array(rows))
        .map_err(|e| format!("emoji.json serialisation: {e}"))?;
    text.push('\n');
    fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let out = root.join("emoji.json");
    fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok((total, variant_count))
}

/// The variants to emit for `emoji`, after checking the invariants the
/// Blood side relies on: the first variant is the base emoji itself, and
/// (for tone-capable emoji) the first six variants are the single tones
/// in `SINGLE_TONES` order.
fn check_variants(emoji: &'static Emoji) -> Result<Vec<&'static Emoji>, String> {
    let Some(tones) = emoji.skin_tones() else {
        return Ok(vec![emoji]);
    };
    let variants: Vec<&Emoji> = tones.collect();
    if variants
        .first()
        .is_none_or(|v| v.as_str() != emoji.as_str())
    {
        return Err(format!(
            "first skin-tone variant of {} is not the base emoji",
            emoji.as_str()
        ));
    }
    if variants.len() < SINGLE_TONES.len() {
        return Err(format!(
            "{} has {} skin-tone variants, expected at least {} single tones",
            emoji.as_str(),
            variants.len(),
            SINGLE_TONES.len()
        ));
    }
    for (tone, variant) in SINGLE_TONES.iter().zip(&variants) {
        if variant.skin_tone() != Some(*tone) {
            return Err(format!(
                "skin-tone variants of {} are out of order: expected {:?}, found {:?}",
                emoji.as_str(),
                tone,
                variant.skin_tone()
            ));
        }
    }
    Ok(variants)
}
