use crate::{
    Account, AccountPage, AwsSso, ClientRegistration, DeviceAuth, Error, Provider, RolePage,
    TokenPoll,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
};

const REGION: &str = "us-east-1";
const SECRET: &str = "private-client-secret";
const TOKEN: &str = "private-access-token";
const START: &str = "https://example.awsapps.com/start";

fn redacted(text: &str) {
    assert!(!text.contains(SECRET));
    assert!(!text.contains(TOKEN));
}

fn exchange<T>(
    status: u16,
    response: &str,
    request: &str,
    expected: Option<Value>,
    call: impl FnOnce(AwsSso) -> T,
) -> T {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let aws = AwsSso::with_endpoints(&base, &base);
    let location = if status == 302 {
        format!("Location: {base}/redirected\r\n")
    } else {
        String::new()
    };
    let reply = format!(
        "HTTP/1.1 {status} Fixture\r\n{location}Connection: close\r\nContent-Length: {}\r\n\r\n{response}",
        response.len()
    );
    let server = thread::spawn(move || {
        let timeout = std::time::Duration::from_secs(5);
        let deadline = std::time::Instant::now() + timeout;
        listener.set_nonblocking(true).unwrap();
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    thread::sleep(std::time::Duration::from_millis(1))
                }
                Err(e) => panic!("fixture accept failed: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(timeout)).unwrap();
        socket.set_write_timeout(Some(timeout)).unwrap();
        drop(listener);
        let mut reader = BufReader::new(&socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut headers).unwrap(), 0);
        }
        let size = headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
            .map_or(0, |(_, n)| n.trim().parse().unwrap());
        let mut body = vec![0; size];
        reader.read_exact(&mut body).unwrap();
        socket.write_all(reply.as_bytes()).unwrap();
        (headers, body)
    });
    let result = call(aws);
    let (headers, body) = server.join().unwrap();
    assert_eq!(
        headers.lines().next().unwrap(),
        format!("{request} HTTP/1.1")
    );
    let headers = headers.to_ascii_lowercase();
    if let Some(expected) = expected {
        assert!(
            headers
                .lines()
                .any(|line| line == "content-type: application/json")
        );
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
    } else {
        assert!(
            headers
                .lines()
                .any(|line| line == format!("x-amz-sso_bearer_token: {TOKEN}"))
        );
        assert!(body.is_empty());
    }
    result
}

#[test]
fn register_and_authorize() {
    let reg = exchange(
        200,
        &json!({"clientId":"id","clientSecret":SECRET}).to_string(),
        "POST /client/register",
        Some(json!({"clientName":"Sigil","clientType":"public","scopes":["sso:account:access"]})),
        |aws| aws.register_client(REGION),
    )
    .unwrap();
    redacted(&format!("{reg:?}"));
    assert_eq!(reg.client_id, "id");
    assert_eq!(reg.client_secret, SECRET);
    let mut response = json!({"deviceCode":"device-marker","userCode":"123","verificationUri":"https://example.org","verificationUriComplete":"https://example.org/?code=123","expiresIn":600,"interval":7});
    for (interval, expected) in [(json!(7), 7), (Value::Null, 5)] {
        response["interval"] = interval;
        let auth = exchange(
            200,
            &response.to_string(),
            "POST /device_authorization",
            Some(json!({"clientId":"id","clientSecret":SECRET,"startUrl":START})),
            |aws| aws.start_device_authorization(REGION, &reg, START),
        )
        .unwrap();
        let debug = format!("{auth:?}");
        assert!(!debug.contains(&auth.device_code));
        assert!(!debug.contains(&auth.user_code));
        assert!(!debug.contains(&auth.verification_uri_complete));
        assert_eq!(debug.matches("[redacted]").count(), 3);
        assert_eq!(
            auth,
            DeviceAuth {
                device_code: "device-marker".into(),
                user_code: "123".into(),
                verification_uri: "https://example.org".into(),
                verification_uri_complete: "https://example.org/?code=123".into(),
                expires_in_secs: 600,
                interval_secs: expected
            }
        );
    }
}

