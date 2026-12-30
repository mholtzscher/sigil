use super::*;
use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use ureq::http::Response;

const URL: &[u8] = b"https://e.co/graphql";
const UA: &[u8] = b"sigil/9.9.9";

fn inputs() -> Inputs<'static> {
    Inputs {
        method: 0,
        url: URL,
        user_agent: UA,
        auth_name: b"",
        auth_value: b"",
        payload: b"",
        timeout_units: 10,
        redirects: 0,
        cap: 64,
    }
}

fn response(status: u16, headers: &[(&str, &str)], body: Vec<u8>) -> Response<ureq::Body> {
    let mut builder = Response::builder().status(status);
    for &(name, value) in headers {
        builder = builder.header(name, value);
    }
    builder.body(ureq::Body::builder().data(body)).unwrap()
}

type Log = Rc<RefCell<Vec<Request<String>>>>;

fn header<'a>(r: &'a Request<String>, name: &str) -> Option<(&'a str, bool)> {
    r.headers()
        .get(name)
        .map(|v| (v.to_str().unwrap_or_default(), v.is_sensitive()))
}

fn recorded(
    log: &Log,
    resp: Response<ureq::Body>,
) -> impl FnOnce(Request<String>) -> Result<Response<ureq::Body>, ureq::Error> {
    let log = Rc::clone(log);
    move |request| {
        log.borrow_mut().push(request);
        Ok(resp)
    }
}

#[test]
fn get_sends_user_agent_and_no_auth() {
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let out = inputs().execute(recorded(&log, response(200, &[], b"ok".to_vec())));
    assert_eq!(
        (out.code, out.status, out.body.as_slice()),
        (OK, 200, b"ok".as_slice())
    );
    let log = log.borrow();
    assert_eq!(log.len(), 1);
    assert_eq!(
        (log[0].method().as_str(), log[0].body().as_str()),
        ("GET", "")
    );
    assert_eq!(log[0].uri().to_string(), "https://e.co/graphql");
    assert_eq!(header(&log[0], "user-agent"), Some(("sigil/9.9.9", false)));
    assert_eq!(
        (
            header(&log[0], "authorization"),
            header(&log[0], "x-amz-sso_bearer_token")
        ),
        (None, None)
    );
}

#[test]
fn get_text_sends_plain_text_get_without_auth_or_body() {
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let mut input = inputs();
    (input.method, input.url) = (2, b"https://github.com/octocat.keys");
    let out = input.execute(recorded(
        &log,
        response(200, &[], b"ssh-ed25519 AAAA\n".to_vec()),
    ));
    assert_eq!(
        (out.code, out.status, out.body.as_slice()),
        (OK, 200, b"ssh-ed25519 AAAA\n".as_slice())
    );
    let log = log.borrow();
    assert_eq!(log.len(), 1);
    assert_eq!(
        (log[0].method().as_str(), log[0].body().as_str()),
        ("GET", "")
    );
    assert_eq!(log[0].uri().to_string(), "https://github.com/octocat.keys");
    assert_eq!(header(&log[0], "accept"), Some(("text/plain", false)));
    assert_eq!(header(&log[0], "user-agent"), Some(("sigil/9.9.9", false)));
    assert_eq!(
        (
            header(&log[0], "authorization"),
            header(&log[0], "x-amz-sso_bearer_token"),
            header(&log[0], "content-type")
        ),
        (None, None, None)
    );
}

#[test]
fn post_json_sends_sensitive_authorization() {
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let mut input = inputs();
    (
        input.method,
        input.auth_name,
        input.auth_value,
        input.payload,
    ) = (1, b"authorization", b"bearer secret", br#"{"query":"x"}"#);
    let out = input.execute(recorded(&log, response(201, &[], b"{}".to_vec())));
    assert_eq!((out.code, out.status), (OK, 201));
    let log = log.borrow();
    assert_eq!(log[0].method().as_str(), "POST");
    assert_eq!(
        header(&log[0], "content-type"),
        Some(("application/json", false))
    );
    assert_eq!(log[0].body(), r#"{"query":"x"}"#);
    assert_eq!(
        header(&log[0], "authorization"),
        Some(("bearer secret", true))
    );
}

#[test]
fn sso_token_header_is_sensitive() {
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let mut input = inputs();
    (input.auth_name, input.auth_value, input.cap) = (b"x-amz-sso_bearer_token", b"token123", 8);
    assert_eq!(
        input
            .execute(recorded(&log, response(200, &[], vec![])))
            .code,
        OK
    );
    assert_eq!(
        header(&log.borrow()[0], "x-amz-sso_bearer_token"),
        Some(("token123", true))
    );
}

#[test]
fn non_2xx_is_success_with_status_and_rate_flags() {
    let out = inputs().execute(|_| {
        Ok(response(
            429,
            &[("Retry-After", "7"), ("X-RateLimit-Remaining", "0")],
            b"slow down".to_vec(),
        ))
    });
    assert_eq!(
        (out.code, out.status, out.rate, out.body.as_slice()),
        (OK, 429, 0b11, b"slow down".as_slice())
    );
    let out = inputs().execute(|_| {
        Ok(response(
            403,
            &[("x-ratelimit-remaining", "5")],
            b"no".to_vec(),
        ))
    });
    assert_eq!((out.code, out.status, out.rate), (OK, 403, 0));
}

#[test]
fn body_limit_exact_ok_and_over_is_oversize() {
    let out = Inputs { cap: 5, ..inputs() }.execute(|_| Ok(response(200, &[], vec![b'a'; 5])));
    assert_eq!((out.code, out.body.len()), (OK, 5));
    let out = Inputs { cap: 5, ..inputs() }
        .execute(|_| Ok(response(200, &[("Retry-After", "1")], vec![b'a'; 6])));
    assert_eq!((out.code, out.status, out.rate), (OVERSIZE, 200, 0b01));
    assert!(out.body.is_empty());
}

struct FailAfter(std::slice::Iter<'static, u8>);
impl io::Read for FailAfter {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.0.next() {
            Some(byte) => {
                buf[0] = *byte;
                Ok(1)
            }
            None => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "fake read failure",
            )),
        }
    }
}

