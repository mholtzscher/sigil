use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const CATALOG_VERSION: u32 = 1;

/// One assigned AWS account returned by `ListAccounts`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub account_id: String,
    pub account_name: String,
    pub email_address: String,
}

/// One launchable `(account, permission set)` entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Environment {
    pub account_id: String,
    pub account_name: String,
    pub email_address: String,
    pub role_name: String,
    /// True when the account has more than one assigned role in the catalog.
    pub multi_role: bool,
}

/// Non-secret on-disk cache written atomically to `cache_dir()/catalog.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub version: u32,
    pub start_url: String,
    pub region: String,
    pub synced_at_unix: i64,
    pub environments: Vec<Environment>,
}

pub(crate) fn encode(value: &str) -> String {
    const COMPONENT: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    utf8_percent_encode(value, COMPONENT).to_string()
}

pub fn build_environments(accounts: Vec<(Account, Vec<String>)>) -> Vec<Environment> {
    let mut grouped = HashMap::new();
    for (account, roles) in accounts {
        grouped
            .entry(account.account_id.clone())
            .or_insert_with(|| (account, HashSet::new()))
            .1
            .extend(roles);
    }
    let mut result = Vec::new();
    for (account, roles) in grouped.into_values() {
        let multi_role = roles.len() > 1;
        for role_name in roles {
            result.push(Environment {
                account_id: account.account_id.clone(),
                account_name: account.account_name.clone(),
                email_address: account.email_address.clone(),
                role_name,
                multi_role,
            });
        }
    }
    result.sort_by_cached_key(|e| {
        (
            e.account_name.to_lowercase(),
            e.account_id.clone(),
            e.role_name.to_lowercase(),
            e.role_name.clone(),
        )
    });
    result
}

impl Environment {
    pub fn key(&self) -> String {
        format!("env/{}/{}", self.account_id, self.role_name)
    }
    pub fn title(&self) -> String {
        if self.multi_role {
            format!("{} ({})", self.account_name, self.role_name)
        } else {
            self.account_name.clone()
        }
    }
    pub fn subtitle(&self) -> String {
        if self.multi_role {
            self.account_id.clone()
        } else {
            format!("{} · {}", self.role_name, self.account_id)
        }
    }
    pub fn console_url(&self, start_url: &str, default_console_region: Option<&str>) -> String {
        let mut url = format!(
            "{start_url}/#/console?account_id={}&role_name={}",
            encode(&self.account_id),
            encode(&self.role_name)
        );
        if let Some(r) = default_console_region {
            let host = if r.starts_with("us-gov-") {
                "console.amazonaws-us-gov.com"
            } else if r.starts_with("cn-") {
                "console.amazonaws.cn"
            } else {
                "console.aws.amazon.com"
            };
            url.push_str("&destination=");
            url.push_str(&encode(&format!(
                "https://{r}.{host}/console/home?region={r}"
            )));
        }
        url
    }
}