fn poll(status: u16, response: &str) -> Result<TokenPoll, Error> {
    let reg = ClientRegistration {
        client_id: "id".into(),
        client_secret: SECRET.into(),
    };
    let result = exchange(
        status,
        response,
        "POST /token",
        Some(
            json!({"clientId":"id","clientSecret":SECRET,"deviceCode":"device","grantType":"urn:ietf:params:oauth:grant-type:device_code"}),
        ),
        |aws| aws.poll_token(REGION, &reg, "device"),
    );
    redacted(&format!("{result:?}"));
    if let Err(e) = &result {
        redacted(&e.message());
    }
    result
}

#[test]
fn token_responses() {
    assert_eq!(
        poll(200, &json!({"accessToken":TOKEN}).to_string()),
        Ok(TokenPoll::Ready {
            access_token: TOKEN.into()
        })
    );
    for (field, code, expected) in [
        ("error", "authorization_pending", Ok(TokenPoll::Pending)),
        ("error", "slow_down", Ok(TokenPoll::SlowDown)),
        ("error", "access_denied", Err(Error::AccessDenied)),
        ("error", "expired_token", Err(Error::ExpiredToken)),
        ("__type", "aws#SlowDownException", Ok(TokenPoll::SlowDown)),
        (
            "__type",
            "AuthorizationPendingException",
            Ok(TokenPoll::Pending),
        ),
    ] {
        assert_eq!(
            poll(400, &json!({(field):code,"message":SECRET}).to_string()),
            expected,
            "{code}"
        );
    }
    for (status, error) in [
        (429, Error::RateLimited),
        (500, Error::Http(500)),
        (302, Error::Http(302)),
    ] {
        assert_eq!(poll(status, TOKEN), Err(error));
    }
    assert!(matches!(poll(200, SECRET), Err(Error::Decode(_))));
}

#[test]
fn portal_pages_and_errors() {
    let accounts = |status, body: &str| {
        exchange(
            status,
            body,
            "GET /assignment/accounts?max_result=100&next_token=a%2Bb%2F%3D",
            None,
            |aws| aws.list_accounts(REGION, TOKEN, Some("a+b/=")),
        )
    };
    let roles = |status, body: &str| {
        exchange(
            status,
            body,
            "GET /assignment/roles?account_id=1%262%20%23&max_result=100&next_token=a%2Bb%2F%3D",
            None,
            |aws| aws.list_account_roles(REGION, TOKEN, "1&2 #", Some("a+b/=")),
        )
    };
    let response = json!({"accountList":[{"accountId":"1","accountName":"Test","emailAddress":"a@example.org"}],"nextToken":"next"});
    assert_eq!(
        accounts(200, &response.to_string()).unwrap(),
        AccountPage {
            accounts: vec![Account {
                account_id: "1".into(),
                account_name: "Test".into(),
                email_address: "a@example.org".into()
            }],
            next_token: Some("next".into())
        }
    );
    let response = json!({"roleList":[{"roleName":"Ops"}],"nextToken":"more"});
    assert_eq!(
        roles(200, &response.to_string()).unwrap(),
        RolePage {
            role_names: vec!["Ops".into()],
            next_token: Some("more".into())
        }
    );
    for (status, expected) in [(401, Error::Unauthorized), (429, Error::RateLimited)] {
        for err in [
            accounts(status, TOKEN).unwrap_err(),
            roles(status, TOKEN).unwrap_err(),
        ] {
            assert_eq!(err, expected);
            redacted(&format!("{err:?} {}", err.message()));
        }
    }
}

use tear_pbt::prelude::*;
use ureq::http::{Request, Response};

fn fixture(
    status: u16,
    body: String,
    check: impl Fn(&Request<String>) + Send + Sync + 'static,
) -> AwsSso {
    AwsSso::with_send(Box::new(move |request| {
        check(&request);
        Ok(Response::builder()
            .status(status)
            .body(ureq::Body::builder().data(body.clone()))
            .unwrap())
    }))
}

