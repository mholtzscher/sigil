#![cfg(target_os = "macos")]
//! The real binary under Rune's in-memory login backend. Never touches the system login item.
use std::process::Command;
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn installer_login_binary() {
    // Fresh memory backend starts disabled, so every outcome here is fixed.
    let cases = [
        (vec!["--installer-login", "status"], Some("disabled")),
        (vec!["--installer-login", "enable"], Some("enabled")),
        (vec!["--installer-login", "disable"], Some("disabled")),
        (vec!["--installer-login", "bogus"], None),
        (vec!["--installer-login"], None),
        (vec!["--installer-login", "enable", "extra"], None),
        (vec!["enable", "--installer-login"], None),
    ];
    let report = property(gens::constant_from(cases), |cx, (args, expected)| {
        cx.collect(args.join(" "));
        let out = Command::new(env!("CARGO_BIN_EXE_sigil"))
            .args(&args)
            .env("RUNE_LOGIN_ITEM", "memory")
            .output()
            .expect("run sigil");
        match expected {
            Some(token) => {
                assert!(out.status.success(), "exit {}", out.status);
                assert_eq!(
                    out.stdout,
                    format!("{token}\n").into_bytes(),
                    "stdout token"
                );
                assert!(out.stderr.is_empty(), "stderr empty on success");
            }
            None => {
                assert!(!out.status.success(), "malformed invocation fails");
                assert!(out.stdout.is_empty(), "no stdout token on failure");
                assert!(
                    String::from_utf8_lossy(&out.stderr).contains("usage"),
                    "usage on stderr"
                );
            }
        }
    })
    .runs(24)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
