use super::{tests::Trial, *};
use sigil_core::Run;
use tear_pbt::prelude::*;

#[test]
fn manifest_commands() {
    let manifest = GitHub::new(Settings::default()).manifest();
    assert_eq!((manifest.id.0, manifest.name), ("github", "GitHub"));
    for command in &manifest.commands {
        assert_eq!(command.keywords, ["github"]);
    }
    assert_eq!(
        manifest
            .commands
            .iter()
            .map(|cmd| (cmd.id.0, cmd.title))
            .collect::<Vec<_>>(),
        [("repos", "Search Repositories"), ("prs", "Pull Requests")]
    );
}

#[tear_pbt::test]
fn root_suggestions() {
    let cases = (
        gens::constant_from([
            ("gh", true),
            ("GH", true),
            ("Gh", true),
            ("gH", true),
            ("ghost", false),
            ("github", false),
            ("猫", false),
            ("", false),
        ]),
        gens::constant_from([" ", "  ", "\t", "\u{2003}"]),
        gens::constant_from(["", "pr", "PR", "Pr"]),
        gens::constant_from([" ", "  ", "\n", "\u{2002}"]),
        gens::constant_from(["", "x", "猫:a", "prism", "foo  pr  x", "🦀 β", "a:b:c"]),
    );
    property(cases, |cx, ((prefix, github), sep, pr, gap, terms)| {
        let t = Trial::new(0, None);
        let text = format!("  {prefix}{sep}{pr}{gap}{terms} \t");
        let items = t.plugin.suggest(&Query::new(&text));
        if !github || terms.is_empty() {
            cx.collect("none");
            assert!(items.is_empty());
            return;
        }
        let (cmd, label, title) = if pr.is_empty() {
            ("repos", "GitHub repositories", "Search Repositories")
        } else {
            ("prs", "pull requests", "Pull Requests")
        };
        cx.collect(cmd);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, format!("Search {label} for “{terms}”"));
        let action = items[0].actions.primary();
        assert_eq!(action.title, format!("Search {label}"));
        let Run::Plugin(payload) = &action.run else {
            panic!("expected plugin payload")
        };
        assert_eq!(&*payload.0, format!("{cmd}:{terms}"));
        let Outcome::Push(view) = t.plugin.perform(payload.clone(), &t.host) else {
            panic!("expected pushed view")
        };
        assert_eq!(view.title(), title);
        assert_eq!(view.initial_query(), terms);
    })
    .cover("none", 5.)
    .cover("repos", 1.)
    .cover("prs", 2.)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
