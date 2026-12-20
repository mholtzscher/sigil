use super::run;
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn json_actions() {
    let token = gens::constant_from([
        "1.20E+005",
        "-0",
        "1e9999",
        "12345678901234567890123456789",
        r#""\u0061 \/ \" ,:]""#,
        "true",
        "false",
        "null",
        "[]",
        "{}",
    ]);
    property(
        (token, gens::bytes().max_len(32), gens::u8_range(0..=5)),
        |_, (value, bytes, lines)| {
            let text = String::from_utf8_lossy(&bytes);
            let quoted = serde_json::to_string(&text).unwrap();
            let labels = [
                "Formatted JSON · 2 spaces",
                "Minified JSON",
                "Formatted JSON · 4 spaces",
                "Formatted JSON · tabs",
                "Sorted keys",
                "Stringified JSON",
            ];
            let doc = serde_json::json!({"x":[text,lines]});
            let scalar = run(&quoted).unwrap();
            assert_eq!(scalar.len(), 2);
            assert_eq!(scalar[0].label, "Unstringified text");
            assert_eq!(scalar[0].value, text);
            assert_eq!(scalar[1], super::Row::json("Minified JSON", quoted));
            for literal in ["null", "true", "false", "-1.20E+005"] {
                assert_eq!(
                    run(&format!("\n{literal} ")).unwrap(),
                    [super::Row::json("Minified JSON", literal)]
                );
            }
            let ordered = run(&doc.to_string()).unwrap();
            assert!(
                ordered
                    .iter()
                    .map(|row| row.label)
                    .eq(labels.into_iter().filter(|label| *label != "Sorted keys"))
            );
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&ordered[1].value).unwrap(),
                doc
            );
            assert_eq!(
                serde_json::from_str::<String>(&ordered[4].value).unwrap(),
                ordered[1].value
            );

            let compact = format!(r#"{{"z":[{{"b":{value},"\u0061":1,"a":2}}],"a":0}}"#);
            let input = format!(" \n{compact}\t");
            let rows = run(&input).unwrap();
            assert!(rows.iter().map(|row| row.label).eq(labels));
            assert!(rows.iter().all(|row| row.language == Some("json")));
            for (i, indent) in [(0, "  "), (2, "    "), (3, "\t")] {
                assert!(
                    rows[i]
                        .value
                        .starts_with(&format!("{{\n{indent}\"z\": [\n{indent}{indent}{{\n"))
                );
                assert_eq!(run(&rows[i].value).unwrap()[1].value, compact);
            }
            assert_eq!(rows[1].value, compact);
            assert_eq!(
                serde_json::from_str::<String>(&rows[5].value).unwrap(),
                compact
            );
            assert_eq!(
                run(&rows[4].value).unwrap()[1].value,
                format!(r#"{{"a":0,"z":[{{"\u0061":1,"a":2,"b":{value}}}]}}"#)
            );

            let bad = format!("{}[?]", "\n".repeat(lines.into()));
            assert!(
                run(&bad)
                    .unwrap_err()
                    .contains(&format!("line {} column 2", lines + 1))
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn bounded_nesting() {
    property(gens::u8_range(60..=68), |_, depth| {
        let depth = usize::from(depth);
        let input = format!("{}0{}", "[".repeat(depth), "]".repeat(depth));
        assert_eq!(run(&input).is_ok(), depth <= 64);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[test]
fn extreme_nesting_is_rejected() {
    let input = format!("{}0{}", "[".repeat(10000), "]".repeat(10000));
    assert!(run(&input).unwrap_err().contains("64 levels"));
}

#[tear_pbt::test]
fn raw_surrogate_keys() {
    property(gens::u16_range(0xd800..=0xdfff), |_, code| {
        let key = format!(r#""\u{code:04X}""#);
        let input = format!(r#"{{"z":0,{key}:1,{key}:2}}"#);
        let rows = run(&input).unwrap();
        assert_eq!(rows[1].value, input);
        assert_eq!(run(&rows[0].value).unwrap()[1].value, input);
        assert_eq!(
            run(&rows[4].value).unwrap()[1].value,
            format!(r#"{{{key}:1,{key}:2,"z":0}}"#)
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn oversized_alternatives() {
    property(
        (
            gens::constant_from([(1400usize, 3usize), (2400, 2), (4400, 1)]),
            gens::u16_range(0..=12),
        ),
        |_, ((count, expected), extra)| {
            // At depth 64, 1400 entries fit with two spaces; 2400 fit only
            // with tabs, and 4400 exceed the cap even with tabs.

            let input = format!(
                "{}{}0{}",
                "[".repeat(64),
                "0,".repeat(count + usize::from(extra)),
                "]".repeat(64)
            );
            let rows = run(&input).unwrap();
            assert_eq!(rows[usize::from(expected == 3)].value, input);
            assert_eq!(rows.len(), expected + 1);
            assert_eq!(rows.last().unwrap().label, "Stringified JSON");
            assert!(rows.iter().all(|row| row.value.len() <= 256 * 1024));
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
