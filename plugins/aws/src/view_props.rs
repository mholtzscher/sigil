use super::*;
use crate::tests::{Fake, Reply, Trial, VERIFY, settings};
use sigil_core::{Effect, Run, Screen, Section, Shortcut};
use std::{collections::HashSet, sync::atomic::Ordering::Relaxed};
use tear_pbt::prelude::*;

const START: &str = "https://example.awsapps.com/start";
fn catalog(rows: Vec<(&str, Vec<&str>)>) -> Catalog {
    let accounts = ["111122223333", "222233334444", "333344445555"]
        .into_iter()
        .zip(rows)
        .map(|(id, (name, roles))| {
            (
                Account {
                    account_id: id.into(),
                    account_name: name.into(),
                    email_address: String::new(),
                },
                roles.into_iter().map(String::from).collect(),
            )
        })
        .collect();
    Catalog {
        version: CATALOG_VERSION,
        start_url: START.into(),
        region: "us-east-1".into(),
        synced_at_unix: 1,
        environments: build_environments(accounts),
    }
}
fn open(phase: SyncPhase, catalog: Option<Catalog>) -> (view::Environments, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    let config = if phase == SyncPhase::Unconfigured {
        Settings::default()
    } else {
        settings()
    };
    let mut sync = sync::Sync::new(config, fake.clone());
    sync.fixture(SyncSnapshot { phase, catalog });
    let view = view::Environments::new(Arc::new(sync), String::new());
    (view, fake)
}
fn search<'a>(view: &'a mut dyn View, q: &str) -> &'a [Section] {
    view.set_query(q);
    let before = format!("{:?}", view.screen());
    view.set_query(q);
    assert_eq!(view.initial_query(), q);
    assert!(!view.poll());
    assert_eq!(before, format!("{:?}", view.screen()));
    let Screen::List { sections } = view.screen() else {
        panic!("expected list")
    };
    assert!(sections.iter().all(|s| !s.items.is_empty()));
    sections
}
fn actions<'a>(item: &'a Item, names: &[&str]) -> Vec<&'a Action> {
    let actions: Vec<_> = item.actions.iter().collect();
    assert_eq!(
        actions.iter().map(|a| a.title.as_ref()).collect::<Vec<_>>(),
        names
    );
    for a in &actions {
        match a.title.as_ref() {
            "Open Settings" => assert!(
                matches!(&a.run,Run::Effect(Effect::OpenCommand(c)) if c.plugin.0=="sigil" && c.command.0=="settings")
            ),
            "Sync" | "Sync Again" | "Retry Sync" => {
                assert!(matches!(&a.run,Run::Plugin(p) if p.0.as_ref()=="sync"))
            }
            "Cancel Sync" => assert!(matches!(&a.run,Run::Plugin(p) if p.0.as_ref()=="cancel")),
            "Open Browser Again" => {
                assert!(matches!(&a.run,Run::Effect(Effect::OpenUrl(url)) if url==VERIFY))
            }
            "Copy Verification Code" => assert!(
                matches!(&a.run,Run::Effect(Effect::Copy(c)) if c.text.as_deref()==Some("ABCD"))
            ),
            _ => {}
        }
    }
    actions
}
fn check_item(item: &Item, e: &Environment) {
    assert_eq!(item.title, e.title());
    assert_eq!(item.subtitle, Some(e.subtitle()));
    let a = actions(
        item,
        &[
            "Open Console",
            "Copy Console URL",
            "Copy Account ID",
            "Open AWS Start Page",
        ],
    );
    let url = format!(
        "{START}/#/console?account_id={}&role_name={}",
        e.account_id, e.role_name
    );
    assert!(matches!(&a[0].run,Run::Effect(Effect::OpenUrl(u)) if u==&url));
    assert_eq!(a[1].shortcut, Some(Shortcut("cmd+shift+c")));
    assert!(
        matches!(&a[1].run,Run::Effect(Effect::Copy(c)) if c.text.as_deref()==Some(url.as_str()))
    );
    assert!(
        matches!(&a[2].run,Run::Effect(Effect::Copy(c)) if c.text.as_deref()==Some(&e.account_id))
    );
    assert!(matches!(&a[3].run,Run::Effect(Effect::OpenUrl(u)) if u==START));
}
fn results(sections: &[Section], sync: bool) -> &[Item] {
    let mut sections = sections.iter();
    let items = if let Some(s) = sections.next() {
        assert_eq!(s.title.as_deref(), Some("Environments"));
        &s.items[..]
    } else {
        &[]
    };
    if sync {
        let s = sections.next().unwrap();
        assert_eq!(s.title.as_deref(), Some("Actions"));
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.items[0].title, "Sync AWS Environments");
        actions(&s.items[0], &["Sync", "Open Settings"]);
    }
    assert!(sections.next().is_none());
    items
}
fn subsequence(text: &str, token: &str) -> bool {
    let mut chars = text.chars();
    token
        .chars()
        .all(|c| chars.any(|ch| ch.eq_ignore_ascii_case(&c)))
}

