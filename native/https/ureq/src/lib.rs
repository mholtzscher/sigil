//! Thin HTTPS-only transport for Blood over `ureq` + rustls.
//!
//! Codes: `0` success (any HTTP status, body within caller's buffer),
//! `1` invalid request, `2` invalid auth, `3` transport, `4` oversize.
//! `status`/`rate` (bit0 Retry-After present, bit1 remaining=`0`) are set
//! before the body read, so they survive read failures; on non-zero codes
//! `len` is `0` and the body buffer is untouched. Auth: only
//! `Authorization` or `x-amz-sso_bearer_token` (sensitive), never with
//! redirects. Method `2` is a public plain-text GET: no auth, no
//! payload, no redirects, and a fixed `Accept: text/plain` header.
//!
//! Timeout units by method: methods 0-2 take the timeout in seconds
//! (1..=600); methods 3-4 take milliseconds (1..=5000). Method `3` is
//! an unauthenticated favicon GET with a hard byte cap (oversize is
//! code 4); method `4` is the same GET truncating the body at the
//! cap. Both refuse auth, payload and redirects, share one agent,
//! and apply the timeout per request. Methods `5` (update feed)
//! and `6` (artifact) are unauthenticated GETs in seconds with at
//! most 5 redirects and a 30 s connect timeout; only method 5
//! sends `If-None-Match` (bounded, sanitized) and captures `ETag`,
//! and it skips the body entirely on 304/404.

use std::io::Read as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use ureq::http::{HeaderValue, Request, Response, Uri};

const MAX_BODY: usize = 25 * 1024 * 1024;
const MAX_TIMEOUT_SECS: u64 = 600;
const MAX_REDIRECTS: u32 = 10;
const FAVICON_LIMIT: usize = 256 * 1024;
const FEED_LIMIT: usize = 1024 * 1024;
const ARTIFACT_LIMIT: usize = 256 * 1024 * 1024;
const ETAG_MAX: usize = 8192;
const MAX_TIMEOUT_MS: u64 = 5000;
const OK: i32 = 0;
const INVALID: i32 = 1;
const INVALID_AUTH: i32 = 2;
const TRANSPORT: i32 = 3;
const OVERSIZE: i32 = 4;

#[derive(Clone, Copy)]
struct Inputs<'a> {
    method: u32,
    url: &'a [u8],
    user_agent: &'a [u8],
    auth_name: &'a [u8],
    auth_value: &'a [u8],
    payload: &'a [u8],
    // Timeout in seconds (methods 0-2) or milliseconds (methods 3-4).
    timeout_units: u64,
    redirects: u32,
    cap: usize,
}

struct Outcome {
    code: i32,
    status: u32,
    rate: u32,
    body: Vec<u8>,
    etag: Vec<u8>,
}

impl Outcome {
    fn fail(code: i32) -> Self {
        Self {
            code,
            status: 0,
            rate: 0,
            body: Vec::new(),
            etag: Vec::new(),
        }
    }
}

fn parse_auth(name_b: &[u8], value_b: &[u8]) -> Result<Option<(&'static str, HeaderValue)>, i32> {
    let name = std::str::from_utf8(name_b).map_err(|_| INVALID_AUTH)?;
    let value = std::str::from_utf8(value_b).map_err(|_| INVALID_AUTH)?;
    if name.is_empty() && value.is_empty() {
        return Ok(None);
    }
    if name.is_empty() || value.is_empty() {
        return Err(INVALID_AUTH);
    }
    let canonical = if name.eq_ignore_ascii_case("authorization") {
        "Authorization"
    } else if name.eq_ignore_ascii_case("x-amz-sso_bearer_token") {
        "x-amz-sso_bearer_token"
    } else {
        return Err(INVALID_AUTH);
    };
    let mut value = HeaderValue::from_str(value).map_err(|_| INVALID_AUTH)?;
    value.set_sensitive(true);
    Ok(Some((canonical, value)))
}

