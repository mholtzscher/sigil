pub(crate) mod app;
pub(crate) mod download;
pub(crate) mod feed;
#[cfg(test)]
mod feed_props;
#[cfg(not(target_os = "macos"))]
pub(crate) mod linux;
#[cfg(test)]
mod linux_props;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub(crate) mod macos;
pub(crate) mod receipt;
#[cfg(test)]
mod receipt_config_props;
pub(crate) mod stage;
#[cfg(test)]
mod stage_props;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
pub(crate) mod verify;
#[cfg(test)]
mod verify_props;

pub(crate) fn running_version() -> semver::Version {
    option_env!("SIGIL_VERSION")
        .unwrap_or(env!("CARGO_PKG_VERSION"))
        .parse()
        .expect("invalid Sigil build version")
}

pub(crate) fn disabled() -> bool {
    cfg!(debug_assertions) || std::env::var("SIGIL_DISABLE_UPDATES").as_deref() == Ok("1")
}

pub type UpdateError = Box<dyn std::error::Error + Send + Sync>;
