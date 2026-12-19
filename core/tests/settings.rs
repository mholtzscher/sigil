use launcher_core::{
    config_file::{ConfigEditError, edit},
    settings::{
        FieldKind as K, SettingField, SettingValue as V, SettingsSchema, set_value, validate,
    },
};
use std::fs;
use tempfile::tempdir;

#[test]
fn validates_types_ranges_choices_and_shortcuts() {
    let schema = SettingsSchema {
        fields: vec![
            (
                "count",
                K::Number {
                    min: 1.,
                    max: 3.,
                    integer: true,
                },
                V::Integer(1),
            ),
            (
                "ratio",
                K::Number {
                    min: 0.,
                    max: 1.,
                    integer: false,
                },
                V::Float(0.5),
            ),
            (
                "color",
                K::Choice(vec![("r".into(), "Red".into())]),
                V::String("r".into()),
            ),
            ("hotkey", K::Hotkey, V::String("cmd+shift+k".into())),
            ("enabled", K::Toggle, V::Bool(true)),
            ("paths", K::List, V::List(vec!["a".into(), "b".into()])),
            ("name", K::Text, V::String(String::new())),
            ("root", K::Folder, V::String("/tmp".into())),
            (
                "token",
                K::Secret {
                    account: "test.token".into(),
                },
                V::String(String::new()),
            ),
        ]
        .into_iter()
        .map(|(key, kind, default)| SettingField {
            key: key.into(),
            label: key.into(),
            help: String::new(),
            kind,
            default,
        })
        .collect(),
    };
    for field in &schema.fields {
        validate(&schema, &field.key, &field.default).unwrap();
    }
    for (key, value) in [
        ("count", V::Float(2.)),
        ("count", V::Integer(4)),
        ("ratio", V::Float(f64::NAN)),
        ("color", V::String("Red".into())),
        ("enabled", V::Integer(1)),
        ("paths", V::String("a".into())),
        ("missing", V::Bool(false)),
    ] {
        assert!(validate(&schema, key, &value).is_err());
    }
    for input in ["", "cmd+shift+k", "broken-key", "ctrl+"] {
        validate(&schema, "hotkey", &V::String(input.into())).unwrap();
    }
    assert!(validate(&schema, "hotkey", &V::Integer(1)).is_err());
}

#[test]
fn identical_output_preserves_file_and_modification_time() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, "count = 1 # keep\r\n").unwrap();
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(std::time::UNIX_EPOCH).unwrap();
    let before = file.metadata().unwrap();
    edit(&path, |doc| {
        set_value(doc.as_table_mut(), "count", &V::Integer(1));
        Ok(())
    })
    .unwrap();
    let after = fs::metadata(&path).unwrap();
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(after.ino(), before.ino());
    }
}

#[test]
fn preserves_comments_multiline_strings_and_terminal_newlines() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.toml");
    for newline in ["\r\n", "\n"] {
        for ending in ["", newline] {
            let original="# keep\ncount = 1 # inline\nliteral = '''one\ntwo'''\nbasic = \"\"\"three\nfour\"\"\"".replace('\n',newline)+ending;
            fs::write(&path, &original).unwrap();
            edit(&path, |doc| {
                set_value(doc.as_table_mut(), "count", &V::Integer(2));
                Ok(())
            })
            .unwrap();
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                original.replace("count = 1", "count = 2")
            );
        }
    }
}

#[test]
fn failed_reparse_or_concurrent_external_change_never_overwrites_the_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, "n = 1").unwrap();
    let result = edit(&path, |doc| {
        doc.set_trailing("broken = [");
        Ok(())
    });
    assert!(matches!(result, Err(ConfigEditError::InvalidOutput)));
    assert_eq!(fs::read_to_string(&path).unwrap(), "n = 1");
    let result = edit(&path, |_| {
        fs::write(&path, "n = 3").unwrap();
        Ok(())
    });
    assert!(matches!(result, Err(ConfigEditError::Changed)));
    assert_eq!(fs::read_to_string(&path).unwrap(), "n = 3");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn creates_private_config_and_preserves_existing_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let path = dir.path().join("new/config.toml");
    let mode = || fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    edit(&path, |doc| {
        set_value(doc.as_table_mut(), "list", &V::List(vec!["x".into()]));
        Ok(())
    })
    .unwrap();
    assert_eq!(mode(), 0o600);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    std::thread::scope(|scope| {
        for key in ["one", "two", "three"] {
            let path = &path;
            scope.spawn(move || {
                edit(path, |doc| {
                    set_value(doc.as_table_mut(), key, &V::Bool(true));
                    Ok(())
                })
                .unwrap()
            });
        }
    });
    assert_eq!(mode(), 0o640);
    let doc = fs::read_to_string(&path)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    assert_eq!(doc["list"][0].as_str(), Some("x"));
    for key in ["one", "two", "three"] {
        assert_eq!(doc[key].as_bool(), Some(true));
    }
}
