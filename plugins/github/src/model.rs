use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repo {
    pub name_with_owner: String, // "owner/name", the identity and dedup key
    pub url: String,             // https://github.com/owner/name
    pub description: Option<String>,
    pub private: bool,
    pub fork: bool,
    pub pushed_at: Option<String>, // RFC 3339, used only for ordering
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Checks {
    Passing,
    Failing,
    Pending,
    None,
} // from statusCheckRollup.state

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Review {
    Approved,
    ChangesRequested,
    Required,
    None,
} // from reviewDecision

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pr {
    pub repo: String, // nameWithOwner
    pub number: u64,
    pub title: String,
    pub url: String,
    pub branch: String, // headRefName
    pub draft: bool,
    pub checks: Checks,
    pub review: Review,
    pub updated_at: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrGroups {
    pub review_requested: Vec<Pr>,
    pub mine: Vec<Pr>,
    pub assigned: Vec<Pr>,
}

/// The whole cache. Written to `<cache_dir>/catalog.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,     // 1; another value means the plugin ignores the file
    pub login: String,    // viewer login that produced this snapshot
    pub fetched_at: u64,  // Unix seconds
    pub repos: Vec<Repo>, // merged, deduplicated, archived removed, ordered by pushed_at desc
    pub prs: PrGroups,
}

/// Display-safe failure. Never contains the token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Unauthorized,           // 401: "GitHub rejected the token"
    OrgUnavailable(String), // org missing, or SSO not authorized: "Can't read organization <org>"
    RateLimited,            // 403/429 with rate-limit headers: "GitHub rate limit reached"
    Http(u16),              // "GitHub request failed (<code>)"
    Network,                // "Can't reach GitHub"
    Decode,                 // "Unexpected response from GitHub"
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unauthorized => f.write_str("GitHub rejected the token"),
            Self::OrgUnavailable(org) => write!(f, "Can't read organization {org}"),
            Self::RateLimited => f.write_str("GitHub rate limit reached"),
            Self::Http(code) => write!(f, "GitHub request failed ({code})"),
            Self::Network => f.write_str("Can't reach GitHub"),
            Self::Decode => f.write_str("Unexpected response from GitHub"),
        }
    }
}