impl Inputs<'_> {
    fn prepare(self) -> Result<Request<String>, i32> {
        let timeout_ok = if matches!(self.method, 3 | 4) {
            (1..=MAX_TIMEOUT_MS).contains(&self.timeout_units)
        } else {
            (1..=MAX_TIMEOUT_SECS).contains(&self.timeout_units)
        };
        let cap_ok = match self.method {
            5 => self.cap <= FEED_LIMIT,
            6 => self.cap <= ARTIFACT_LIMIT,
            _ => self.cap <= MAX_BODY,
        };
        if !cap_ok || !timeout_ok || self.redirects > MAX_REDIRECTS {
            return Err(INVALID);
        }
        let payload_text = match self.method {
            0 | 2 | 3 | 4 | 5 | 6 if self.payload.is_empty() => "",
            1 => {
                let text = std::str::from_utf8(self.payload).map_err(|_| INVALID)?;
                if text.is_empty() {
                    return Err(INVALID);
                }
                text
            }
            _ => return Err(INVALID),
        };
        let url = std::str::from_utf8(self.url).map_err(|_| INVALID)?;
        let uri: Uri = url.parse().map_err(|_| INVALID)?;
        let authority = uri.authority().ok_or(INVALID)?;
        let authority_str = authority.as_str();
        // Uri accepts out-of-range port text; Authority::port is then None.
        let has_port = match authority_str.strip_prefix('[').and_then(|s| s.find(']')) {
            Some(end) => authority_str[end + 2..].starts_with(':'),
            None => !authority_str.starts_with('[') && authority_str.contains(':'),
        };
        if !uri
            .scheme_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("https"))
            || url.contains('#')
            || authority_str.contains('@')
            || authority.host().is_empty()
            || (has_port && authority.port().is_none())
        {
            return Err(INVALID);
        }
        let ua_text = std::str::from_utf8(self.user_agent).map_err(|_| INVALID)?;
        if ua_text.is_empty() {
            return Err(INVALID);
        }
        let user_agent = HeaderValue::from_str(ua_text).map_err(|_| INVALID)?;
        // Methods 5-6 are unauthenticated: `auth_value` carries the
        // feed's If-None-Match tag (method 5 only), never credentials.
        let auth = if matches!(self.method, 5 | 6) {
            if !self.auth_name.is_empty() || (self.method == 6 && !self.auth_value.is_empty()) {
                return Err(INVALID);
            }
            None
        } else {
            parse_auth(self.auth_name, self.auth_value)?
        };
        let etag = if self.method == 5 && !self.auth_value.is_empty() {
            if self.auth_value.len() > ETAG_MAX {
                return Err(INVALID);
            }
            let text = std::str::from_utf8(self.auth_value).map_err(|_| INVALID)?;
            Some(HeaderValue::from_str(text).map_err(|_| INVALID)?)
        } else {
            None
        };
        if auth.is_some() && self.redirects > 0 {
            return Err(INVALID);
        }
        if matches!(self.method, 2..=4) && (auth.is_some() || self.redirects != 0) {
            return Err(INVALID);
        }
        if matches!(self.method, 5 | 6) && self.redirects > 5 {
            return Err(INVALID);
        }
        let mut builder = if self.method == 1 {
            Request::post(uri)
        } else {
            Request::get(uri)
        }
        .header("User-Agent", user_agent);
        if self.method == 2 {
            builder = builder.header("Accept", "text/plain");
        }
        if let Some(tag) = etag {
            builder = builder.header("If-None-Match", tag);
        }
        if let Some((name, value)) = auth {
            builder = builder.header(name, value);
        }
        if self.method == 1 {
            builder = builder.header("Content-Type", "application/json");
        }
        builder.body(payload_text.to_owned()).map_err(|_| INVALID)
    }

    fn execute<F>(self, send: F) -> Outcome
    where
        F: FnOnce(Request<String>) -> Result<Response<ureq::Body>, ureq::Error>,
    {
        match self.prepare() {
            Ok(request) => Self::finish_response(self.method, self.cap, send(request)),
            Err(code) => Outcome::fail(code),
        }
    }

    fn finish_response(
        method: u32,
        cap: usize,
        result: Result<Response<ureq::Body>, ureq::Error>,
    ) -> Outcome {
        let Ok(mut response) = result else {
            return Outcome::fail(TRANSPORT);
        };
        let status = u32::from(response.status().as_u16());
        let headers = response.headers();
        let etag = if method == 5 {
            headers
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .filter(|v| v.len() <= ETAG_MAX)
                .map(|v| v.as_bytes().to_vec())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let rate = u32::from(headers.contains_key("retry-after"))
            | (u32::from(
                headers
                    .get("x-ratelimit-remaining")
                    .is_some_and(|v| v == "0"),
            ) << 1);
        let (code, body) = if method == 5 && matches!(status, 304 | 404) {
            // Conditional responses carry no usable body; never let
            // an over-cap 404 body masquerade as an oversize error.
            (OK, Vec::new())
        } else if method == 4 {
            // Prefix fetch: the first cap bytes are the response.
            let mut bytes = Vec::new();
            match response
                .body_mut()
                .as_reader()
                .take(cap as u64)
                .read_to_end(&mut bytes)
            {
                Ok(_) => (OK, bytes),
                Err(_) => (TRANSPORT, Vec::new()),
            }
        } else {
            // One byte past the cap separates "exactly cap" from "over cap".
            let read = response
                .body_mut()
                .with_config()
                .limit(cap as u64 + 1)
                .read_to_vec();
            match read {
                Ok(bytes) if bytes.len() <= cap => (OK, bytes),
                Ok(_) | Err(ureq::Error::BodyExceedsLimit(_)) => (OVERSIZE, Vec::new()),
                Err(_) => (TRANSPORT, Vec::new()),
            }
        };
        Outcome {
            code,
            status,
            rate,
            body,
            etag,
        }
    }
}
static STOP_UPDATES: AtomicBool = AtomicBool::new(false);

