use super::scan;
use sigil_core::{Icon, Run};
use std::{fs, path::Path};
use tear_pbt::prelude::*;

const ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Editor\n";

#[tear_pbt::test]
fn arbitrary_entries() {
    property(
        (
            gens::bytes().max_len(256),
            gens::string_of(gens::char(), 0..=80),
            gens::constant_from(["", "Exec=", "Icon=", "Name=", "Hidden=", "#"]),
        ),
        |cx, (bytes, text, field)| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("test.desktop");
            fs::write(&path, &bytes).unwrap();
            let items = scan::desktops(&[dir.path().into()]);
            match std::str::from_utf8(&bytes) {
                Ok(raw) => {
                    cx.collect("utf8");
                    assert_eq!(
                        items.len(),
                        usize::from(scan::desktop("test.desktop".into(), &path, raw).is_some())
                    );
                }
                Err(_) => {
                    cx.collect("non-utf8");
                    assert!(items.is_empty());
                }
            }
            let raw = format!("{ENTRY}{field}{text}");
            let parsed = scan::desktop("test.desktop".into(), &path, &raw);
            cx.collect(if parsed.is_some() {
                "parsed"
            } else {
                "rejected"
            });
            if raw.contains('\0') || field == "Name=" {
                assert!(parsed.is_none());
            }
            assert!(scan::desktop("test.desktop".into(), &path, &format!("{raw}\0")).is_none());
        },
    )
    .check();
}

#[tear_pbt::test]
fn desktop_fields() {
    let flag = || gens::constant_from(["false", "", "TrUe", "true", "FALSE", "1"]);
    property(
        (
            flag(),
            flag(),
            gens::constant_from(["", "app", "a/b", "/tmp/My Icon.png", "🌷"]),
            gens::constant_from(["Application", "Application", "Link", ""]),
        ),
        |cx, (hidden, nodisplay, icon, kind)| {
            let text = format!(
                "# comment\r\n[Desktop Entry]\nType={kind}\n\
                Name[fr]=Autre\nName=Editor\nHidden = {hidden} \nNoDisplay={nodisplay}\nIcon={icon}\n\
                GenericName=Edit\nKeywords= abc;; xyz ;\nExec=\"/bin/my editor\" %F\n\
                [Desktop Action More]\nHidden=true\nName=Other"
            );
            let parsed = scan::desktop("a.desktop".into(), Path::new("/a.desktop"), &text);
            if kind != "Application"
                || [hidden, nodisplay]
                    .iter()
                    .any(|s| matches!(*s, "true" | "TrUe"))
            {
                cx.collect("excluded");
                assert!(parsed.is_none());
            } else {
                let item = parsed.unwrap();
                assert_eq!(item.title, "Editor");
                assert_eq!(item.subtitle.as_deref(), Some("Edit"));
                assert_eq!(item.keywords, ["abc", "xyz", "my editor"]);
                match icon {
                    "" => {
                        cx.collect("fallback");
                        assert!(matches!(item.icon, Icon::Symbol("app")));
                    }
                    "/tmp/My Icon.png" => {
                        cx.collect("absolute");
                        assert!(matches!(item.icon,Icon::File(p) if p==Path::new(icon)));
                    }
                    _ => {
                        cx.collect("themed");
                        assert!(matches!(item.icon,Icon::Themed(s) if s==icon));
                    }
                }
            }
        },
    )
    .check();
}

