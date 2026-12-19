#[test]
fn version_exits_before_starting_rune() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_sigil"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "sigil {}\n",
            option_env!("SIGIL_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
        )
    );
}
