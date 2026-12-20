use super::{Operation, Output, Row};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Local, SecondsFormat, Utc};
use serde_json::value::RawValue;
use std::collections::BTreeMap;
use url::Url;

const FIELD_LIMIT: usize = 64;

pub(super) fn run(op: Operation, input: &str) -> Output {
    match op {
        Operation::InspectJwt => jwt(input.trim()),
        Operation::ConvertTimestamp => timestamp(input.trim()),
        Operation::InspectUrl => inspect_url(input),
        _ => unreachable!(),
    }
}

fn utc(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

fn relative(time: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let seconds = (time - now).num_seconds().unsigned_abs();
    let (count, unit) = match seconds {
        86400.. => (seconds / 86400, "day"),
        3600.. => (seconds / 3600, "hour"),
        60.. => (seconds / 60, "minute"),
        _ => (seconds, "second"),
    };
    let span = format!("{count} {unit}{}", if count == 1 { "" } else { "s" });
    if time > now {
        format!("in {span}")
    } else {
        format!("{span} ago")
    }
}

fn timestamp(input: &str) -> Output {
    let time = if let Some(ms) = input.strip_suffix("ms") {
        ms.parse().ok().and_then(DateTime::from_timestamp_millis)
    } else if let Ok(n) = input.strip_suffix('s').unwrap_or(input).parse::<i64>() {
        if !input.ends_with('s') && n.unsigned_abs() >= 100_000_000_000 {
            DateTime::from_timestamp_millis(n)
        } else {
            DateTime::from_timestamp(n, 0)
        }
    } else {
        DateTime::parse_from_rfc3339(input).ok().map(|t| t.to_utc())
    }
    .ok_or("Enter Unix seconds, milliseconds (ms), or an RFC 3339 date with offset")?;
    Ok(vec![
        Row::new("UTC", utc(time)),
        Row::new("Local", time.with_timezone(&Local).to_rfc3339()),
        Row::new("Unix seconds", time.timestamp().to_string()),
        Row::new("Unix milliseconds", time.timestamp_millis().to_string()),
        Row::new("Relative", relative(time, Utc::now())),
    ])
}

fn jwt(input: &str) -> Output {
    let mut parts = input.split('.');
    let (Some(header), Some(claims), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("Enter a JWT with header.claims.signature".into());
    };
    if !signature
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("Expected a base64url signature".into());
    }
    let mut rows = Vec::new();
    let now = Utc::now();
    for (section, label, part) in [
        ("Header", "Decoded header", header),
        ("Claims · signature not verified", "Decoded claims", claims),
    ] {
        let text = URL_SAFE_NO_PAD
            .decode(part)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or("Expected base64url JWT header and claims")?;
        let fields: BTreeMap<String, &RawValue> = serde_json::from_str(&text)
            .map_err(|_| "JWT header and claims must be JSON objects")?;
        rows.push(Row {
            section: Some(section),
            ..Row::json(label, &text)
        });
        if fields.len() > FIELD_LIMIT {
            return Err("Use at most 64 fields per JWT object".into());
        }
        for (key, raw) in fields {
            let value = raw.get();
            let mut row = Row::new(
                if section == "Header" {
                    "Header field"
                } else {
                    "Claim"
                },
                serde_json::from_str::<String>(value).unwrap_or_else(|_| value.into()),
            );
            row.section = Some(section);
            if value.starts_with(['[', '{']) {
                row.language = Some("json");
            }
            if section != "Header"
                && matches!(key.as_str(), "exp" | "iat" | "nbf")
                && let Ok(seconds) = value.parse::<f64>()
                && let Some(time) =
                    DateTime::from_timestamp_millis((seconds * 1000.).floor() as i64)
            {
                let date = utc(time);
                row.preview = Some(if key == "exp" {
                    let status = if time > now { "Expires" } else { "Expired" };
                    format!("{date} · {status} {}", relative(time, now))
                } else {
                    date
                });
            }
            row.key = Some(key);
            rows.push(row);
        }
    }
    Ok(rows)
}

fn inspect_url(input: &str) -> Output {
    let mut rows = Vec::new();
    if let Ok(url) = Url::parse(input) {
        rows.push(Row::new("Scheme", url.scheme()));
        if let Some(host) = url.host_str() {
            rows.push(Row::new("Host", host));
        }
        if let Some(port) = url.port() {
            rows.push(Row::new("Port", port.to_string()));
        }
        rows.push(Row::new("Path", url.path()));
        if let Some(query) = url.query() {
            rows.push(Row::new("Query", query));
            for (key, value) in url.query_pairs().take(FIELD_LIMIT) {
                rows.push(Row {
                    key: Some(key.into_owned()),
                    ..Row::new("Query parameter", value)
                });
            }
        }
        if let Some(fragment) = url.fragment() {
            rows.push(Row::new("Fragment", fragment));
        }
    }
    let mut encoded = String::new();
    for b in input.bytes() {
        use std::fmt::Write;
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            encoded.push(b as char);
        } else {
            write!(encoded, "%{b:02X}").unwrap();
        }
    }
    rows.push(Row::new("Percent encoded", encoded));
    if input.contains('%')
        && let Some(decoded) = decode(input)
    {
        rows.push(Row::new("Percent decoded", decoded));
    }
    Ok(rows)
}

fn decode(input: &str) -> Option<String> {
    let mut bytes = input.bytes();
    let mut out = Vec::new();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let mut hex = || char::from(bytes.next()?).to_digit(16);
            (16 * hex()? + hex()?) as u8
        } else {
            b
        });
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests;