#[test]
fn read_failure_keeps_status_and_rate() {
    let out = inputs().execute(|_| {
        let body = ureq::Body::builder()
            .mime_type("text/plain")
            .reader(FailAfter(b"ab".iter()));
        Ok(Response::builder()
            .status(503)
            .header("retry-after", "3")
            .body(body)
            .unwrap())
    });
    assert_eq!((out.code, out.status, out.rate), (TRANSPORT, 503, 0b01));
    assert!(out.body.is_empty());
}

#[test]
fn transport_error_has_no_status() {
    let out = inputs().execute(|_| {
        Err(ureq::Error::Io(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            "fake",
        )))
    });
    assert_eq!((out.code, out.status, out.rate), (TRANSPORT, 0, 0));
}

#[test]
fn invalid_inputs_never_reach_transport() {
    type Mut = fn(&mut Inputs);
    let cases: &[(Mut, i32)] = &[
        (|i| i.url = b"http://e.co/", INVALID),
        (|i| i.url = b"ftp://e.co/", INVALID),
        (|i| i.url = b"https://user@e.co/", INVALID),
        (|i| i.url = b"https://", INVALID),
        (|i| i.url = b"https://e.co:99999/", INVALID),
        (|i| i.url = b"https://e.co/#frag", INVALID),
        (|i| i.url = b"", INVALID),
        (|i| i.method = 5, INVALID),
        (
            |i| {
                i.method = 2;
                i.payload = b"x";
            },
            INVALID,
        ),
        (
            |i| {
                i.method = 2;
                i.redirects = 1;
            },
            INVALID,
        ),
        (
            |i| {
                i.method = 2;
                i.auth_name = b"Authorization";
                i.auth_value = b"secret";
            },
            INVALID,
        ),
        (|i| i.payload = b"{}", INVALID),
        (|i| i.method = 1, INVALID),
        (|i| i.timeout_units = 0, INVALID),
        (|i| i.timeout_units = 601, INVALID),
        (|i| i.redirects = 11, INVALID),
        (|i| i.cap = MAX_BODY + 1, INVALID),
        (|i| i.user_agent = b"", INVALID),
        (|i| i.user_agent = b"a\r\nInjected: 1", INVALID),
        (
            |i| {
                i.auth_name = b"X-Api-Key";
                i.auth_value = b"secret";
            },
            INVALID_AUTH,
        ),
        (|i| i.auth_name = b"Authorization", INVALID_AUTH),
        (|i| i.auth_value = b"secret", INVALID_AUTH),
        (
            |i| {
                i.auth_name = b"Authorization";
                i.auth_value = b"a\r\nInjected: 1";
            },
            INVALID_AUTH,
        ),
        (
            |i| {
                i.auth_name = b"Authorization";
                i.auth_value = b"secret";
                i.redirects = 1;
            },
            INVALID,
        ),
    ];
    for &(mutate, code) in cases {
        let calls = Rc::new(Cell::new(0usize));
        let mut input = inputs();
        mutate(&mut input);
        let counter = Rc::clone(&calls);
        let out = input.execute(move |_| {
            counter.set(counter.get() + 1);
            Ok(response(200, &[], vec![]))
        });
        assert_eq!(
            out.code,
            code,
            "url={:?} method={}",
            String::from_utf8_lossy(input.url),
            input.method
        );
        assert_eq!((calls.get(), out.status, out.rate), (0, 0, 0));
    }
}

