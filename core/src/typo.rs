pub(crate) const TYPO_SWAP_MIN_CHARS: usize = 5;
pub(crate) const TYPO_OSA1_MIN_CHARS: usize = 4;
pub(crate) const MAX_TYPO_RESULTS: usize = 2;

/// True iff swapping one adjacent pair of distinct chars in the lowercased
/// `query` equals the prefix of lowercased `title` of length `query.len()`.
/// Callers pass a query lowercased once, shared across candidates.
pub(crate) fn is_typo_swap(query: &[char], title: &str) -> bool {
    if query.len() < TYPO_SWAP_MIN_CHARS {
        return false;
    }
    let title_chars: Vec<char> = title.to_lowercase().chars().collect();
    if title_chars.len() < query.len() {
        return false;
    }
    // The swap must start at the first mismatch; the remainder must match exactly.
    let Some(i) = (0..query.len()).find(|&i| query[i] != title_chars[i]) else {
        return false;
    };
    i + 1 < query.len()
        && title_chars[i] == query[i + 1]
        && title_chars[i + 1] == query[i]
        && query[i + 2..] == title_chars[i + 2..query.len()]
}

/// True iff OSA distance is at most 1 against the lowercased `query` and
/// lowercased `title`, its prefixes of lengths `q_len - 1..=q_len + 1`, or
/// any alphanumeric word of length at least 4 (full word or matching
/// prefixes). Callers pass a query lowercased once.
pub(crate) fn is_typo_osa1(query: &[char], title: &str) -> bool {
    if query.len() < TYPO_OSA1_MIN_CHARS {
        return false;
    }
    let title_chars: Vec<char> = title.to_lowercase().chars().collect();
    osa1_against_prefixes(query, &title_chars)
        || title_chars
            .split(|ch| !ch.is_alphanumeric())
            .any(|word| word.len() >= TYPO_OSA1_MIN_CHARS && osa1_against_prefixes(query, word))
}

/// OSA<=1 against any prefix of `text` with length `q_len - 1..=q_len + 1`.
/// A full-text match needs length within 1 of the query, so it is already
/// covered when `text` itself is one of those prefixes.
fn osa1_against_prefixes(query: &[char], text: &[char]) -> bool {
    let min_len = query.len().saturating_sub(1);
    (min_len..=(query.len() + 1).min(text.len())).any(|len| osa_distance_le_1(query, &text[..len]))
}

fn osa_distance_le_1(a: &[char], b: &[char]) -> bool {
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    if a.len() == b.len() {
        let mut first: Option<usize> = None;
        let mut second: Option<usize> = None;
        for i in 0..a.len() {
            if a[i] != b[i] {
                if first.is_none() {
                    first = Some(i);
                } else if second.is_none() {
                    second = Some(i);
                } else {
                    return false;
                }
            }
        }
        return match (first, second) {
            (None, None) | (Some(_), None) => true,
            (Some(i), Some(j)) => j == i + 1 && a[i] == b[j] && a[j] == b[i],
            _ => false,
        };
    }
    let (longer, shorter) = if a.len() > b.len() { (a, b) } else { (b, a) };
    let mut i = 0;
    let mut j = 0;
    let mut skipped = false;
    while i < longer.len() && j < shorter.len() {
        if longer[i] == shorter[j] {
            i += 1;
            j += 1;
        } else if !skipped {
            skipped = true;
            i += 1;
        } else {
            return false;
        }
    }
    true
}
