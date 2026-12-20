use super::*;
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn jwt_fields() {
    property(gens::usize_range(0..=59), |_, n| {
        let claims = format!(r#"{{"exp":{n},"iat":{n},"nbf":{n},"sub":"id-{n}"}}"#);
        let token = format!("e30.{}.abc", URL_SAFE_NO_PAD.encode(&claims));
        let rows = run(Operation::InspectJwt, &token).unwrap();
        assert_eq!(rows[0].section, Some("Header"));
        assert!(
            rows[1..]
                .iter()
                .all(|r| r.section == Some("Claims · signature not verified"))
        );
        assert!(
            rows.iter()
                .map(|r| r.key.as_deref().unwrap_or(r.label))
                .eq([
                    "Decoded header",
                    "Decoded claims",
                    "exp",
                    "iat",
                    "nbf",
                    "sub"
                ])
        );
        assert_eq!(rows[0].value, "{}");
        assert_eq!(rows[1].value, claims);
        for row in &rows[2..5] {
            assert_eq!(row.value, n.to_string());
            assert!(
                row.preview
                    .as_ref()
                    .unwrap()
                    .starts_with(&format!("1970-01-01T00:00:{n:02}Z"))
            );
        }
        assert!(rows[2].preview.as_ref().unwrap().contains("Expired"));
        assert_eq!(rows[5].value, format!("id-{n}"));
        assert!(run(Operation::InspectJwt, &format!("{token}.extra")).is_err());
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn equivalent_instants() {
    property(
        (
            gens::constant_from([-1700000000_i64, -1, 0, 1, 1700000000]),
            gens::usize_range(0..=999),
        ),
        |_, (s, fraction)| {
            let ms = s * 1000 + fraction as i64;
            let rows = run(Operation::ConvertTimestamp, &format!("{ms}ms")).unwrap();
            assert_eq!(rows[2].value, s.to_string());
            assert_eq!(rows[3].value, ms.to_string());
            for date in &rows[..2] {
                assert_eq!(
                    DateTime::parse_from_rfc3339(&date.value)
                        .unwrap()
                        .timestamp_millis(),
                    ms
                );
                assert_eq!(
                    run(Operation::ConvertTimestamp, &date.value).unwrap()[..4],
                    rows[..4]
                );
            }
            assert!(rows[4].value.ends_with("ago"));
            assert_eq!(
                timestamp(&s.to_string()).unwrap()[3].value,
                (s * 1000).to_string()
            );
            if ms.unsigned_abs() > 1_000_000_000_000 {
                assert_eq!(timestamp(&ms.to_string()).unwrap()[..4], rows[..4]);
            }
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn url_pairs() {
    property(
        gens::vec(
            gens::constant_from(["+", "%", " ", "&", "🐈", "a", "=", "#", "~"]),
            0..=12,
        ),
        |_, parts| {
            let text = format!("a/{}", parts.concat());
            let encoded = &run(Operation::InspectUrl, &text).unwrap()[0].value;
            assert!(encoded.starts_with("a%2F"));
            assert_eq!(inspect_url(encoded).unwrap()[1].value, text);
            let rows =
                inspect_url(&format!("https://example.org:8080/p?k={encoded}&k=x+y#f")).unwrap();
            assert_eq!(rows[0].value, "https");
            assert_eq!(rows[1].value, "example.org");
            assert_eq!(rows[2].value, "8080");
            assert_eq!(rows[3].value, "/p");
            assert_eq!(
                rows[5],
                Row {
                    key: Some("k".into()),
                    ..Row::new("Query parameter", text)
                }
            );
            assert_eq!(
                rows[6],
                Row {
                    key: Some("k".into()),
                    ..Row::new("Query parameter", "x y")
                }
            );
            assert_eq!(rows[7].value, "f");
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
