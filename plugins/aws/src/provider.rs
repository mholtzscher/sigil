use crate::{Account, model::encode, settings::validate_region};
use serde_json::{Value, json};
use std::{fmt, time::Duration};
use ureq::http::{HeaderValue, Request};

/// Ephemeral OIDC public client registration (never serialized to disk).
#[derive(Clone)]
pub struct ClientRegistration {
    pub client_id: String,
    pub client_secret: String,
}

/// Response from `StartDeviceAuthorization`.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceAuth {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in_secs: u64,
    pub interval_secs: u64,
}

/// Outcome of one `CreateToken` poll attempt.
#[derive(Clone, PartialEq, Eq)]
pub enum TokenPoll {
    /// Approved; holds the bearer access token in memory only.
    Ready { access_token: String },
    /// `authorization_pending`: keep current poll interval.
    Pending,
    /// `slow_down`: increase poll interval by 5 seconds (RFC 8628 §3.5).
    SlowDown,
}

/// Typed provider errors mapped to user-facing messages (never containing tokens/secrets).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    AccessDenied,
    ExpiredToken,
    Unauthorized,
    RateLimited,
    Http(u16),
    Network(String),
    CacheWrite,
    Decode(String),
}

pub trait Provider: Send + Sync + 'static {
    fn register_client(&self, region: &str) -> Result<ClientRegistration, Error>;
    fn start_device_authorization(
        &self,
        region: &str,
        client: &ClientRegistration,
        start_url: &str,
    ) -> Result<DeviceAuth, Error>;
    fn poll_token(
        &self,
        region: &str,
        client: &ClientRegistration,
        device_code: &str,
    ) -> Result<TokenPoll, Error>;
    fn list_accounts(
        &self,
        region: &str,
        access_token: &str,
        next_token: Option<&str>,
    ) -> Result<AccountPage, Error>;
    fn list_account_roles(
        &self,
        region: &str,
        access_token: &str,
        account_id: &str,
        next_token: Option<&str>,
    ) -> Result<RolePage, Error>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct AccountPage {
    pub accounts: Vec<Account>,
    pub next_token: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RolePage {
    pub role_names: Vec<String>,
    pub next_token: Option<String>,
}

impl fmt::Debug for DeviceAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceAuth")
            .field("device_code", &"[redacted]")
            .field("user_code", &"[redacted]")
            .field("verification_uri", &self.verification_uri)
            .field("verification_uri_complete", &"[redacted]")
            .field("expires_in_secs", &self.expires_in_secs)
            .field("interval_secs", &self.interval_secs)
            .finish()
    }
}
impl fmt::Debug for ClientRegistration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientRegistration")
            .field("client_id", &self.client_id)
            .field("client_secret", &"[redacted]")
            .finish()
    }
}
impl fmt::Debug for TokenPoll {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ready { .. } => "Ready { access_token: [redacted] }",
            Self::Pending => "Pending",
            Self::SlowDown => "SlowDown",
        })
    }
}
impl Error {
    pub fn message(&self) -> String {
        match self {
            Self::AccessDenied => "AWS access denied",
            Self::ExpiredToken => "AWS sign-in expired. Try again.",
            Self::Unauthorized => "Sign in to AWS again.",
            Self::RateLimited => "Too many AWS requests. Try again later.",
            Self::Http(code) => return format!("AWS request failed (HTTP {code})"),
            Self::Network(_) => "Could not connect to AWS.",
            Self::CacheWrite => "Couldn't save AWS cache.",
            Self::Decode(_) => "Unexpected response from AWS.",
        }
        .into()
    }
}

type SendRequest =
    dyn Fn(Request<String>) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> + Send + Sync;

pub struct AwsSso {
    send: Box<SendRequest>,
    endpoints: Option<(String, String)>,
}

impl Default for AwsSso {
    fn default() -> Self {
        Self::new()
    }
}

