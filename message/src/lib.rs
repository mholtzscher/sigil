mod crypto;
mod view;

pub use view::{compose_with_query, fixture, from_history};

/// True only for complete age armor: trimmed BEGIN and END marker lines
/// with a nonempty body between them. Partial or junk-prefixed text is
/// not armor. Handles LF and CRLF line endings.
pub fn is_armored(text: &str) -> bool {
    let mut lines = text.trim().lines().map(str::trim);
    lines.next() == Some("-----BEGIN AGE ENCRYPTED FILE-----")
        && lines.next_back() == Some("-----END AGE ENCRYPTED FILE-----")
        && lines.any(|line| !line.is_empty())
}
