use crate::{Account, Environment, build_environments};
use std::collections::HashSet;
use tear_pbt::prelude::*;

#[tear_pbt::test]
fn distinct_assignments_and_labels() {
    let cases = gens::vec(
        gens::tuple((
            gens::usize_range(0..=2),
            gens::vec(
                gens::constant_from(["read", "Admin", "admin", "Write"]),
                0..=4,
            ),
        )),
        0..=6,
    );
    property(cases, |_, rows| {
        let mut inputs: Vec<_> = rows
            .into_iter()
            .map(|(i, roles)| {
                (
                    Account {
                        account_id: i.to_string(),
                        account_name: ["Zoo", "alpha", "Alpha"][i].into(),
                        email_address: format!("{i}@example.org"),
                    },
                    roles.into_iter().map(String::from).collect::<Vec<_>>(),
                )
            })
            .collect();
        let result = build_environments(inputs.clone());
        inputs.reverse();
        assert_eq!(result, build_environments(inputs.clone()));
        let mut pairs: HashSet<_> = inputs
            .iter()
            .flat_map(|(a, roles)| roles.iter().map(|r| (&a.account_id, r)))
            .collect();
        for e in &result {
            assert!(pairs.remove(&(&e.account_id, &e.role_name)));
            let a = &inputs
                .iter()
                .find(|(a, _)| a.account_id == e.account_id)
                .unwrap()
                .0;
            assert_eq!(e.account_name, a.account_name);
            assert_eq!(e.email_address, a.email_address);
            let multi = result
                .iter()
                .filter(|other| other.account_id == e.account_id)
                .count()
                > 1;
            assert_eq!(e.multi_role, multi);
            if multi {
                assert_eq!(e.title(), format!("{} ({})", a.account_name, e.role_name));
                assert_eq!(e.subtitle(), a.account_id);
            } else {
                assert_eq!(e.title(), a.account_name);
                assert_eq!(e.subtitle(), format!("{} · {}", e.role_name, a.account_id));
            }
        }
        assert!(pairs.is_empty());
        assert!(result.is_sorted_by_key(|e| (
            e.account_name.to_lowercase(),
            &e.account_id,
            e.role_name.to_lowercase(),
            &e.role_name
        )));
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn console_fragment_round_trip() {
    let cases = (
        gens::constant_from([
            "https://example.awsapps.com/start",
            "https://org.portal.eu-west-1.app.aws",
            "https://start.us-gov-west-1.us-gov-home.awsapps.com/directory/org",
        ]),
        gens::constant_from([
            None,
            Some(("cn-north-1", "console.amazonaws.cn")),
            Some(("us-east-1", "console.aws.amazon.com")),
            Some(("us-gov-west-1", "console.amazonaws-us-gov.com")),
            Some(("us-gov-east-1", "console.amazonaws-us-gov.com")),
        ]),
        gens::vec(
            gens::constant_from(["+", "/", "=", " ", "&", "#", "雪", "é", "%", "?", "Admin"]),
            1..=12,
        ),
        gens::constant_from(["000012345678", "123456789012", "1+2&3"]),
    );
    property(cases, |_, (portal, destination, parts, id)| {
        let e = Environment {
            account_id: id.into(),
            account_name: "Test".into(),
            email_address: String::new(),
            role_name: parts.concat(),
            multi_role: false,
        };
        let link = e.console_url(portal, destination.map(|(r, _)| r));
        let query = link.strip_prefix(&format!("{portal}/#/console?")).unwrap();
        assert!(query.split('&').all(|pair| {
            pair.split_once('=')
                .unwrap()
                .1
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~%".contains(&b))
        }));
        let decoded: Vec<_> = url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect();
        let mut expected = vec![
            ("account_id".to_owned(), id.to_owned()),
            ("role_name".into(), e.role_name),
        ];
        if let Some((r, host)) = destination {
            expected.push((
                "destination".into(),
                format!("https://{r}.{host}/console/home?region={r}"),
            ));
        }
        assert_eq!(decoded, expected);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