/// Single-use process-exit signal for update methods (5/6) only:
/// sets the flag checked by `run_with_stop`. There is deliberately
/// no reset; live teardown calls this once on shutdown.
#[unsafe(no_mangle)]
pub extern "C" fn sigil_https_stop_updates() {
    STOP_UPDATES.store(true, Ordering::SeqCst);
}

/// Runs update work on an owned thread, abandoning it promptly
/// when `stop` is set (checked at least every 100 ms). The work
/// closure owns its prepared request; on shutdown the thread is
/// detached and finishes or dies with the process.
fn run_with_stop<F>(stop: &AtomicBool, work: F) -> Outcome
where
    F: FnOnce() -> Outcome + Send + 'static,
{
    if stop.load(Ordering::SeqCst) {
        return Outcome::fail(TRANSPORT);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    if std::thread::Builder::new()
        .spawn(move || {
            let _ = tx.send(work());
        })
        .is_err()
    {
        return Outcome::fail(TRANSPORT);
    }
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(outcome) => return outcome,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if stop.load(Ordering::SeqCst) {
                    return Outcome::fail(TRANSPORT);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Outcome::fail(TRANSPORT);
            }
        }
    }
}

fn update_outcome(inputs: Inputs<'_>) -> Outcome {
    let request = match inputs.prepare() {
        Ok(request) => request,
        Err(code) => return Outcome::fail(code),
    };
    let agent = agent_with(
        Some(Duration::from_secs(inputs.timeout_units)),
        inputs.redirects,
        Some(Duration::from_secs(30)),
    );
    let method = inputs.method;
    let cap = inputs.cap;
    run_with_stop(&STOP_UPDATES, move || {
        if STOP_UPDATES.load(Ordering::SeqCst) {
            return Outcome::fail(TRANSPORT);
        }
        Inputs::finish_response(method, cap, agent.run(request))
    })
}

/// # Safety
/// `ptr` must be readable for `len` bytes for the returned lifetime, or
/// null iff `len == 0`; `len` must not exceed `isize::MAX`.
unsafe fn slice_or_empty<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if ptr.is_null() || len > isize::MAX as usize {
        return None;
    }
    // SAFETY: caller contract above; null/oversize rejected before this.
    Some(unsafe { std::slice::from_raw_parts(ptr, len) })
}

/// # Safety
/// Like `slice_or_empty`, but writable and exclusively borrowed for 'a.
unsafe fn slice_mut_or_empty<'a>(ptr: *mut u8, len: usize) -> Option<&'a mut [u8]> {
    if len == 0 {
        return Some(&mut []);
    }
    if ptr.is_null() || len > isize::MAX as usize {
        return None;
    }
    // SAFETY: caller contract above; null/oversize rejected before this.
    Some(unsafe { std::slice::from_raw_parts_mut(ptr, len) })
}

