use std::{fs, process::Command};
use tear_pbt::prelude::*;

// A scoped lookup sees the imported identity. The default lookup can see it
// only after registration, and can also see another certificate for the team.
const STUBS: &str = r#"
uuidgen() { echo dummy; }
identity() {
  printf '  %s) %s "Developer ID Application: Sigil (%s)"\n' "$1" "$2" "$APPLE_TEAM_ID"
}
security() {
  case $1 in
    list-keychains)
      if [[ ${4:-} == -s ]]; then
        [[ $scenario != set-fails ]] || return 1
        shift 4
        printf '%s\n' "$@" > search
      elif [[ $scenario == malformed ]]; then
        echo unquoted
      else
        while IFS= read -r path; do printf '    "%s"\n' "$path"; done < search
      fi ;;
    delete-keychain)
      grep -Fxv -- "$2" search > remaining || true
      mv remaining search ;;
    find-identity)
      if [[ $# == 5 ]]; then
        identity 1 "$fingerprint"
      else
        identity 1 2222222222222222222222222222222222222222
        if [[ $scenario != decoy-only ]] && grep -Fxq -- "$kc" search; then
          identity 2 "$fingerprint"
        fi
      fi ;;
  esac
}
codesign() {
  while [[ $# -gt 1 && $1 != --sign ]]; do shift; done
  printf '%s\n' "${2:-missing}"
  grep -Fxq -- "$kc" search
}
"#;

#[tear_pbt::test]
fn macos_signing_search_list() {
    // Run the real setup, signing and EXIT trap without packaging or notarizing an app.
    let src = include_str!("../../.github/release/sign-macos.sh");
    let (setup, rest) = src.split_once("trap cleanup EXIT\n").unwrap();
    let (_, rest) = rest.split_once("APPLE_API_ISSUER_ID:-}").unwrap();
    let (_, rest) = rest.split_once('\n').unwrap();
    let (sign, _) = rest.split_once("\nditto -c -k --keepParent").unwrap();
    let script = format!(
        "{STUBS}{setup}trap cleanup EXIT\nentitlements_file=x.plist\napp=Sigil.app\n{sign}"
    );
    let cases = gens::constant_from(["visible", "decoy-only", "set-fails", "malformed"]);
    let paths = gens::vec(gens::constant_from(["/login", "/with space/b"]), 0..=2);
    let report = property((cases, paths), |cx, (scenario, paths)| {
        cx.collect(scenario);
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().join("tmp");
        fs::create_dir(&tmp).unwrap();
        let search = dir.path().join("search");
        let original = paths.iter().map(|p| format!("{p}\n")).collect::<String>();
        fs::write(&search, &original).unwrap();
        let fingerprint = "1111111111111111111111111111111111111111";
        let out = Command::new("/bin/bash")
            .args(["-c", &script])
            .current_dir(dir.path())
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", &tmp)
            .env("scenario", scenario)
            .env("fingerprint", fingerprint)
            .env("APPLE_TEAM_ID", "ABCDE12345")
            .env("APPLE_CERTIFICATE_P12", "ZHVtbXk=")
            .env("APPLE_CERTIFICATE_PASSWORD", "dummy")
            .env("APPLE_API_KEY", "dummy")
            .output()
            .unwrap();
        let visible = scenario == "visible";
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            out.status.success(),
            visible,
            "exit status {scenario}: {err}"
        );
        let signed = String::from_utf8(out.stdout).unwrap();
        if visible {
            assert_eq!(signed, format!("{fingerprint}\n"), "exact signing identity");
        } else {
            assert!(signed.is_empty(), "no signing attempt {scenario}");
        }
        assert_eq!(
            fs::read_to_string(search).unwrap(),
            original,
            "search list restored"
        );
        assert_eq!(fs::read_dir(tmp).unwrap().count(), 0, "temp work removed");
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
    eprintln!("{} runs: {:?}", report.runs, report.statistics);
}
