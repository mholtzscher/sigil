use super::*;
use std::collections::HashSet;
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn fresh_ordered_ids() {
    let action = gens::constant_from([
        "paste:v4",
        "paste:v7",
        "copy:v4",
        "copy:v7",
        "copy:v5",
        "paste:v7:",
    ]);
    property(gens::vec(action, 1..=80), |cx, actions| {
        let mut seen = HashSet::new();
        let mut previous: Option<Uuid> = None;
        for action in actions {
            cx.collect(action);
            let Outcome::Done(effects) = perform(Payload(action.into())) else {
                panic!()
            };
            let text = match (action, effects.as_slice()) {
                ("copy:v5" | "paste:v7:", [Effect::Hud(_)]) => continue,
                ("paste:v4" | "paste:v7", [Effect::Paste(c)])
                | ("copy:v4" | "copy:v7", [Effect::Copy(c)]) => c.text.as_deref().unwrap(),
                _ => panic!("wrong effect for {action}"),
            };
            let id = Uuid::parse_str(text).unwrap();
            assert_eq!(text, id.hyphenated().to_string());
            assert_eq!(id.as_bytes()[8] >> 6, 0b10);
            assert_eq!(
                id.as_bytes()[6] >> 4,
                action.as_bytes().last().unwrap() - b'0'
            );
            assert!(seen.insert(id));
            if action.ends_with('7')
                && let Some(old) = previous.replace(id)
            {
                assert!(old < id);
                let millis = |u: Uuid| u.as_u128() >> 80;
                assert!(millis(old) <= millis(id));
                cx.collect(if millis(old) == millis(id) {
                    "same ms"
                } else {
                    "later ms"
                });
            }
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
