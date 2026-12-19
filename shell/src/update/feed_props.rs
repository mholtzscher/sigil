use super::{
    feed::{self, Channel, Offer},
    test_support::{KEY, manifest, parse},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use semver::Version;
use serde_json::{Value, json};
use tear_pbt::prelude::*;

const MAC: &str = "macos-arm64";
const LIMIT: u64 = 256 * 1024 * 1024;

#[tear_pbt::test]
fn valid_manifest() {
    property(
        (
            gens::constant_from(["stable", "dev"]),
            gens::u8_range(0..=255),
            gens::constant_from([1, LIMIT - 1, LIMIT]),
        ),
        |cx, (channel, n, size)| {
            cx.collect(channel);
            let mut v = manifest();
            v["channel"] = json!(channel);
            let expected = if channel == "dev" {
                v["release"]["version"] = json!(format!("0.3.0-dev.{n}+build.1"));
                Channel::Dev
            } else {
                Channel::Stable
            };
            let t = &mut v["release"]["targets"][KEY];
            t["size"] = json!(size);
            t["sha256"] = json!(format!("{n:02x}").repeat(32));
            t["signature"] = json!(STANDARD.encode([n; 64]));
            let f = feed::parse(v.to_string().as_bytes(), expected).unwrap();
            assert_eq!(f.channel, expected);
            assert_eq!(f.release.version.to_string(), v["release"]["version"]);
            let parsed = &f.release.targets[KEY];
            assert_eq!(parsed.size, size);
            assert_eq!(parsed.sha256, v["release"]["targets"][KEY]["sha256"]);
            assert_eq!(parsed.signature, v["release"]["targets"][KEY]["signature"]);
        },
    )
    .cover("dev", 10.0)
    .cover("stable", 10.0)
    .check();
}
fn reject(v: &Value) {
    assert!(
        feed::parse(v.to_string().as_bytes(), Channel::Stable).is_err(),
        "accepted {v}"
    );
}

fn mutate(path: &str, value: Value) {
    let mut v = manifest();
    *v.pointer_mut(path).unwrap() = value;
    reject(&v);
}

#[tear_pbt::test]
fn exact_fields() {
    property(
        gens::constant_from(["", "/release", "/release/targets/linux-x64"]),
        |cx, path| {
            cx.collect(format!("level:{path}"));
            let v = manifest();
            for (key, value) in v.pointer(path).unwrap().as_object().unwrap() {
                let mut bad = v.clone();
                bad.pointer_mut(path)
                    .unwrap()
                    .as_object_mut()
                    .unwrap()
                    .remove(key);
                reject(&bad);
                let renamed = format!("{key}_");
                bad.pointer_mut(path).unwrap()[&renamed] = value.clone();
                reject(&bad);
                bad.pointer_mut(path).unwrap()[key] = value.clone();
                reject(&bad);
                mutate(&format!("{path}/{key}"), Value::Null);
            }
            let mut bad = v;
            bad["release"]["targets"]["linux-arm64"] = bad["release"]["targets"][KEY].clone();
            reject(&bad);
            let targets = &mut bad["release"]["targets"];
            targets.as_object_mut().unwrap().remove(KEY);
            reject(&bad);
        },
    )
    .check();
}

#[tear_pbt::test]
fn identity_and_version() {
    property(gens::u8_range(2..=255), |_, n| {
        for (path, value) in [
            ("/schema", json!(n)),
            ("/schema", json!(0)),
            ("/app", json!(format!("sigil{n}"))),
            ("/channel", json!("dev")),
            ("/channel", json!("Stable")),
            ("/release/version", json!(format!("0.3.0-dev.0{n}"))),
        ] {
            mutate(path, value);
        }
        assert!(feed::parse(manifest().to_string().as_bytes(), Channel::Dev).is_err());
    })
    .check();
}

const URLS: [&str; 2] = ["/release/notes_url", "/release/targets/linux-x64/url"];

#[tear_pbt::test]
fn url_origin_and_prefix() {
    property(gens::constant_from(URLS), |cx, path| {
        cx.collect(path);
        let v = manifest();
        let url = v.pointer(path).unwrap().as_str().unwrap();
        for origin in [
            "http://github.com",
            "ftp://github.com",
            "https://github.com.evil",
            "https://github.com@evil",
            "https://user:pass@github.com",
            "https://github.com:443",
            "https://github.com:8080",
            "https://github.com.",
            "https://evilgithub.com",
        ] {
            mutate(path, json!(url.replace("https://github.com", origin)));
        }
        for segment in ["mholtzscher", "sigil", "releases"] {
            mutate(path, json!(url.replace(segment, &format!("{segment}x"))));
        }
        let prefix = if path == URLS[0] {
            url.split("tag/").next().unwrap()
        } else {
            mutate(path, json!(url.replace("download/", "downloadx/")));
            url.split("v0.3.0/").next().unwrap()
        };
        mutate(path, json!(prefix));
        mutate(path, json!(format!("{prefix}bad path")));
    })
    .check();
}

#[tear_pbt::test]
fn digest_encoding() {
    property(gens::usize_range(0..=63), |_, i| {
        let path = "/release/targets/linux-x64/sha256";
        for ch in ["A", "F", "g", " "] {
            let mut s = "a".repeat(64);
            s.replace_range(i..=i, ch);
            mutate(path, json!(s));
        }
        for len in [i, 65 + i] {
            mutate(path, json!("b".repeat(len)));
        }
    })
    .check();
}

#[tear_pbt::test]
fn signature_encoding() {
    property(gens::u8_range(0..=255), |_, n| {
        let path = "/release/targets/linux-x64/signature";
        let s = STANDARD.encode([n; 64]);
        for bad in [
            s[..86].to_owned(),
            s[..87].to_owned(),
            format!("!{}", &s[1..]),
            format!("{}B==", &s[..85]),
            STANDARD.encode([n; 63]),
            STANDARD.encode([n; 65]),
            STANDARD.encode([n; 66]),
        ] {
            mutate(path, json!(bad));
        }
    })
    .check();
}

#[tear_pbt::test]
fn size_limit() {
    property(
        gens::constant_from([LIMIT + 1, LIMIT * 2, u64::MAX]),
        |_, size| {
            for bad in [json!(size), json!(-1), json!(1.5)] {
                mutate("/release/targets/linux-x64/size", bad);
            }
        },
    )
    .check();
}

#[tear_pbt::test]
fn target_selection() {
    property(
        (
            gens::constant_from([KEY, MAC, "", "Linux-x64", "linux", "macos-arm64/"]),
            gens::u8_range(0..=3),
        ),
        |cx, (key, mask)| {
            let mut v = manifest();
            let targets = &mut v["release"]["targets"];
            if mask & 2 != 0 {
                targets[MAC] = targets[KEY].clone();
                targets[MAC]["url"] =
                    json!("https://github.com/mholtzscher/sigil/releases/download/v0.3.0/mac");
                targets[MAC]["size"] = json!(42);
                targets[MAC]["sha256"] = json!("a".repeat(64));
                targets[MAC]["signature"] = json!(STANDARD.encode([1; 64]));
            }
            if mask & 1 == 0 {
                targets.as_object_mut().unwrap().remove(KEY);
            }
            let f = parse(&v);
            match feed::select(&f, &Version::new(0, 0, 0), key) {
                Offer::UpToDate => assert!(v["release"]["targets"].get(key).is_none()),
                Offer::Newer {
                    version,
                    target,
                    notes_url,
                } => {
                    cx.collect("offered");
                    let t = &v["release"]["targets"][key];
                    assert_eq!(target.url, t["url"]);
                    assert_eq!(target.size, t["size"]);
                    assert_eq!(target.sha256, t["sha256"]);
                    assert_eq!(target.signature, t["signature"]);
                    assert_eq!(notes_url, v["release"]["notes_url"]);
                    assert_eq!(version, f.release.version);
                }
            }
        },
    )
    .cover("offered", 1.0)
    .check();
}

#[tear_pbt::test]
fn increasing_versions() {
    // Numeric tuple order puts dev.9 before dev.10 and stable last.
    let rank = || {
        gens::tuple((
            gens::u8_range(0..=2),
            gens::u8_range(0..=2),
            gens::u8_range(0..=2),
            gens::constant_from([0, 1, 9, 10, 255]),
        ))
    };
    property(
        (rank(), gens::vec(rank(), 1..=12)),
        |cx, (running, mut releases)| {
            let version = |(major, minor, patch, dev): (u8, u8, u8, u8), build: &str| {
                let pre = if dev == 255 {
                    String::new()
                } else {
                    format!("-dev.{dev}")
                };
                Version::parse(&format!("{major}.{minor}.{patch}{pre}{build}")).unwrap()
            };
            let (a, b, c, _) = running;
            releases.extend([
                running,
                (a, b, c, 0),
                (a, b, c, 9),
                (a, b, c, 10),
                (a, b, c, 255),
            ]);
            releases.sort();
            let mut f = parse(&manifest());
            let mut offered = false;
            for candidate in releases {
                for build in ["", "+build.1", "+build.2"] {
                    f.release.version = version(candidate, build);
                    let result = feed::select(&f, &version(running, "+build.1"), KEY);
                    let newer = matches!(result, Offer::Newer { .. });
                    assert!(
                        !offered || newer,
                        "offer disappeared at {:?}",
                        f.release.version
                    );
                    assert_eq!(
                        newer,
                        candidate > running,
                        "candidate {:?}",
                        f.release.version
                    );
                    offered = newer;
                }
            }
            cx.collect(if offered { "upgrade" } else { "latest" });
        },
    )
    .cover("upgrade", 10.0)
    .check();
}

#[tear_pbt::test]
fn platform_key() {
    property(gens::constant_from([KEY, MAC]), |_, key| {
        let host = (std::env::consts::OS, std::env::consts::ARCH);
        let supported = match host {
            ("linux", "x86_64") => Some(KEY),
            ("macos", "aarch64") => Some(MAC),
            _ => None,
        };
        assert_eq!(feed::current_target(), supported);
        let mut f = parse(&manifest());
        let t = f.release.targets.remove(KEY).unwrap();
        f.release.targets.insert(key.to_owned(), t);
        let offer = feed::current_target().map(|k| feed::select(&f, &Version::new(0, 0, 0), k));
        assert_eq!(
            matches!(offer, Some(Offer::Newer { .. })),
            supported == Some(key)
        );
    })
    .check();
}
#[tear_pbt::test]
fn nonempty_artifact() {
    property(gens::constant_from([KEY, MAC]), |_, key| {
        let mut v = manifest();
        let targets = &mut v["release"]["targets"];
        let mut t = targets.as_object_mut().unwrap().remove(KEY).unwrap();
        t["size"] = json!(0);
        targets[key] = t;
        reject(&v);
    })
    .check();
}

#[tear_pbt::test]
fn no_traversal() {
    property(
        (
            gens::constant_from(URLS),
            gens::constant_from([".", "%2E", "%2e", "..", "%2e%2e", ".%2E", "%2E.", "%2E%2e"]),
            gens::constant_from(["\\", "%2f", "%2F", "%5c", "%5C"]),
            gens::constant_from([("", "tag/v1"), ("tag", "v1"), ("tag/v1", "")]),
        ),
        |_, (path, up, separator, (before, after))| {
            let v = manifest();
            let url = v.pointer(path).unwrap().as_str().unwrap();
            let prefix = url
                .split(if path == URLS[0] { "tag/" } else { "v0.3.0/" })
                .next()
                .unwrap();
            mutate(path, json!(format!("{prefix}{up}/x")));
            mutate(path, json!(format!("{prefix}{before}{separator}{after}")));
        },
    )
    .check();
}

#[tear_pbt::test]
fn no_query() {
    property(gens::constant_from(URLS), |_, path| {
        let v = manifest();
        let url = v.pointer(path).unwrap().as_str().unwrap();
        mutate(path, json!(format!("{url}?x")));
    })
    .check();
}

#[tear_pbt::test]
fn no_fragment() {
    property(gens::constant_from(URLS), |_, path| {
        let v = manifest();
        let url = v.pointer(path).unwrap().as_str().unwrap();
        mutate(path, json!(format!("{url}#x")));
    })
    .check();
}

#[tear_pbt::test]
fn objects_only() {
    property(
        gens::constant_from(["", "/release", "/release/targets/linux-x64"]),
        |_, path| {
            let fields = match path {
                "" => ["schema", "app", "channel", "release"],
                "/release" => ["version", "published_at", "notes_url", "targets"],
                _ => ["url", "size", "sha256", "signature"],
            };
            let v = manifest();
            let obj = v.pointer(path).unwrap();
            mutate(path, json!(fields.map(|k| &obj[k])));
        },
    )
    .check();
}