fn check_search(
    view: &mut dyn View,
    catalog: &[Environment],
    pick: usize,
    offset: usize,
    width: usize,
) {
    let target = &catalog[pick % catalog.len()];
    let mut queries = vec![String::new(), " \t ".into(), "zzzz".into()];
    // Generated fields are ASCII and at least four characters long.
    let [account, role, id] =
        [&target.account_name, &target.role_name, &target.account_id].map(|field| {
            let len = 2 + width % (field.len() - 2);
            let start = offset % (field.len() - len + 1);
            let part = &field[start..start + len];
            let mixed: String = field
                .chars()
                .enumerate()
                .map(|(i, c)| {
                    if i % 2 == 0 {
                        c.to_ascii_uppercase()
                    } else {
                        c.to_ascii_lowercase()
                    }
                })
                .collect();
            queries.extend([
                field.clone(),
                part.into(),
                field.chars().step_by(2).collect(),
                format!("  {mixed} \t"),
            ]);
            part
        });
    queries.extend([
        format!("{account} {role}"),
        format!("{account} {id}"),
        format!("{id} {role}"),
    ]);

    for q in queries {
        let sections = search(view, &q);
        let items = results(sections, q.trim().is_empty());
        let mut seen = HashSet::new();
        for item in items {
            assert!(seen.insert(item.key.as_str()));
            let e = catalog
                .iter()
                .find(|e| e.key() == item.key.as_str())
                .unwrap();
            check_item(item, e);
            let fields = format!("{} {} {}", e.account_name, e.role_name, e.account_id);
            assert!(
                q.split_whitespace().all(|word| subsequence(&fields, word)),
                "unexpected {e:?} for {q:?}"
            );
        }
        match q.trim() {
            "" => assert_eq!(
                items.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(),
                catalog.iter().map(Environment::key).collect::<Vec<_>>()
            ),
            "zzzz" => assert!(sections.is_empty()),
            _ => {
                assert!(
                    seen.contains(target.key().as_str()),
                    "missing target {target:?} for {q:?}"
                );
                for e in catalog {
                    let fields = format!("{} {} {}", e.account_name, e.role_name, e.account_id)
                        .to_ascii_lowercase();
                    if q.split_whitespace()
                        .all(|word| fields.contains(&word.to_ascii_lowercase()))
                    {
                        assert!(seen.contains(e.key().as_str()), "missing {e:?} for {q:?}");
                    }
                }
            }
        }
    }
}

fn check_rank(name: &str) {
    // The scattered match sorts first in the catalog; identical names tie on score.
    let scattered = format!(
        "a{}",
        name.chars().flat_map(|c| ['x', c]).collect::<String>()
    );
    let cat = catalog(vec![
        (&scattered, vec!["Viewer"]),
        (name, vec!["Viewer"]),
        (name, vec!["Viewer"]),
    ]);
    let (mut view, _) = open(SyncPhase::Idle, Some(cat.clone()));
    let items = results(search(&mut view, name), false);
    assert_eq!(
        items.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(),
        [1, 2, 0].map(|i| cat.environments[i].key())
    );
}

