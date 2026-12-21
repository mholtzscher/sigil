/// Linux clipboard notifications do not identify a bundle.
pub(crate) fn frontmost_bundle() -> Option<String> {
    None
}
pub(crate) fn application_path(_: &str) -> Option<std::path::PathBuf> {
    None
}
/// This slice uses copy-only behavior outside macOS.
pub(crate) fn paste_fallback() -> Option<&'static str> {
    Some("Copied")
}
/// No synthetic input is sent on Linux.
pub(crate) fn paste_frontmost(_: Option<u64>) {}