fn checked<T: std::fmt::Debug>(result: Result<T, Error>) -> Result<T, Error> {
    let debug = format!("{result:?}");
    redacted(&debug);
    for marker in ["private-device", "private-user", "private-complete"] {
        assert!(!debug.contains(marker));
    }
    if let Err(e) = &result {
        redacted(&e.message());
    }
    result
}

fn corrupt(v: &mut Value, key: &str, kind: &str) {
    match kind {
        "missing" => {
            v.as_object_mut().unwrap().remove(key);
        }
        "null" => v[key] = Value::Null,
        "wrong" => v[key] = json!(false),
        _ => unreachable!(),
    }
}

#[tear_pbt::test]
fn oidc_fields() {
    let cases = (
        gens::constant_from(["clientId", "clientSecret"]),
        gens::constant_from([
            "deviceCode",
            "userCode",
            "verificationUri",
            "verificationUriComplete",
            "expiresIn",
        ]),
        gens::constant_from(["missing", "null", "wrong"]),
        gens::constant_from(["missing", "null", "integer", "negative", "string"]),
        gens::u8_range(0..=9),
    );
    property(cases, |_, (client_key, device_key, kind, interval, n)| {
        let id = format!("client-{n}");
        let mut reg = json!({"clientId":id,"clientSecret":SECRET});
        let register =
            |v: &Value| checked(fixture(200, v.to_string(), |_| {}).register_client(REGION));
        let client = register(&reg).unwrap();
        assert_eq!(client.client_id, id);
        assert_eq!(client.client_secret, SECRET);
        corrupt(&mut reg, client_key, kind);
        assert!(matches!(register(&reg), Err(Error::Decode(_))));
        let expected = DeviceAuth {
            device_code: format!("private-device-{n}"),
            user_code: format!("private-user-{n}"),
            verification_uri: format!("https://example.org/{n}"),
            verification_uri_complete: format!("https://example.org/?private-complete={n}"),
            expires_in_secs: 600 + u64::from(n),
            interval_secs: if interval == "integer" { n.into() } else { 5 },
        };
        let mut body = json!({
            "deviceCode": expected.device_code,
            "userCode": expected.user_code,
            "verificationUri": expected.verification_uri,
            "verificationUriComplete": expected.verification_uri_complete,
            "expiresIn": expected.expires_in_secs
        });
        let authorize = |v: &Value| {
            checked(
                fixture(200, v.to_string(), |_| {})
                    .start_device_authorization(REGION, &client, START),
            )
        };
        let mut invalid = body.clone();
        corrupt(&mut invalid, device_key, kind);
        assert!(matches!(authorize(&invalid), Err(Error::Decode(_))));
        match interval {
            "missing" => {}
            "null" => body["interval"] = Value::Null,
            "integer" => body["interval"] = json!(n),
            "negative" => body["interval"] = json!(-1),
            "string" => body["interval"] = json!("5"),
            _ => unreachable!(),
        }
        if matches!(interval, "negative" | "string") {
            assert!(matches!(authorize(&body), Err(Error::Decode(_))));
        } else {
            assert_eq!(authorize(&body), Ok(expected));
        }
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

const HTTP_ERRORS: [(u16, Error); 6] = [
    (302, Error::Http(302)),
    (401, Error::Unauthorized),
    (403, Error::AccessDenied),
    (429, Error::RateLimited),
    (500, Error::Http(500)),
    (503, Error::Http(503)),
];

#[tear_pbt::test]
fn oidc_poll_mapping() {
    let cases = (
        gens::u8_range(0..=6),
        gens::constant_from(["error", "__type"]),
        gens::bool(),
        gens::bool(),
        gens::u8_range(0..=5),
    );
    property(cases, |_, (index, key, prefix, exception, http)| {
        let poll = |status, body| {
            let aws = fixture(status, body, |req| {
                assert_eq!(req.method(), "POST");
                assert_eq!(req.uri(), "https://oidc.us-east-1.amazonaws.com/token");
                assert_eq!(req.headers()["content-type"], "application/json");
                assert_eq!(
                    serde_json::from_str::<Value>(req.body()).unwrap(),
                    json!({
                        "clientId": "id", "clientSecret": SECRET, "deviceCode": "private-device",
                        "grantType": "urn:ietf:params:oauth:grant-type:device_code"
                    })
                );
            });
            let client = ClientRegistration {
                client_id: "id".into(),
                client_secret: SECRET.into(),
            };
            checked(aws.poll_token(REGION, &client, "private-device"))
        };
        let (code, alias, expected) = [
            (
                "authorization_pending",
                "AuthorizationPendingException",
                Ok(TokenPoll::Pending),
            ),
            ("slow_down", "SlowDownException", Ok(TokenPoll::SlowDown)),
            (
                "access_denied",
                "AccessDeniedException",
                Err(Error::AccessDenied),
            ),
            (
                "expired_token",
                "ExpiredTokenException",
                Err(Error::ExpiredToken),
            ),
            (
                "invalid_client",
                "InvalidClientException",
                Err(Error::Unauthorized),
            ),
            (
                "unauthorized_client",
                "UnauthorizedException",
                Err(Error::Unauthorized),
            ),
            ("unknown", "UnknownException", Err(Error::Http(400))),
        ][usize::from(index)]
        .clone();
        let name = if exception { alias } else { code };
        let value = if prefix {
            format!("aws#{name}")
        } else {
            name.into()
        };
        let body = json!({(key):value,"message":SECRET,"extra":TOKEN}).to_string();
        assert_eq!(poll(400, body.clone()), expected);
        let (status, error) = HTTP_ERRORS[usize::from(http)].clone();
        let raw = format!("{SECRET} {TOKEN}");
        assert_eq!(
            poll(status, if prefix { body } else { raw.clone() }),
            Err(error)
        );
        assert!(matches!(poll(400, raw.clone()), Err(Error::Decode(_))));
        for bad in [
            raw,
            json!({"extra":TOKEN}).to_string(),
            json!({"accessToken":""}).to_string(),
        ] {
            assert!(matches!(poll(200, bad), Err(Error::Decode(_))));
        }
        assert_eq!(
            poll(200, json!({"accessToken":TOKEN}).to_string()),
            Ok(TokenPoll::Ready {
                access_token: TOKEN.into()
            })
        );
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn portal_decoding() {
    let row = gens::tuple((
        gens::u8_range(0..=3),
        gens::constant_from(["missing", "null", "present"]),
    ));
    let cases = (
        gens::vec(row, 0..=4),
        gens::constant_from(["missing", "null", "empty", "more"]),
        gens::constant_from(["missing", "null", "wrong"]),
        gens::constant_from(["accountId", "accountName"]),
        gens::u8_range(0..=5),
        gens::bool(),
    );
    property(cases, |_, (rows, next, kind, field, http, paged)| {
        let mut accounts = vec![];
        let mut role_names = vec![];
        let mut body = json!({"accountList":[],"roleList":[],"extra":TOKEN});
        for (id, email) in rows {
            let name = format!("account-{id}");
            let role = format!("role-{id}");
            let address = format!("{id}@example.org");
            let mut item = json!({"accountId":id.to_string(),"accountName":name,"extra":SECRET});
            if email == "present" {
                item["emailAddress"] = json!(address);
            }
            if email == "null" {
                item["emailAddress"] = Value::Null;
            }
            body["accountList"].as_array_mut().unwrap().push(item);
            body["roleList"].as_array_mut().unwrap().push(json!({"roleName":role,"extra":SECRET}));
            accounts.push(Account {
                account_id: id.to_string(),
                account_name: name,
                email_address: if email == "present" { address } else { String::new() },
            });
            role_names.push(role);
        }
        match next {
            "missing" => {}
            "null" => body["nextToken"] = Value::Null,
            "empty" => body["nextToken"] = json!(""),
            "more" => body["nextToken"] = json!("more+/="),
            _ => unreachable!(),
        }
        let next_token = (next == "more").then(|| "more+/=".to_string());
        let pages = |status, v: &Value| {
            let portal = |path: &'static str| {
                fixture(status, v.to_string(), move |req| {
                    assert_eq!(req.method(), "GET");
                    let suffix = if paged { "&next_token=a%2Bb%2F%3D" } else { "" };
                    assert_eq!(req.uri().to_string(), format!("https://portal.sso.us-east-1.amazonaws.com/assignment/{path}max_result=100{suffix}"));
                    let auth = &req.headers()["x-amz-sso_bearer_token"];
                    assert_eq!(auth, TOKEN);
                    assert!(auth.is_sensitive());
                })
            };
            let cursor = paged.then_some("a+b/=");
            (
                checked(portal("accounts?").list_accounts(REGION, TOKEN, cursor)),
                checked(portal("roles?account_id=1%262%20%23&").list_account_roles(REGION, TOKEN, "1&2 #", cursor)),
            )
        };
        assert_eq!(pages(200, &body), (Ok(AccountPage { accounts, next_token: next_token.clone() }), Ok(RolePage { role_names, next_token })));
        let (status, error) = HTTP_ERRORS[usize::from(http)].clone();
        assert_eq!(pages(status, &body), (Err(error.clone()), Err(error)));
        let malformed = |v: &Value| assert!(matches!(pages(200, v), (Err(Error::Decode(_)), Err(Error::Decode(_)))));
        let mut invalid = body.clone();
        corrupt(&mut invalid, "accountList", kind);
        corrupt(&mut invalid, "roleList", kind);
        malformed(&invalid);
        let mut account = json!({"accountId":"1","accountName":"test"});
        let mut role = json!({"roleName":"test"});
        corrupt(&mut account, field, kind);
        corrupt(&mut role, "roleName", kind);
        malformed(&json!({"accountList":[account],"roleList":[role]}));
        body["nextToken"] = json!(123);
        malformed(&body);
    })
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}

#[tear_pbt::test]
fn region_partition_endpoints_and_size_limit() {
    const LIMIT: usize = 8 * 1024 * 1024;
    let regions = gens::constant_from([
        ("us-east-1", "amazonaws.com"),
        ("eu-west-2", "amazonaws.com"),
        ("us-gov-west-1", "amazonaws.com"),
        ("us-gov-east-1", "amazonaws.com"),
        ("cn-north-1", "amazonaws.com.cn"),
        ("cn-northwest-1", "amazonaws.com.cn"),
    ]);
    property(
        (regions, gens::u8_range(0..=15), gens::u8_range(1..=64)),
        |_, ((region, suffix), size, extra)| {
            let mut body = json!({"clientId":"id","clientSecret":SECRET}).to_string();
            let len = match size {
                0 => LIMIT,
                1 => LIMIT + 1,
                2 => LIMIT + usize::from(extra),
                _ => body.len(),
            };
            body.push_str(&" ".repeat(len - body.len()));
            let oidc = fixture(200, body, move |req| {
                assert_eq!(
                    req.uri().to_string(),
                    format!("https://oidc.{region}.{suffix}/client/register")
                );
            });
            let result = checked(oidc.register_client(region));
            if len > LIMIT {
                assert!(matches!(result, Err(Error::Decode(_))));
            } else {
                let client = result.unwrap();
                assert_eq!(client.client_id, "id");
                assert_eq!(client.client_secret, SECRET);
            }
            let portal = fixture(200, json!({"accountList":[]}).to_string(), move |req| {
                assert_eq!(
                    req.uri().to_string(),
                    format!(
                        "https://portal.sso.{region}.{suffix}/assignment/accounts?max_result=100"
                    )
                );
            });
            assert!(
                checked(portal.list_accounts(region, TOKEN, None))
                    .unwrap()
                    .accounts
                    .is_empty()
            );
        },
    )
    .slow_case_ms(Some(10_000))
    .total_generation_timeout_ms(Some(120_000))
    .check();
}