/// Agent settings shared by every method; callers supply only the
/// timeout and redirect policy.
fn agent_with(timeout: Option<Duration>, redirects: u32, connect: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(timeout)
        .timeout_connect(connect)
        .https_only(true)
        .http_status_as_error(false)
        .max_redirects(redirects)
        .max_redirects_will_error(false)
        .redirect_auth_headers(ureq::config::RedirectAuthHeaders::Never)
        .build()
        .new_agent()
}

/// The one agent behind favicon methods 3-4: no redirects, no auth
/// headers on redirect, and no global timeout (each request carries
/// its own millisecond budget via `configure()`).
fn favicon_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| agent_with(None, 0, None))
}

/// One HTTPS request; see crate docs for codes and outputs.
///
/// # Safety
/// Each input pointer must be valid for reads of its length for the call,
/// or null when its length is 0 (lengths ≤ `isize::MAX`). `body` and
/// `etag` must be writable for `body_len` and `etag_cap` bytes respectively
/// (or null when empty); `status`, `len`, `rate` and `etag_len` must each
/// be aligned and writable for one value. Outputs must not alias each
/// other or any input. The Blood caller supplies exclusive output borrows.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn sigil_https_request(
    method: u32,
    url: *const u8,
    url_len: usize,
    user_agent: *const u8,
    user_agent_len: usize,
    auth_name: *const u8,
    auth_name_len: usize,
    auth_value: *const u8,
    auth_value_len: usize,
    payload: *const u8,
    payload_len: usize,
    timeout_units: u64,
    redirects: u32,
    status: *mut u32,
    body: *mut u8,
    body_len: usize,
    len: *mut u64,
    rate: *mut u32,
    etag: *mut u8,
    etag_cap: usize,
    etag_len: *mut u64,
) -> i32 {
    let run = || -> i32 {
        // SAFETY: Blood caller upholds this fn's contract.
        unsafe {
            if status.is_null() || len.is_null() || rate.is_null() || etag_len.is_null() {
                return INVALID;
            }
            *status = 0;
            *len = 0;
            *rate = 0;
            *etag_len = 0;
            let (
                Some(url),
                Some(user_agent),
                Some(auth_name),
                Some(auth_value),
                Some(payload),
                Some(body_out),
                Some(etag_out),
            ) = (
                slice_or_empty(url, url_len),
                slice_or_empty(user_agent, user_agent_len),
                slice_or_empty(auth_name, auth_name_len),
                slice_or_empty(auth_value, auth_value_len),
                slice_or_empty(payload, payload_len),
                slice_mut_or_empty(body, body_len),
                slice_mut_or_empty(etag, etag_cap),
            )
            else {
                return INVALID;
            };
            let inputs = Inputs {
                method,
                url,
                user_agent,
                auth_name,
                auth_value,
                payload,
                timeout_units,
                redirects,
                cap: if matches!(method, 3 | 4) {
                    body_out.len().min(FAVICON_LIMIT)
                } else if method == 5 {
                    body_out.len().min(FEED_LIMIT)
                } else {
                    body_out.len()
                },
            };
            let outcome = if matches!(inputs.method, 3 | 4) {
                let agent = favicon_agent();
                let timeout_ms = inputs.timeout_units;
                inputs.execute(move |request| {
                    use ureq::RequestExt as _;
                    request
                        .with_agent(agent)
                        .configure()
                        .timeout_global(Some(Duration::from_millis(timeout_ms)))
                        .run()
                })
            } else if matches!(inputs.method, 5 | 6) {
                update_outcome(inputs)
            } else {
                let agent = agent_with(
                    Some(Duration::from_secs(inputs.timeout_units)),
                    inputs.redirects,
                    None,
                );
                inputs.execute(|request| agent.run(request))
            };
            *status = outcome.status;
            *rate = outcome.rate;
            let etag_copied = outcome.etag.len().min(etag_out.len());
            etag_out[..etag_copied].copy_from_slice(&outcome.etag[..etag_copied]);
            *etag_len = outcome.etag.len() as u64;
            if outcome.code == OK {
                body_out[..outcome.body.len()].copy_from_slice(&outcome.body);
                *len = outcome.body.len() as u64;
            }
            outcome.code
        }
    };
    catch_unwind(AssertUnwindSafe(run)).unwrap_or(TRANSPORT)
}

#[cfg(test)]
mod tests;
