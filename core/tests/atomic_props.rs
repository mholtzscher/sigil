use sigil_core::write_atomic;
use std::{
    fs,
    io::Read,
    sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};
use tear_pbt::prelude::*;
mod support;
use support::tempdir;

fn temp(i: usize) -> String {
    format!(".sigil-{}-{i}.tmp", std::process::id())
}

#[tear_pbt::test(runs = 40)]
fn stale_siblings_and_self_named_destinations() {
    property(
        (
            gens::usize_range(2..=6),
            gens::bool(),
            gens::bytes().max_len(128),
        ),
        |cx, (n, self_named, bytes)| {
            cx.collect(if self_named {
                "temp destination"
            } else {
                "ordinary"
            });

            let scratch = tempdir().unwrap();
            let dir = scratch.path().join("missing/sub");
            let path = dir.join(if self_named { temp(n) } else { "data".into() });
            fs::create_dir_all(&dir).unwrap();
            for i in 0..n {
                fs::write(dir.join(temp(i)), b"stale").unwrap();
            }
            write_atomic(&path, &bytes).unwrap();
            assert_eq!(fs::read(&path).unwrap(), bytes, "replace");
            for i in 0..n {
                assert_eq!(
                    fs::read(dir.join(temp(i))).unwrap(),
                    b"stale",
                    "preserve stale"
                );
            }
            assert_eq!(fs::read_dir(dir).unwrap().count(), n + 1, "cleanup");
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test(runs = 40)]
fn racing_writes_are_whole() {
    property(
        gens::vec(gens::constant_from([0usize, 1, 4095, 4096, 65537]), 2..=5),
        |cx, sizes| {
            if sizes.contains(&0) {
                cx.collect("truncate");
            }
            if sizes.contains(&65537) {
                cx.collect("large");
            }
            let scratch = tempdir().unwrap();
            let path = &scratch.path().join("shared");
            fs::write(path, b"before").unwrap();
            let writes: Vec<_> = sizes
                .into_iter()
                .enumerate()
                .map(|(i, n)| vec![i as u8; n])
                .collect();
            let started = &AtomicUsize::new(0);
            let completed = &AtomicUsize::new(0);
            let mut overlaps = 0;
            let start = &Barrier::new(writes.len() + 1);
            thread::scope(|scope| {
                let workers: Vec<_> = writes
                    .iter()
                    .map(|bytes| {
                        scope.spawn(move || {
                            start.wait();
                            started.fetch_add(1, Ordering::SeqCst);
                            write_atomic(path, bytes).unwrap();
                            completed.fetch_add(1, Ordering::SeqCst);
                        })
                    })
                    .collect();
                start.wait();
                while workers.iter().any(|worker| !worker.is_finished()) {
                    let before = completed.load(Ordering::SeqCst);
                    let seen = fs::read(path).unwrap();
                    if started.load(Ordering::SeqCst) > before {
                        overlaps += 1;
                    }
                    assert!(seen == b"before" || writes.contains(&seen), "partial read");
                }
            });
            if overlaps > 0 {
                cx.collect("read overlapped a write");
            }
            assert!(writes.contains(&fs::read(path).unwrap()), "winner");
            assert_eq!(
                fs::read_dir(scratch.path()).unwrap().count(),
                1,
                "no debris"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn open_reader_keeps_the_old_file_across_replacement() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("shared");
    let old = vec![0x55; 1024 * 1024];
    let new = vec![0xaa; 8 * 1024 * 1024];
    fs::write(&path, &old).unwrap();
    // Split one read across the commit so an in-place rewrite always tears it.
    let mut reader = fs::File::open(&path).unwrap();
    let mut seen = vec![0; 4096];
    reader.read_exact(&mut seen).unwrap();
    thread::scope(|scope| {
        let writer = scope.spawn(|| write_atomic(&path, &new).unwrap());
        while !writer.is_finished() {
            let current = fs::read(&path).unwrap();
            assert!(current == old || current == new, "partial replacement");
        }
    });
    reader.read_to_end(&mut seen).unwrap();
    assert!(seen == old, "original reader saw an in-place rewrite");
    assert!(
        fs::read(path).unwrap() == new,
        "new reader missed replacement"
    );
}