fn decode() -> Error {
    Error::Decode("Invalid AWS response".into())
}
fn text(value: &Value, key: &str) -> Result<String, Error> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(decode)
}
fn next(value: &Value) -> Result<Option<String>, Error> {
    match &value["nextToken"] {
        Value::Null => Ok(None),
        Value::String(s) => Ok((!s.is_empty()).then(|| s.clone())),
        _ => Err(decode()),
    }
}

impl AwsSso {
    pub fn new() -> Self {
        Self::build(None)
    }
    #[cfg(test)]
    pub fn with_endpoints(oidc_base: impl Into<String>, portal_base: impl Into<String>) -> Self {
        Self::build(Some((oidc_base.into(), portal_base.into())))
    }
    fn build(endpoints: Option<(String, String)>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .https_only(endpoints.is_none())
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            send: Box::new(move |request| agent.run(request)),
            endpoints,
        }
    }
    #[cfg(test)]
    pub(crate) fn with_send(send: Box<SendRequest>) -> Self {
        Self {
            send,
            endpoints: None,
        }
    }
    fn bases(&self, region: &str) -> Result<(String, String), Error> {
        if validate_region(region).ok().flatten().as_deref() != Some(region) {
            return Err(Error::Decode("Invalid AWS region".into()));
        }
        Ok(self.endpoints.clone().unwrap_or_else(|| {
            let domain = if region.starts_with("cn-") {
                "amazonaws.com.cn"
            } else {
                "amazonaws.com"
            };
            (
                format!("https://oidc.{region}.{domain}"),
                format!("https://portal.sso.{region}.{domain}"),
            )
        }))
    }

    fn post(&self, region: &str, path: &str, body: Value) -> Result<Value, Error> {
        let (base, _) = self.bases(region)?;
        let request = Request::post(format!("{base}/{path}"))
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .map_err(|_| decode())?;
        self.send(request, path == "token")
    }

    fn portal(
        &self,
        region: &str,
        access_token: &str,
        path: &str,
        next_token: Option<&str>,
    ) -> Result<Value, Error> {
        let (_, base) = self.bases(region)?;
        let mut url = format!("{base}/assignment/{path}max_result=100");
        if let Some(token) = next_token {
            url.push_str("&next_token=");
            url.push_str(&encode(token));
        }
        let mut auth = HeaderValue::from_str(access_token).map_err(|_| Error::Unauthorized)?;
        auth.set_sensitive(true);
        let request = Request::get(url)
            .header("x-amz-sso_bearer_token", auth)
            .body(String::new())
            .map_err(|_| decode())?;
        self.send(request, false)
    }

    fn send(&self, request: Request<String>, poll: bool) -> Result<Value, Error> {
        let mut response =
            (self.send)(request).map_err(|_| Error::Network("Request failed".into()))?;
        let status = response.status().as_u16();
        match status {
            200 | 400 => {}
            401 => return Err(Error::Unauthorized),
            403 => return Err(Error::AccessDenied),
            429 => return Err(Error::RateLimited),
            code => return Err(Error::Http(code)),
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(8 * 1024 * 1024)
            .read_to_vec()
            .map_err(|e| match e {
                ureq::Error::BodyExceedsLimit(_) => decode(),
                _ => Error::Network("Read failed".into()),
            })?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| decode())?;
        if status == 400 {
            return match error_code(&value) {
                "authorization_pending"
                | "AuthorizationPendingException"
                | "slow_down"
                | "SlowDownException"
                    if poll =>
                {
                    Ok(value)
                }
                "access_denied" | "AccessDeniedException" => Err(Error::AccessDenied),
                "expired_token" | "ExpiredTokenException" => Err(Error::ExpiredToken),
                "invalid_client"
                | "unauthorized_client"
                | "UnauthorizedException"
                | "InvalidClientException" => Err(Error::Unauthorized),
                _ => Err(Error::Http(status)),
            };
        }
        Ok(value)
    }
}

