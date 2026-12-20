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
