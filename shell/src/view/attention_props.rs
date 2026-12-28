//! One tear property over the shipped launcher path: a marked row pushed into
//! the panel shows its level's badge, and the runtime keeps producing frames
//! only while the panel is visible and motion is not reduced (the clocked
//! sweep shader is the only animation source).
use crate::{SIZE, Shell, spec};
use rune::{App, Env};
use sigil_core::{Action, Attention, Effect, Item, PluginId, Screen, Section, View};
use tear_pbt::prelude::*;

struct Marked([Section; 1]);

impl Marked {
    fn new(level: Attention) -> Self {
        Self([Section {
            title: None,
            items: vec![
                Item::new("marked", "Marked row", Action::new("Open", Effect::Close))
                    .attention(level),
            ],
        }])
    }
}

impl View for Marked {
    fn title(&self) -> &str {
        "Marked"
    }
    fn screen(&self) -> Screen<'_> {
        Screen::List { sections: &self.0 }
    }
}

#[tear_pbt::test]
fn marked_row_animation_and_badge() {
    let generator = gens::tuple((
        gens::constant_from([
            Attention::Important,
            Attention::TimeSensitive,
            Attention::Critical,
        ]),
        gens::bool(),
        gens::bool(),
    ));
    property(generator, |_, (level, reduced, visible)| {
        let mut rt = App::new(spec())
            .with_state(Shell::new(None, vec![], vec![]))
            .headless_runtime(SIZE, Env::new(true, 1.));
        rt.set_system_reduced_motion(reduced);
        rt.update(|s, tx| {
            s.push(PluginId("fixture"), Box::new(Marked::new(level)), tx);
            s.visible = visible;
        });
        // Settle: idle runs must stop producing frames; the clocked sweep
        // must still be producing them after 2 simulated seconds.
        let mut animating = true;
        for _ in 0..20 {
            animating = rt.frame(0.1);
            if !animating {
                break;
            }
        }
        if visible && !reduced {
            assert!(animating, "sweep animates for {level:?}");
        } else {
            assert!(
                !animating,
                "idle for {level:?} reduced={reduced} visible={visible}"
            );
        }
        let expected = match level {
            Attention::Important => "Important",
            Attention::TimeSensitive => "Time-sensitive",
            Attention::Critical => "Critical",
        };
        let elements = rt.elements();
        assert!(
            elements
                .iter()
                .any(|e| !e.exiting && e.rect[2] > 0. && e.text.as_deref() == Some(expected)),
            "badge {expected} rendered for {level:?}"
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
