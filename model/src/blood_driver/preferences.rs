//! D3 A4/A7 preferences property: generated edit sequences through the
//! real driver. Each step's reported fields are checked against an
//! independent toml_edit parse of the actual disk text, private mode
//! bits, preserved unrelated content, and adjacent-step transitions.

use super::*;
use serde::Deserialize;
use tear_pbt::prelude::*;
use toml_edit::{DocumentMut, Value};

const SLUGS: [&str; 6] = ["arcane", "swiss", "mon", "cut-glass", "classic", "bogus"];
const ORIGINALS: [Option<&str>; 5] = [
    Some(
        "[appearance]\ntheme='swiss'\nicon_set='mon'\n# keep-me\n[fixture]\nneighbor='keep'\n[plugins.github]\ntoken='x'\n[updates]\nchannel='stable'\ncheck=false\n",
    ),
    Some(""),
    None,
    Some("[appearance]\ntheme='arcane'\nicon_set='arcane'\n[updates]\nchannel='dev'\ncheck=true\n"),
    Some("[appearance\ntheme='mon'\n"),
];
type Fields = (String, Option<String>, bool, bool, String);

#[derive(Clone, Debug, Deserialize)]
struct StepOut {
    ok: bool,
    error: Option<String>,
    disk: Option<String>,
    mode: Option<u64>,
    theme: String,
    icons: Option<String>,
    apps_enabled: bool,
    check: bool,
    channel: String,
    #[serde(default)]
    orgs: Vec<String>,
    #[serde(default)]
    refresh_minutes: u64,
    #[serde(default)]
    org_rows: Vec<String>,
    #[serde(default)]
    org_row_ids: Vec<u64>,
    #[serde(default)]
    int_text: String,
    #[serde(default)]
    held: bool,
}
#[derive(Deserialize)]
struct Out {
    steps: Vec<StepOut>,
}

fn fields(s: &StepOut) -> Fields {
    (
        s.theme.clone(),
        s.icons.clone(),
        s.apps_enabled,
        s.check,
        s.channel.clone(),
    )
}
fn val<'a>(doc: &'a DocumentMut, sec: &str, key: &str) -> Option<&'a Value> {
    doc.get(sec)
        .and_then(|s| s.as_table_like())
        .and_then(|t| t.get(key))
        .and_then(|i| i.as_value())
}
fn disk_fields(disk: &str) -> Fields {
    let doc: DocumentMut = disk.parse().expect("disk toml parses");
    let txt = |sec: &str, key: &str| {
        val(&doc, sec, key)
            .and_then(|v| v.as_str())
            .map(str::to_owned)
    };
    let flag = |sec: &str, key: &str, dflt: bool| {
        val(&doc, sec, key)
            .and_then(|v| v.as_bool())
            .unwrap_or(dflt)
    };
    let apps = doc
        .get("plugins")
        .and_then(|s| s.as_table_like())
        .and_then(|t| t.get("apps"))
        .and_then(|i| i.as_table_like())
        .and_then(|t| t.get("enabled"))
        .and_then(|i| i.as_value())
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    (
        txt("appearance", "theme").unwrap_or_else(|| "arcane".into()),
        txt("appearance", "icon_set"),
        apps,
        flag("updates", "check", true),
        txt("updates", "channel").unwrap_or_else(|| "stable".into()),
    )
}
fn defaults() -> Fields {
    ("arcane".into(), None, true, true, "stable".into())
}
fn keep(f: &Fields, p: &Fields, mask: u8) {
    if mask & 1 == 0 {
        assert_eq!(f.0, p.0)
    }
    if mask & 2 == 0 {
        assert_eq!(f.1, p.1)
    }
    if mask & 4 == 0 {
        assert_eq!(f.2, p.2)
    }
    if mask & 8 == 0 {
        assert_eq!(f.3, p.3)
    }
    if mask & 16 == 0 {
        assert_eq!(f.4, p.4)
    }
}