#[tear_pbt::test]
fn root_precedence() {
    property(
        (
            gens::vec(gens::usize_range(0..=2), 1..=6),
            gens::usize_range(0..=2),
        ),
        |cx, (order, masked)| {
            let dir = tempfile::tempdir().unwrap();
            let root = |i: usize| dir.path().join(i.to_string());
            let relative = ["sub/edit.desktop", "sub-edit.desktop", "sub/edit.desktop"];
            for (i, name) in relative.iter().enumerate() {
                fs::create_dir_all(root(i).join("sub")).unwrap();
                fs::create_dir_all(root(i).join("Editor.app/Nested.app")).unwrap();
                fs::write(root(i).join(name), format!("{ENTRY}Hidden={}", i == masked)).unwrap();
                fs::write(root(i).join("other.desktop"), ENTRY).unwrap();
            }
            let roots: Vec<_> = order.iter().copied().map(root).collect();
            let items = scan::desktops(&roots);
            let first = order[0];
            assert_eq!(items.len(), if first == masked { 1 } else { 2 });
            cx.collect(if first == masked { "masked" } else { "visible" });
            for key in ["other.desktop", "sub-edit.desktop"] {
                if first == masked && key == "sub-edit.desktop" {
                    continue;
                }
                let item = items.iter().find(|i| i.key.as_str() == key).unwrap();
                let path = root(first).join(if key == "other.desktop" {
                    key
                } else {
                    relative[first]
                });
                let Run::Plugin(p) = &item.actions.primary().run else {
                    panic!()
                };
                assert_eq!(Some(p.0.as_ref()), path.to_str());
            }
            let bundles = scan::bundles(&roots);
            let mut unique = roots.clone();
            unique.sort();
            unique.dedup();
            if unique.len() < roots.len() {
                cx.collect("repeated root");
            }
            assert_eq!(bundles.len(), unique.len());
            for root in unique {
                let path = root.join("Editor.app");
                let item = bundles
                    .iter()
                    .find(|i| i.key.as_str() == path.to_str().unwrap())
                    .unwrap();
                assert_eq!(item.title, "Editor");
                assert!(matches!(&item.icon, Icon::App(p) if p == &path));
            }
        },
    )
    .check();
}

#[cfg(unix)]
#[tear_pbt::test]
fn bundles_descend_only_into_ordinary_directories() {
    property(
        gens::vec(
            gens::constant_from(["Utilities", "Vendor Suite", "v1.2"]),
            1..=5,
        ),
        |_, folders| {
            let dir = tempfile::tempdir_in("/dev/shm")
                .or_else(|_| tempfile::tempdir())
                .unwrap();
            let root = dir.path().join("Applications");
            let nested = root.join(folders.iter().collect::<std::path::PathBuf>());
            let app = nested.join("Editor.app");
            fs::create_dir_all(app.join("Contents/Helpers/Helper.app")).unwrap();
            let outside = dir.path().join("Outside");
            fs::create_dir_all(outside.join("Linked.app")).unwrap();
            std::os::unix::fs::symlink(outside, nested.join("Shortcut")).unwrap();

            let items = scan::bundles(&[root]);
            let keys: Vec<_> = items
                .iter()
                .map(|item| Path::new(item.key.as_str()))
                .collect();
            assert_eq!(keys, [app.as_path()]);
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn bundles_mixed_explicit_roots_and_dirs() {
    property(gens::vec(gens::usize_range(0..=3), 0..=3), |_, extras| {
        let dir = tempfile::tempdir_in("/dev/shm")
            .or_else(|_| tempfile::tempdir())
            .unwrap();
        let base = dir.path();
        let library = base.join("Library");
        let editor = library.join("Editor.app");
        let solo = base.join("Explicit/Solo.app");
        for app in [
            editor.clone(),
            solo.clone(),
            base.join("Explicit/Neighbor.app"),
        ] {
            fs::create_dir_all(app.join("Contents/Helpers/Embedded.app")).unwrap();
        }
        let choices = [
            library.clone(),
            solo.clone(),
            base.join("Missing.app"),
            editor.clone(),
        ];
        let mut roots = vec![library, solo.clone()];
        roots.extend(extras.iter().map(|&i| choices[i].clone()));
        let items = scan::bundles(&roots);
        let mut paths: Vec<_> = items.iter().map(|i| Path::new(i.key.as_str())).collect();
        paths.sort();
        let mut expected = [editor.as_path(), solo.as_path()];
        expected.sort();
        assert_eq!(paths, expected);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
