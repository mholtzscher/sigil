use super::template::Template;
use percent_encoding::percent_decode_str;
use tear_pbt::prelude::*;

fn substitute(text: &str, value: &str) -> String {
    Template::parse(text).unwrap().expand(&[value.into()], "")
}

#[tear_pbt::test]
fn query_substitution() {
    property(
        (
            gens::string_of(gens::char(), 0..=48),
            gens::usize_range(1..=5),
        ),
        |cx, (query, count)| {
            cx.collect(if query.is_ascii() { "ASCII" } else { "Unicode" });
            cx.collect(if count == 1 { "single" } else { "multiple" });
            let _ = Template::parse(&query);
            let _ = Template::parse(&format!("{{{query}}}"));
            let segment = substitute(r#"{argument name="x"}"#, &query);
            assert_eq!(
                substitute("before{query | raw}after", &query),
                format!("before{query}after"),
                "verbatim-raw"
            );
            assert_eq!(
                percent_decode_str(&segment).collect::<Vec<_>>(),
                query.as_bytes(),
                "query-round-trip"
            );
            let unreserved = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
            let mut bytes = segment.bytes();
            while let Some(b) = bytes.next() {
                if b == b'%' {
                    assert!(
                        (0..2).all(|_| bytes.next().is_some_and(|h| h.is_ascii_hexdigit())),
                        "valid-percent-escape"
                    );
                } else {
                    assert!(unreserved.contains(char::from(b)), "reserved-escaped");
                }
            }
            assert_eq!(
                substitute("{query}", &format!("{unreserved}{query}")),
                format!("{unreserved}{segment}"),
                "unreserved-literal"
            );
            let template = format!(
                "https://x.test/%20?q={}#end",
                vec!["{query}"; count].join("&q=")
            );
            let expected = format!(
                "https://x.test/%20?q={}#end",
                vec![segment; count].join("&q=")
            );
            assert_eq!(
                substitute(&template, &query),
                expected,
                "replace-all-preserve-template"
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(180_000))
    .check();
}