#[tear_pbt::test]
fn blood_driver_preferences_sequences() {
    let step_gen = gens::tuple((gens::usize_range(0..=7usize), gens::usize_range(0..=5usize)));
    let sequence = gens::tuple((
        gens::usize_range(0..=4usize),
        gens::vec(step_gen, 1..=6usize),
    ));
    property(sequence, |_cx, (ti, raw_steps)| {
        let original = ORIGINALS[ti];
        let malformed = ti == 4;
        let meta: Vec<(usize, String)> = raw_steps
            .iter()
            .map(|&(e, si)| {
                let slug = SLUGS[si];
                let text = match e {
                    0 | 1 => slug.to_string(),
                    6 => if si % 2 == 0 { "stable" } else { "dev" }.to_string(),
                    _ => String::new(),
                };
                (e, text)
            })
            .collect();
        let names = [
            "theme",
            "icons",
            "match",
            "reset",
            "apps",
            "auto-update",
            "channel",
            "reopen",
        ];
        let sent: Vec<serde_json::Value> = meta
            .iter()
            .map(|&(e, ref text)| serde_json::json!({"edit": names[e], "text": text}))
            .collect();
        let mut d = Driver::open().expect("open driver");
        let out: Out = d
            .request(serde_json::json!({
                "event": "preferences", "original": original, "preferences": sent,
            }))
            .expect("preferences request");
        assert_eq!(out.steps.len(), meta.len());
        let mut prev_f: Fields = match original {
            Some(t) if !malformed => disk_fields(t),
            _ => defaults(),
        };
        let mut prev_disk: Option<String> = original.map(str::to_owned);
        for ((edit, text), r) in meta.iter().zip(&out.steps) {
            let f = fields(r);
            if malformed {
                assert_eq!(r.disk.as_deref(), original, "malformed disk unchanged");
                assert_eq!(r.ok, *edit == 7, "malformed only reopen ok");
                prev_f = f;
                prev_disk = r.disk.clone();
                continue;
            }
            assert_eq!(r.mode, r.disk.as_ref().map(|_| 0o600), "private disk mode");
            if let Some(disk) = &r.disk {
                assert_eq!(disk_fields(disk), f, "reported fields match disk reload");
                if ti == 0 {
                    assert!(
                        disk.contains("# keep-me") && disk.contains("neighbor='keep'"),
                        "unrelated preserved"
                    );
                }
            }
            let p = &prev_f;
            match edit {
                0 | 1 if text == "bogus" => {
                    assert!(!r.ok && r.error.is_some(), "bogus slug refused");
                    assert_eq!(
                        (&f, &r.disk),
                        (p, &prev_disk),
                        "bogus leaves step unchanged"
                    );
                }
                0 => {
                    assert!(r.ok);
                    assert_eq!(f.0.as_str(), text.as_str(), "theme applied");
                    keep(&f, p, 1);
                }
                1 => {
                    assert!(r.ok);
                    assert_eq!(f.1.as_deref(), Some(text.as_str()), "icons pinned");
                    keep(&f, p, 2);
                }
                2 => {
                    assert!(r.ok);
                    assert_eq!(f.1, None, "match unpins icons");
                    keep(&f, p, 2);
                }
                3 => {
                    assert!(r.ok);
                    assert_eq!(
                        (f.0.as_str(), f.1.as_deref()),
                        ("arcane", None),
                        "reset appearance"
                    );
                    keep(&f, p, 3);
                }
                4 => {
                    assert!(r.ok);
                    assert_eq!(f.2, !p.2, "apps toggled");
                    keep(&f, p, 4);
                }
                5 => {
                    assert!(r.ok);
                    assert_eq!(f.3, !p.3, "auto-update toggled");
                    keep(&f, p, 8);
                }
                6 if text == &p.4 => {
                    assert_eq!(
                        (r.ok, r.error.as_deref()),
                        (false, Some("No change")),
                        "same channel"
                    );
                    assert_eq!(&f, p, "same channel unchanged");
                }
                6 => {
                    assert!(r.ok);
                    assert_eq!(f.4.as_str(), text.as_str(), "channel applied");
                    keep(&f, p, 16);
                }
                _ => {
                    assert!(r.ok, "reopen ok");
                    assert_eq!(
                        (&f, &r.disk),
                        (p, &prev_disk),
                        "reopen reloads same disk state"
                    );
                }
            }
            prev_f = f;
            prev_disk = r.disk.clone();
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

const GH_TOKEN: &str = "synthetic-fallback";
const GH_SEED: &str = "# keep-me\n[appearance]\ntheme='swiss'\n[fixture]\nneighbor='keep'\n[plugins.github]\n# gh-keep\nenabled=false\ntoken='synthetic-fallback'\norgs=['acme','globex']\nrefresh_minutes=20\n[updates]\nchannel='stable'\ncheck=false\n";
const INT_POOL: [&str; 8] = ["abc", "4", "1441", "5", "30", "1440", "-5", ""];

fn gh_val<'a>(doc: &'a DocumentMut, key: &str) -> Option<&'a Value> {
    doc.get("plugins")?
        .as_table_like()?
        .get("github")?
        .as_table_like()?
        .get(key)?
        .as_value()
}

// Literal decoded GitHub fields: (orgs, refresh_minutes, enabled, token).
fn gh_literal(disk: &str) -> (Vec<String>, i64, bool, String) {
    let doc: DocumentMut = disk.parse().expect("disk literal parses");
    let orgs = gh_val(&doc, "orgs")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|i| i.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let refresh = gh_val(&doc, "refresh_minutes")
        .and_then(|v| v.as_integer())
        .unwrap_or(15);
    let enabled = gh_val(&doc, "enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    (
        orgs,
        refresh,
        enabled,
        gh_val(&doc, "token")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .unwrap_or_default(),
    )
}

fn int_outcome(text: &str) -> Result<i64, &'static str> {
    match text.parse::<i64>() {
        Ok(v) if (5..=1440).contains(&v) => Ok(v),
        Ok(_) => Err("Enter a value between 5 and 1440"),
        Err(_) => Err("Enter a whole number."),
    }
}

// GitHub list/integer fields through the real driver, as generated
// transactions. Commits are paired with their edit, so outcomes
// follow from the text just entered and the previous reported step,
// checked against an independent toml_edit parse of the disk text.
#[tear_pbt::test]
fn blood_driver_preferences_github_fields() {
    // Transaction atoms: (kind, row position, value index, aux).
    let atom = gens::tuple((
        gens::usize_range(0..=4usize),
        gens::usize_range(0..=3usize),
        gens::usize_range(0..=7usize),
        gens::usize_range(0..=3usize),
    ));
    let sequence = gens::tuple((
        gens::vec(atom, 1..=4usize),
        gens::usize_range(0..=4usize),
        gens::usize_range(0..=4usize),
    ));
    property(sequence, |_cx, (atoms, at1, at2)| {
        // Kind 5: ticket overtaken by a newer edit. Kind 6: ticket
        // committed by its own Enter/blur first. Insert both at
        // generated positions so every sequence contains each path.
        let mut trans = atoms;
        trans.insert(at1 % (trans.len() + 1), (5, 0, at1 % 3 + 3, at2 % 3 + 3));
        trans.insert(at2 % (trans.len() + 1), (6, 0, at1 % 3 + 3, at2 % 2));
        let mut steps: Vec<(&str, usize, String)> = Vec::new();
        for &(kind, pos, aux, aux2) in &trans {
            let row_text = format!("r{}x{}", steps.len(), aux);
            match kind {
                0 => {
                    steps.push(("org-add", 0, String::new()));
                    steps.push(("org-row", pos, row_text));
                }
                1 => {
                    steps.push(("org-row", pos, row_text));
                    steps.push(("org-blur", pos, String::new()));
                }
                2 => steps.push(("org-remove", pos, String::new())),
                3 | 4 => {
                    steps.push(("int-text", 0, INT_POOL[aux].to_string()));
                    steps.push((if kind == 3 { "int-submit" } else { "int-blur" }, 0, String::new()));
                }
                _ => {
                    steps.push(("int-text", 0, INT_POOL[aux].to_string()));
                    steps.push((if aux2 % 2 == 0 { "hold-submit" } else { "hold-blur" }, 0, String::new()));
                    if kind == 5 {
                        steps.push(("int-text", 0, INT_POOL[aux2].to_string()));
                    } else {
                        steps.push((if aux2 % 2 == 0 { "int-blur" } else { "int-submit" }, 0, String::new()));
                    }
                    steps.push(("drain", 0, String::new()));
                }
            }
        }
        let sent: Vec<serde_json::Value> = steps
            .iter()
            .map(|&(e, pos, ref t)| serde_json::json!({"edit": e, "index": pos, "text": t}))
            .collect();
        let mut d = Driver::open().expect("open driver");
        let out: Out = d
            .request(serde_json::json!({"event": "preferences", "original": GH_SEED, "preferences": sent}))
            .expect("preferences request");
        assert_eq!(out.steps.len(), steps.len());
        let nonempty = |rows: &[String]| rows.iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<String>>();
        let mut prev_orgs = gh_literal(GH_SEED).0;
        let mut prev_refresh = gh_literal(GH_SEED).1;
        let mut prev_rows: Vec<String> = vec!["acme".into(), "globex".into()];
        let mut prev_ids: Vec<u64> = vec![1, 2];
        let mut prev_int = "20".to_string();
        let mut prev_disk: Option<String> = Some(GH_SEED.to_string());
        for ((edit, pos, text), r) in steps.iter().zip(&out.steps) {
            let disk = r.disk.as_ref().expect("disk present");
            let lit = gh_literal(disk);
            assert_eq!(r.mode, Some(0o600), "private disk mode");
            assert_eq!(lit.0, r.orgs, "literal orgs match reported");
            assert_eq!(lit.1, r.refresh_minutes as i64, "literal refresh matches reported");
            assert!(!lit.2, "github stays disabled");
            assert_eq!(lit.3, GH_TOKEN, "fallback token preserved");
            assert!(disk.contains("# keep-me") && disk.contains("# gh-keep") && disk.contains("neighbor='keep'") && disk.contains("theme='swiss'"), "siblings and comments preserved");
            assert_eq!(r.org_rows.len(), r.org_row_ids.len(), "row texts and ids align");
            assert!(r.org_row_ids.windows(2).all(|w| w[0] < w[1]), "row ids strictly increase");
            let valid_pos = *pos < prev_rows.len();
            // Shared transition checks: draft-only steps leave the disk
            // untouched; draft rows follow the single row action, and
            // ids are stable except for add (fresh) and remove (dropped).
            if matches!(*edit, "org-add" | "org-row" | "int-text" | "hold-submit" | "hold-blur") {
                assert_eq!(r.disk, prev_disk, "draft step leaves disk");
            }
            if *edit == "int-text" {
                assert_eq!(r.int_text, *text, "int draft text");
            }
            let mut want_rows = prev_rows.clone();
            match *edit {
                "org-add" => want_rows.push(String::new()),
                "org-row" if valid_pos => want_rows[*pos].clone_from(text),
                "org-remove" if valid_pos => {
                    want_rows.remove(*pos);
                }
                _ => {}
            }
            assert_eq!(r.org_rows, want_rows, "draft rows after step");
            if *edit == "org-add" {
                assert_eq!(&r.org_row_ids[..prev_ids.len()], &prev_ids[..], "add keeps prior ids");
                assert!(r.org_row_ids.last().copied().unwrap_or(0) > prev_ids.iter().copied().max().unwrap_or(0), "new row id fresh");
            } else {
                let mut want_ids = prev_ids.clone();
                if *edit == "org-remove" && valid_pos {
                    want_ids.remove(*pos);
                }
                assert_eq!(r.org_row_ids, want_ids, "row ids stable");
            }
            match *edit {
                "org-remove" if valid_pos => {
                    assert!(r.ok && r.error.is_none(), "valid remove commits");
                    assert_eq!(r.orgs, nonempty(&want_rows), "disk orgs after remove");
                    assert_eq!(lit.1, prev_refresh, "remove leaves refresh");
                }
                "org-remove" => {
                    assert!(!r.ok, "invalid remove refused");
                    assert_eq!(r.disk, prev_disk, "invalid remove leaves disk");
                }
                "org-blur" if valid_pos => {
                    assert_eq!(r.orgs, nonempty(&want_rows), "blur commits draft rows");
                    assert_eq!(lit.1, prev_refresh, "blur leaves refresh");
                    if r.orgs != prev_orgs {
                        assert!(r.ok && r.error.is_none(), "changed draft blur commits");
                    }
                }
                "org-blur" => {
                    assert!(!r.ok, "invalid blur refused");
                    assert_eq!(r.disk, prev_disk, "invalid blur leaves disk");
                }
                "int-submit" | "int-blur" => match int_outcome(&prev_int) {
                    Ok(v) => {
                        assert!(r.ok && r.error.is_none(), "valid int commits");
                        assert_eq!(lit.1, v, "valid int literal");
                        assert_eq!(r.int_text, v.to_string(), "int draft resets to saved");
                        assert_eq!(r.orgs, prev_orgs, "int commit leaves disk orgs");
                    }
                    Err(msg) => {
                        assert_eq!((r.ok, r.error.as_deref()), (false, Some(msg)), "invalid int refused");
                        assert_eq!(r.disk, prev_disk, "invalid int leaves disk");
                        assert_eq!(r.int_text, prev_int, "invalid int keeps draft");
                    }
                },
                "hold-submit" | "hold-blur" => {
                    assert_eq!(r.int_text, prev_int, "hold leaves int draft");
                    assert!(r.held, "hold after edit parks a ticket");
                }
                "drain" => {
                    assert!(!r.ok && r.error.is_some(), "overtaken ticket refused");
                    assert_eq!(r.disk, prev_disk, "refused drain leaves disk");
                    assert_eq!(r.int_text, prev_int, "refused drain keeps draft");
                    assert!(!r.held, "drain consumes held ticket");
                }
                _ => {}
            }
            prev_orgs.clone_from(&r.orgs);
            prev_refresh = r.refresh_minutes as i64;
            prev_rows.clone_from(&r.org_rows);
            prev_ids.clone_from(&r.org_row_ids);
            prev_int.clone_from(&r.int_text);
            prev_disk.clone_from(&r.disk);
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[derive(Debug, Deserialize)]
struct CredentialStepOut {
    mode: String,
    account: String,
    page: String,
    masked_len: u64,
    pending_kind: String,
    pending_account: String,
    held: bool,
    took: bool,
    change_ok: bool,
    change_kind: String,
    eligible_save: bool,
    stored_github: bool,
    stored_gif: bool,
    streamer: bool,
    error: bool,
}

#[derive(Debug, Deserialize)]
struct CredentialsOut {
    steps: Vec<CredentialStepOut>,
}

// Generated instruction sequences through the real credential
// editor: each step is checked against the previous reported
// public state. Witness blocks (save take, reveal delivery,
// stale check) are inserted at generated positions.
#[tear_pbt::test]
fn blood_credentials_driver_sequences() {
    let sequence = gens::tuple((
        gens::vec(gens::usize_range(0..=24usize), 3..=8usize),
        gens::usize_range(0..=8usize),
        gens::usize_range(0..=8usize),
        gens::usize_range(0..=8usize),
    ));
    property(sequence, |_cx, (ops, at1, at2, at3)| {
        // Witness blocks stay intact between random segments cut
        // at generated points; each block re-establishes its page
        // and status first, so surrounding ops cannot break it.
        let mut cuts = [at1, at2, at3].map(|c| c % (ops.len() + 1));
        cuts.sort_unstable();
        let w1: [(usize, u8); 6] = [(16, 0), (21, 0), (0, 0), (4, 0), (5, 0), (13, 1)];
        let w2: [(usize, u8); 7] = [(16, 0), (21, 0), (20, 0), (6, 0), (7, 0), (12, 0), (15, 2)];
        let w3: [(usize, u8); 7] = [(16, 0), (0, 0), (2, 0), (5, 0), (12, 0), (2, 0), (14, 3)];
        let mut steps: Vec<(usize, u8)> = Vec::new();
        let push_seg = |seg: &[usize], out: &mut Vec<(usize, u8)>| {
            for &op in seg {
                out.push((op, 0u8));
            }
        };
        push_seg(&ops[..cuts[0]], &mut steps);
        steps.extend(w1);
        push_seg(&ops[cuts[0]..cuts[1]], &mut steps);
        steps.extend(w2);
        push_seg(&ops[cuts[1]..cuts[2]], &mut steps);
        steps.extend(w3);
        push_seg(&ops[cuts[2]..], &mut steps);
        let sent: Vec<serde_json::Value> = steps
            .iter()
            .map(|&(op, _)| serde_json::json!({"op": op}))
            .collect();
        let mut d = Driver::open().expect("open driver");
        let out: CredentialsOut = d
            .request(serde_json::json!({"event": "credentials", "steps": sent}))
            .expect("credentials request");
        assert_eq!(out.steps.len(), steps.len());
        let (mut pm, mut pa, mut pp, mut pml, mut ppk, mut ppa) =
            ("idle", "", "github", 0u64, "", "");
        let (mut psg, mut psf, mut pst, mut pes) = (false, false, false, false);
        let (mut held_kind, mut held_acct) = ("", "");
        // True only while the held ticket is the reveal issued most
        // recently: set on capture/take, cleared by a fresh Reveal
        // request (which no held ticket can have captured yet).
        let mut held_reveal_current = false;
        for ((op, tag), r) in steps.iter().zip(&out.steps) {
            assert!(
                ["idle", "editing", "reveal-pending", "revealed"].contains(&r.mode.as_str()),
                "known mode"
            );
            assert!(
                ["", "github", "gif"].contains(&r.account.as_str()),
                "known account"
            );
            assert!(
                ["", "save", "remove", "reveal"].contains(&r.pending_kind.as_str()),
                "known ticket kind"
            );
            assert!(
                r.account.is_empty() || r.page == r.account,
                "editor account only on its page"
            );
            assert!(
                r.mode == "editing" || r.masked_len == 0,
                "masked length only while editing"
            );
            assert_eq!(
                r.change_ok,
                r.change_kind == "set" || r.change_kind == "remove",
                "change kind matches eligibility"
            );
            assert!(
                r.pending_kind != "reveal" || r.mode == "reveal-pending",
                "reveal ticket only while pending"
            );
            assert!(
                !r.eligible_save || r.mode == "editing",
                "save eligibility only while editing"
            );
            let stored = |acct: &str| if acct == "github" { psg } else { psf };
            match *op {
                0 | 1 => {
                    let acct = if *op == 0 { "github" } else { "gif" };
                    if pm == "editing" && pa == acct {
                        assert_eq!(
                            (r.mode.as_str(), r.masked_len),
                            ("editing", pml),
                            "duplicate begin keeps draft"
                        );
                    } else if pp == acct {
                        assert_eq!(
                            (r.mode.as_str(), r.account.as_str(), r.masked_len),
                            ("editing", acct, 0),
                            "begin on its page edits empty"
                        );
                    } else {
                        assert_eq!(
                            (r.mode.as_str(), r.account.as_str(), r.masked_len),
                            (pm, pa, pml),
                            "begin refused off-page"
                        );
                    }
                }
                2..=4 => {
                    let added = [15u64, 3, 32][*op - 2];
                    assert_eq!(r.mode.as_str(), pm, "typing never changes mode");
                    if pm == "editing" {
                        assert_eq!(r.masked_len, pml + added, "typing appends to the draft");
                    } else {
                        assert_eq!(r.masked_len, pml, "typing outside editing is refused");
                    }
                }
                5 => {
                    if pm == "editing" && ppk.is_empty() && pes {
                        assert_eq!(
                            (r.pending_kind.as_str(), r.pending_account.as_str()),
                            ("save", pa),
                            "eligible save queues a save ticket"
                        );
                    } else {
                        assert_eq!(
                            r.pending_kind.as_str(),
                            ppk,
                            "ineligible save queues nothing"
                        );
                        if pm == "editing" && ppk.is_empty() && !pes {
                            assert!(r.error, "blank save attempt reports an error");
                        }
                    }
                    assert_eq!(r.mode.as_str(), pm, "save never changes mode");
                }
                6 => {
                    assert_eq!(
                        (r.mode.as_str(), r.pending_kind.as_str()),
                        ("idle", ""),
                        "cancel idles and drops tickets"
                    );
                    assert_eq!(r.account.as_str(), "", "cancel clears the editor account");
                }
                7 | 8 => {
                    let acct = ["github", "gif"][*op - 7];
                    let eligible =
                        pp == acct && ppk.is_empty() && pm == "idle" && stored(acct) && !pst;
                    if eligible {
                        held_reveal_current = false;
                        assert_eq!(
                            (
                                r.mode.as_str(),
                                r.pending_kind.as_str(),
                                r.pending_account.as_str()
                            ),
                            ("reveal-pending", "reveal", acct),
                            "eligible reveal queues a reveal ticket"
                        );
                    } else {
                        assert_eq!(
                            (r.mode.as_str(), r.pending_kind.as_str()),
                            (pm, ppk),
                            "ineligible reveal changes nothing"
                        );
                    }
                }
                9 => {
                    if pm == "revealed" || pm == "reveal-pending" {
                        assert_eq!(r.mode.as_str(), "idle", "hide conceals revealed or pending");
                    } else {
                        assert_eq!(r.mode.as_str(), pm, "hide outside reveal keeps mode");
                    }
                    if ppk == "reveal" {
                        assert_eq!(r.pending_kind.as_str(), "", "hide drops the reveal ticket");
                    } else {
                        assert_eq!(r.pending_kind.as_str(), ppk, "hide keeps other tickets");
                    }
                }
                10 | 11 => {
                    let acct = ["github", "gif"][*op - 10];
                    let eligible = pp == acct && ppk.is_empty() && pm != "editing" && stored(acct);
                    if eligible {
                        assert_eq!(
                            (
                                r.mode.as_str(),
                                r.pending_kind.as_str(),
                                r.pending_account.as_str()
                            ),
                            ("idle", "remove", acct),
                            "eligible remove queues a remove ticket and conceals"
                        );
                    } else {
                        assert_eq!(
                            (r.mode.as_str(), r.pending_kind.as_str()),
                            (pm, ppk),
                            "ineligible remove changes nothing"
                        );
                    }
                }
                12 => {
                    assert_eq!(r.held, !ppk.is_empty(), "capture peeks the pending ticket");
                    assert_eq!(
                        r.pending_kind.as_str(),
                        ppk,
                        "capture leaves the ticket queued"
                    );
                }
                13 => {
                    assert_eq!(r.took, !ppk.is_empty(), "take succeeds only with a ticket");
                    if r.took {
                        assert_eq!(r.pending_kind.as_str(), "", "take empties the queue");
                    } else {
                        assert_eq!(r.pending_kind.as_str(), ppk, "empty take leaves the queue");
                    }
                    assert_eq!(r.mode.as_str(), pm, "take never changes mode");
                    if *tag == 1 {
                        assert!(
                            r.change_ok && r.change_kind == "set",
                            "witness: fresh save ticket drains as set"
                        );
                    }
                    if r.change_kind == "set" {
                        assert_eq!(r.mode.as_str(), "editing", "a set change only from editing");
                    }
                    if r.change_kind == "remove" {
                        assert!(stored(ppa), "remove change only while stored");
                    }
                }
                14 => {
                    if *tag == 3 {
                        assert!(
                            !r.change_ok && r.change_kind.is_empty(),
                            "witness: overtaken save ticket refused"
                        );
                    }
                    if held_kind == "reveal" {
                        assert!(!r.change_ok, "reveal tickets carry no change payload");
                    }
                    assert_eq!(r.pending_kind.as_str(), ppk, "check leaves the queue");
                }
                15 => {
                    let accept = held_kind == "reveal"
                        && held_reveal_current
                        && pm == "reveal-pending"
                        && pa == held_acct;
                    if accept {
                        assert_eq!(
                            r.mode.as_str(),
                            "revealed",
                            "current reveal reply is revealed"
                        );
                    } else {
                        assert_eq!(r.mode.as_str(), pm, "late reveal reply is not revealed");
                    }
                    if *tag == 2 {
                        assert_eq!(
                            r.mode.as_str(),
                            "revealed",
                            "witness: held reveal delivered"
                        );
                    }
                }
                16..=18 => {
                    let want_page = ["github", "gif", "general"][*op - 16];
                    assert_eq!(r.page.as_str(), want_page, "page op lands on its page");
                    assert_eq!(
                        (r.mode.as_str(), r.pending_kind.as_str(), r.account.as_str()),
                        ("idle", "", ""),
                        "page leave closes the editor and drops tickets"
                    );
                }
                19 => {
                    assert!(r.streamer, "streamer turns on");
                    if pm == "revealed" || pm == "reveal-pending" {
                        assert_eq!(r.mode.as_str(), "idle", "streamer conceals reveal state");
                    } else {
                        assert_eq!(r.mode.as_str(), pm, "streamer keeps editing draft mode");
                    }
                    if ppk == "reveal" {
                        assert_eq!(
                            r.pending_kind.as_str(),
                            "",
                            "streamer drops the reveal ticket"
                        );
                    }
                }
                20 => {
                    assert!(!r.streamer, "streamer turns off");
                    assert_eq!(r.mode.as_str(), pm, "streamer off changes no mode");
                }
                21 => assert!(r.stored_github, "github marked stored"),
                22 => assert!(r.stored_gif, "gif marked stored"),
                23 => assert!(!r.stored_github, "github marked missing"),
                _ => assert!(!r.stored_gif, "gif marked missing"),
            }
            match *op {
                12 => {
                    held_kind = if ppk.is_empty() { "" } else { ppk };
                    held_acct = if ppk.is_empty() { "" } else { ppa };
                    held_reveal_current = held_kind == "reveal";
                }
                13 if r.took => {
                    held_kind = ppk;
                    held_acct = ppa;
                    held_reveal_current = held_kind == "reveal";
                }
                _ => {}
            }
            pm = &r.mode;
            pa = &r.account;
            pp = &r.page;
            pml = r.masked_len;
            ppk = &r.pending_kind;
            ppa = &r.pending_account;
            psg = r.stored_github;
            psf = r.stored_gif;
            pst = r.streamer;
            pes = r.eligible_save;
        }
    })
    // Minimized nightly counterexample: a held reveal is delivered
    // after conceal/reopen issued a fresh reveal on the same account;
    // the stale epoch must be refused, not revealed.
    .example((vec![0, 0, 16, 1, 7, 15], 0, 0, 6))
    .runs(48)
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