fn error_code(value: &Value) -> &str {
    value["error"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| value["__type"].as_str())
        .unwrap_or_default()
        .rsplit(['#', '.'])
        .next()
        .unwrap_or_default()
}

impl Provider for AwsSso {
    fn register_client(&self, region: &str) -> Result<ClientRegistration, Error> {
        let v = self.post(
            region,
            "client/register",
            json!({"clientName":"Sigil","clientType":"public","scopes":["sso:account:access"]}),
        )?;
        Ok(ClientRegistration {
            client_id: text(&v, "clientId")?,
            client_secret: text(&v, "clientSecret")?,
        })
    }
    fn start_device_authorization(
        &self,
        region: &str,
        client: &ClientRegistration,
        start_url: &str,
    ) -> Result<DeviceAuth, Error> {
        let v=self.post(region,"device_authorization",json!({"clientId":client.client_id,"clientSecret":client.client_secret,"startUrl":start_url}))?;
        let verification_uri_complete = text(&v, "verificationUriComplete")?;
        if !url::Url::parse(&verification_uri_complete)
            .is_ok_and(|url| url.scheme() == "https" && url.has_host())
        {
            return Err(decode());
        }
        Ok(DeviceAuth {
            device_code: text(&v, "deviceCode")?,
            user_code: text(&v, "userCode")?,
            verification_uri: text(&v, "verificationUri")?,
            verification_uri_complete,
            expires_in_secs: v["expiresIn"].as_u64().ok_or_else(decode)?,
            interval_secs: match v.get("interval") {
                None | Some(Value::Null) => 5,
                Some(n) => n.as_u64().ok_or_else(decode)?,
            },
        })
    }
    fn poll_token(
        &self,
        region: &str,
        client: &ClientRegistration,
        device_code: &str,
    ) -> Result<TokenPoll, Error> {
        let v=self.post(region,"token",json!({"clientId":client.client_id,"clientSecret":client.client_secret,"deviceCode":device_code,"grantType":"urn:ietf:params:oauth:grant-type:device_code"}))?;
        match error_code(&v) {
            "authorization_pending" | "AuthorizationPendingException" => Ok(TokenPoll::Pending),
            "slow_down" | "SlowDownException" => Ok(TokenPoll::SlowDown),
            _ => Ok(TokenPoll::Ready {
                access_token: text(&v, "accessToken")?,
            }),
        }
    }
    fn list_accounts(
        &self,
        region: &str,
        access_token: &str,
        next_token: Option<&str>,
    ) -> Result<AccountPage, Error> {
        let v = self.portal(region, access_token, "accounts?", next_token)?;
        let accounts = v["accountList"]
            .as_array()
            .ok_or_else(decode)?
            .iter()
            .map(|a| {
                Ok(Account {
                    account_id: text(a, "accountId")?,
                    account_name: text(a, "accountName")?,
                    email_address: a["emailAddress"].as_str().unwrap_or_default().into(),
                })
            })
            .collect::<Result<_, Error>>()?;
        Ok(AccountPage {
            accounts,
            next_token: next(&v)?,
        })
    }
    fn list_account_roles(
        &self,
        region: &str,
        access_token: &str,
        account_id: &str,
        next_token: Option<&str>,
    ) -> Result<RolePage, Error> {
        let v = self.portal(
            region,
            access_token,
            &format!("roles?account_id={}&", encode(account_id)),
            next_token,
        )?;
        let role_names = v["roleList"]
            .as_array()
            .ok_or_else(decode)?
            .iter()
            .map(|r| text(r, "roleName"))
            .collect::<Result<_, _>>()?;
        Ok(RolePage {
            role_names,
            next_token: next(&v)?,
        })
    }
}

#[test]
fn china_endpoints() {
    assert_eq!(
        AwsSso::new().bases("cn-north-1").unwrap(),
        (
            "https://oidc.cn-north-1.amazonaws.com.cn".into(),
            "https://portal.sso.cn-north-1.amazonaws.com.cn".into()
        )
    );
}