/// # Safety
/// Non-null pointers must be valid for their lengths; deliberate nulls
/// (with nonzero length) are rejected before any dereference.
unsafe fn ffi(
    u: *const u8,
    n: usize,
    st: *mut u32,
    bd: *mut u8,
    bl: usize,
    ln: *mut u64,
    rt: *mut u32,
) -> i32 {
    // SAFETY: per this fn's contract; deliberate nulls are checked first.
    unsafe {
        sigil_https_request(
            0,
            u,
            n,
            UA.as_ptr(),
            UA.len(),
            b"".as_ptr(),
            0,
            b"".as_ptr(),
            0,
            b"".as_ptr(),
            0,
            10,
            0,
            st,
            bd,
            bl,
            ln,
            rt,
        )
    }
}

#[test]
fn ffi_rejects_null_and_pre_io_without_network() {
    let (mut st, mut ln, mut rt) = (77u32, 9u64, 9u32);
    let mut bd = [0u8; 16];
    let (sp, lp, rp, bp) = (
        &mut st as *mut u32,
        &mut ln as *mut u64,
        &mut rt as *mut u32,
        bd.as_mut_ptr(),
    );
    let http = b"http://e.co/";
    // SAFETY: all pointers valid for their stated lengths.
    let rc = unsafe { ffi(http.as_ptr(), http.len(), sp, bp, 16, lp, rp) };
    assert_eq!((rc, st, ln, rt), (INVALID, 0, 0, 0));
    // SAFETY: deliberate null `st`; callee checks before writing.
    let rc = unsafe {
        ffi(
            URL.as_ptr(),
            URL.len(),
            std::ptr::null_mut(),
            bp,
            16,
            lp,
            rp,
        )
    };
    assert_eq!(rc, INVALID);
    // SAFETY: deliberate null `bd` with length 16; checked before use.
    let rc = unsafe {
        ffi(
            URL.as_ptr(),
            URL.len(),
            sp,
            std::ptr::null_mut(),
            16,
            lp,
            rp,
        )
    };
    assert_eq!(rc, INVALID);
    // SAFETY: deliberate null `url` with length 3; checked before use.
    let rc = unsafe { ffi(std::ptr::null(), 3, sp, bp, 16, lp, rp) };
    assert_eq!(rc, INVALID);
}

fn favicon_inputs(method: u32) -> Inputs<'static> {
    let mut input = inputs();
    input.method = method;
    input.url = b"https://e.co/favicon.ico";
    input.timeout_units = 1000;
    input
}

#[test]
fn favicon_hard_cap_rejects_over_but_prefix_truncates() {
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let out = favicon_inputs(3).execute(recorded(&log, response(200, &[], (0..100u8).collect())));
    assert_eq!((out.code, out.status, out.body.len()), (OVERSIZE, 200, 0));
    let out = favicon_inputs(4).execute(recorded(&log, response(200, &[], (0..100u8).collect())));
    assert_eq!((out.code, out.body.len()), (OK, 64));
    assert_eq!(out.body, (0..64u8).collect::<Vec<_>>());
    let out = favicon_inputs(4).execute(recorded(&log, response(200, &[], (0..32u8).collect())));
    assert_eq!((out.code, out.body.len()), (OK, 32));
    let out = favicon_inputs(3).execute(recorded(&log, response(200, &[], (0..64u8).collect())));
    assert_eq!((out.code, out.body.len()), (OK, 64));
}

#[test]
fn favicon_refusals() {
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let mut with_auth = favicon_inputs(3);
    (with_auth.auth_name, with_auth.auth_value) = (b"Authorization", b"bearer x");
    assert_eq!(
        with_auth
            .execute(recorded(&log, response(200, &[], vec![1])))
            .code,
        INVALID
    );
    let mut redirected = favicon_inputs(4);
    redirected.redirects = 1;
    assert_eq!(
        redirected
            .execute(recorded(&log, response(200, &[], vec![1])))
            .code,
        INVALID
    );
    let mut with_payload = favicon_inputs(3);
    with_payload.payload = b"x";
    assert_eq!(
        with_payload
            .execute(recorded(&log, response(200, &[], vec![1])))
            .code,
        INVALID
    );
    for timeout_units in [0, 5001] {
        let mut timed = favicon_inputs(3);
        timed.timeout_units = timeout_units;
        assert_eq!(
            timed
                .execute(recorded(&log, response(200, &[], vec![1])))
                .code,
            INVALID
        );
    }
    let mut plain = favicon_inputs(3);
    plain.url = b"http://e.co/favicon.ico";
    assert_eq!(
        plain
            .execute(recorded(&log, response(200, &[], vec![1])))
            .code,
        INVALID
    );
    let mut longest = favicon_inputs(3);
    longest.timeout_units = 5000;
    assert_eq!(
        longest
            .execute(recorded(&log, response(200, &[], vec![1])))
            .code,
        OK
    );
}