#[tear_pbt::test]
fn view_search_and_ranking() {
    let row = gens::tuple((
        gens::constant_from(["staging", "staging-east", "production", "sandbox", "ops-eu"]),
        gens::vec(
            gens::constant_from(["ReadOnlyAccess", "AdministratorAccess", "PowerUserAccess"]),
            1..=3,
        ),
    ));
    property(
        (
            gens::vec(row, 1..=3),
            gens::usize_range(0..=8),
            gens::usize_range(0..=16),
            gens::usize_range(0..=16),
        ),
        |_, (rows, pick, offset, width)| {
            let cat = catalog(rows);
            let (mut view, _) = open(SyncPhase::Idle, Some(cat.clone()));
            check_search(&mut view, &cat.environments, pick, offset, width);
            check_rank(&cat.environments[pick % cat.environments.len()].account_name);

            let trial = Trial::new(settings());
            trial.sync(Reply::Ready);
            let snapshot = trial.aws.0.snapshot();
            assert_eq!(snapshot.phase, SyncPhase::Idle);
            let live = &snapshot.catalog.as_ref().unwrap().environments;
            let calls = trial.fake.calls.load(Relaxed);
            let jobs = trial.queue.jobs.lock().unwrap().len();
            assert!(calls > 0);
            assert_eq!(jobs, 0);
            let mut view = trial
                .aws
                .open(&CommandId("environments"), trial.host.clone())
                .unwrap();
            check_search(&mut *view, live, pick, offset, width);
            assert_eq!(trial.fake.calls.load(Relaxed), calls);
            assert_eq!(trial.queue.jobs.lock().unwrap().len(), jobs);
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
#[tear_pbt::test]
fn view_status_banners_and_actions() {
    use SyncPhase::*;
    let phase = gens::constant_from([
        Unconfigured,
        Idle,
        Starting,
        WaitingForBrowser(AuthProgress {
            user_code: "ABCD".into(),
            verification_uri_complete: VERIFY.into(),
            expires_at_unix: 100,
        }),
        Fetching,
        Failed(Error::AccessDenied),
        Failed(Error::RateLimited),
    ]);
    property((phase, gens::usize_range(0..=2)), |_, (phase, state)| {
        let cache = match state {
            0 => None,
            1 => Some(catalog(vec![])),
            _ => Some(catalog(vec![
                ("staging", vec!["ReadOnlyAccess"]),
                ("production", vec!["PowerUserAccess"]),
            ])),
        };
        let (mut view, fake) = open(phase.clone(), cache.clone());
        for q in ["", "staging", "absent"] {
            let mut sections = search(&mut view, q);
            assert_eq!(fake.calls.load(Relaxed), 0);
            let banner: Option<(String, &str, &[&str])> = match &phase {
                Unconfigured => {
                    Some(("Configure AWS start page".into(), "key", &["Open Settings"]))
                }
                Idle if state == 0 => Some((
                    "Sync AWS Environments".into(),
                    "cloud",
                    &["Sync", "Open Settings"],
                )),
                Idle if state == 1 => Some((
                    "No AWS environments found".into(),
                    "cloud",
                    &["Sync Again", "Open Settings"],
                )),
                Idle => None,
                Starting => Some(("Starting AWS sign-in…".into(), "cloud", &["Cancel Sync"])),
                Fetching => Some((
                    "Syncing AWS environments…".into(),
                    "cloud",
                    &["Cancel Sync"],
                )),
                WaitingForBrowser(_) => Some((
                    "Waiting for AWS browser sign-in — code ABCD".into(),
                    "cloud",
                    &[
                        "Open Browser Again",
                        "Copy Verification Code",
                        "Cancel Sync",
                    ],
                )),
                Failed(err) => Some((
                    if cache.is_some() {
                        format!("Couldn't sync: {}", err.message())
                    } else {
                        err.message()
                    },
                    "warning",
                    &["Retry Sync", "Open Settings"],
                )),
            };
            if let Some((title, icon, names)) = banner {
                let (top, rest) = sections.split_first().unwrap();
                assert!(top.title.is_none());
                assert_eq!(top.items.len(), 1);
                let item = &top.items[0];
                assert_eq!(item.title, title);
                assert!(matches!(item.icon,Icon::Symbol(s) if s==icon));
                actions(item, names);
                sections = rest;
            }
            let items = results(sections, state == 2 && phase == Idle && q.is_empty());
            let expected: Vec<_> = cache
                .iter()
                .flat_map(|c| &c.environments)
                .filter(|e| phase != Unconfigured && e.account_name.contains(q))
                .map(Environment::key)
                .collect();
            assert_eq!(
                items.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(),
                expected
            );
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

fn check_poll(view: &mut dyn View, query: &str, banner: Option<&str>, expected: &[&str]) {
    assert!(view.poll(), "missed transition to {banner:?}");
    assert_eq!(view.initial_query(), query);
    let Screen::List { mut sections } = view.screen() else {
        panic!("expected list")
    };
    if let Some(title) = banner {
        let (top, rest) = sections.split_first().unwrap();
        assert!(top.title.is_none());
        assert_eq!(top.items.len(), 1);
        assert_eq!(top.items[0].title, title);
        sections = rest;
    }
    let items = results(sections, false);
    assert_eq!(
        items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(),
        expected
    );
    assert_eq!(sections.is_empty(), expected.is_empty());
    assert!(!view.poll());
}

#[tear_pbt::test]
fn view_polls_live_sync_transitions() {
    let outcomes = gens::vec(
        gens::constant_from([Some(Reply::Ready), Some(Reply::Denied), None]),
        1..=3,
    );
    property(
        (gens::usize_range(0..=1), outcomes),
        |_, (role, outcomes)| {
            let t = Trial::new(settings());
            let mut view = t
                .aws
                .open(&CommandId("environments"), t.host.clone())
                .unwrap();
            let query = format!("  rOlE{role}  ");
            view.set_query(&query);
            assert!(!view.poll());
            let production = format!("Production (Role{role})");
            let sandbox = format!("Sandbox1 (Role{role})");
            let mut expected = vec![];
            // First populate the catalog, then keep its filtered rows through refreshes.
            for outcome in std::iter::once(Some(Reply::Ready)).chain(outcomes) {
                let v = &mut *view;
                v.perform(Payload("sync".into()), &t.host);
                check_poll(v, &query, Some("Starting AWS sign-in…"), &expected);
                t.queue.latest();
                check_poll(
                    v,
                    &query,
                    Some("Waiting for AWS browser sign-in — code ABCD"),
                    &expected,
                );
                match outcome {
                    None => {
                        v.perform(Payload("cancel".into()), &t.host);
                        check_poll(v, &query, None, &expected);
                        t.queue.latest();
                        assert!(!v.poll());
                    }
                    Some(Reply::Denied) => {
                        *t.fake.reply.lock().unwrap() = Reply::Denied;
                        t.queue.latest();
                        let error = format!("Couldn't sync: {}", Error::AccessDenied.message());
                        check_poll(v, &query, Some(&error), &expected);
                    }
                    Some(Reply::Ready) => {
                        *t.fake.reply.lock().unwrap() = Reply::Ready;
                        // The same job enters Fetching and publishes the catalog. Block its
                        // first role response until the view has observed Fetching.
                        std::thread::scope(|scope| {
                            let _gate = t.fake.role_reply.lock().unwrap();
                            let before = t.fake.roles.load(Relaxed);
                            let worker = scope.spawn(|| t.queue.latest());
                            while t.fake.roles.load(Relaxed) == before {
                                assert!(!worker.is_finished(), "worker exited before role lookup");
                                std::thread::yield_now();
                            }
                            check_poll(v, &query, Some("Syncing AWS environments…"), &expected);
                        });
                        expected = vec![production.as_str(), sandbox.as_str()];
                        check_poll(v, &query, None, &expected);
                    }
                    _ => unreachable!(),
                }
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
