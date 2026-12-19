//! Exercise the resolver through its public fixture fetcher. Each fresh Favicons
//! simulates restart, so an in-memory hit cannot conceal disk expiry or corruption.
use super::{Shell, favicon::Favicons};
use sigil_core::Services;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tear_pbt::prelude::*;

const PNG: &[u8] = include_bytes!("../assets/fixtures/docs.png");
const LIMIT: usize = 256 * 1024;

fn files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            assert!(path.is_file());
            assert_eq!(path.extension().unwrap(), "icon");
            assert!(!path.file_name().unwrap().to_str().unwrap().contains(':'));
            path
        })
        .collect()
}

#[tear_pbt::test]
fn origin_privacy() {
    let report = property(
        (
            gens::constant_from(["a", "x-y", "foo_bar", "docs"]),
            gens::u8_range(1..=9),
            gens::constant_from(["http", "https"]),
        ),
        |cx, (name, port, scheme)| {
            cx.collect(scheme);
            let shell = Shell::new(None, vec![], vec![]);
            let dir = shell.workers.cache_dir().join("favicons");
            let base = format!("{name}.example");
            let origins = [
                base.clone(),
                format!("{base}:{port}"),
                format!("{base}_{port}"),
                format!("{base}-{port}"),
                format!("[::1]:{port}"),
            ];
            for (i, host) in origins.iter().enumerate() {
                let url = format!("{scheme}://{host}/private?secret=1");
                let success = Favicons::default().image(&shell, &url).is_some();
                assert_eq!(success, host == "docs.example");
                let alias = format!("https://{}/different", host.to_uppercase());
                assert_eq!(Favicons::default().image(&shell, &alias).is_some(), success);
                let keys = files(&dir);
                assert_eq!(keys.len(), i + 1, "distinct authority or alias collision");
                assert!(
                    keys.iter()
                        .all(|p| !p.to_string_lossy().contains("private?"))
                );
            }
            for bad in [
                "file:///private",
                "ftp://docs.example",
                "https://user@docs.example",
                "https://docs%2eexample",
                "https://docs.example\\@other.example/",
            ] {
                assert!(Favicons::default().image(&shell, bad).is_none());
            }
            assert_eq!(files(&dir).len(), origins.len());
        },
    )
    .runs(40)
    .slow_case_ms(Some(3_000))
    .total_generation_timeout_ms(Some(30_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}

#[derive(Clone, Copy, Debug)]
enum Cached {
    Positive,
    Negative,
    Exact,
    Over,
    Corrupt,
}
#[tear_pbt::test]
fn disk_privacy() {
    use Cached::*;
    let report = property(
        (
            gens::constant_from([Positive, Negative, Exact, Over, Corrupt]),
            gens::constant_from([-60i64, 0, 60]),
        ),
        |cx, (kind, offset)| {
            // Seed the opposite of the fixture response so a refetch is observable.
            let shell = Shell::new(None, vec![], vec![]);
            let negative = matches!(kind, Negative);
            let url = if negative {
                "https://docs.example"
            } else {
                "https://absent.example"
            };
            assert_eq!(Favicons::default().image(&shell, url).is_some(), negative);
            let path = files(&shell.workers.cache_dir().join("favicons"))
                .pop()
                .unwrap();
            let mut bytes = PNG.to_vec();
            match kind {
                Negative => bytes.clear(),
                Positive => (),
                Exact | Over => {
                    // Insert a private ancillary chunk before IEND. Trailing
                    // garbage invalidates the PNG even within the byte cap.
                    let size = LIMIT + usize::from(matches!(kind, Over));
                    let len = size - PNG.len() - 12;
                    let end = bytes.split_off(PNG.len() - 12);
                    bytes.extend((len as u32).to_be_bytes());
                    bytes.extend(b"paDd");
                    bytes.resize(bytes.len() + len, 0);
                    // CRC32 of paDd followed by len zero bytes.
                    let crc = if size == LIMIT {
                        0x8d3524f4u32
                    } else {
                        0x685fecac
                    };
                    bytes.extend(crc.to_be_bytes());
                    bytes.extend(end);
                }
                Corrupt => bytes.truncate(12),
            }
            fs::write(&path, &bytes).unwrap();
            // Inject age via mtime: the resolver samples SystemTime internally.
            let ttl = if negative { 86400 } else { 30 * 86400 };
            let age = Duration::from_secs((ttl + offset) as u64);
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(SystemTime::now() - age)
                .unwrap();
            let fresh = offset < 0 && !matches!(kind, Over | Corrupt);
            cx.collect(format!("{kind:?}"));
            cx.collect(if fresh { "reuse" } else { "refetch" });
            let cache = Favicons::default();
            assert_eq!(cache.image(&shell, url).is_some(), negative != fresh);
            assert_eq!(
                fs::read(&path).unwrap(),
                if fresh {
                    bytes
                } else if negative {
                    PNG.to_vec()
                } else {
                    vec![]
                }
            );
            fs::remove_file(&path).unwrap();
            assert_eq!(cache.image(&shell, url).is_some(), negative != fresh);
            assert!(!path.exists(), "memory cache missed");
        },
    )
    .runs(40)
    .slow_case_ms(Some(3_000))
    .total_generation_timeout_ms(Some(30_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
