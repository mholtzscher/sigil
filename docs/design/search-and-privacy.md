# Search, frecency, privacy, and dates

Back to [Design contract](../design.md).

## Search

- **Matcher (`core/matcher.blood`)**: `pub fn match_score(query: str, text: str) -> Option<i64>` returns `.None` on a miss, `.Some(0)` for a blank query, and a positive score otherwise. Adapted from Switchblade's MIT-licensed matcher at the pinned revision recorded in `core/matcher.blood` (Sigil does not import Switchblade's catalog, ranking, or UI).
  - Tries contiguous match first, then acronyms, then tight fuzzy matches.
  - Folds case and accents (composed and decomposed forms meet), never splits a UTF-8 scalar, and matches multi-term queries in any order.
  - **Limits:** Contiguous substrings match at any length and position; fuzzy and acronym matches may miss past byte 64 of the text or when a term exceeds 32 bytes. Sigil scales the text score once so history boosts can break near ties.
- **Candidate deduplication**: Suggestions come first, then the catalog, deduplicated by `ItemRef` (a suggestion wins a duplicate). Slow suggestion work must not delay catalog hits: deliver catalog hits first or run suggestions in a cancellable latest-wins job and drop stale replies.
- **Weights and exclusions**:
  - Keywords match at half weight. Attention changes nothing in ranking.
  - Sensitive items rank with usage and affinity of `0` — they never latch, boost, or lead an empty query.
- **Empty query**: Returns every unique item in `Normal` stratum with score `round(usage * 1000)`, ordered by usage descending, title ascending, plugin ID, then key (used items lead; unused items follow by title).
- **Non-empty query**: Ordered by stratum (`Suggested`, `Latched`, `Normal`, `Typo`), score descending, title character count, title, plugin ID, then key. Capped at the caller's limit. Identical inputs always give identical output.
- **Boosts**:
  - **Frecency:** `clamp(round(12 * log2(1 + usage)), 0, 48)`, or `0` when `usage <= 0.001`.
  - **Affinity:** `clamp(round(36 * log2(1 + effective)), 0, 60)`, or `0` when `effective <= 0.01`. The shell resolves affinities once per query.
  - `Suggested` hits are always kept; score = match + frecency (no affinity).
  - `Latched` and `Normal` hits require a matcher hit. A hit is `Latched` when `effective >= 1.85`; score = match + frecency + affinity.
- **Typo rescue** (only when no higher stratum produced a hit):
  - One-term query ≥ 5 chars: may match an adjacent transposition of the lowercased title prefix in `Normal` stratum (both boosts applied).
  - One-term query ≥ 4 chars: may match at edit distance 1 against the title, a length-adjusted prefix, or an alphanumeric word in `Typo` stratum (frecency boost only). Typo results are capped at 2.

## Frecency history

- **Storage**: `Frecency` persists global usage and per-query affinity to `frecency.json` in the data directory. A missing, corrupt, or unknown-version file gives empty history (never panics, never migrates old data).
- **Decay and caps**:
  - Global usage decays with a **10-day half-life** before each increment.
  - Affinity decays with a **30-day half-life** and is capped at `8.0` per item.
  - In-memory and persisted maps hold at most **1,024 usage entries** and **2,048 affinity pairs**. Eviction keeps the highest decayed values and breaks ties on key.
  - Scores at or below `0`, non-finite scores, and empty maps are pruned.
- **Query affinity rules**:
  - Recorded only for trimmed, lowercased queries of **2 to 32 characters**.
  - When an item is chosen, competing items under the same query — or under a longer stored query starting with it — decay to `now` and multiply by `2^-1.5` before the increment. Shorter stored queries stay untouched.
  - A prefix query of ≥ 3 characters receives credit from longer stored queries starting with it: `stored * 2^-extra * 0.5`, taking the maximum per item.
- **Clock and caching**: Scores depend only on the supplied time; clock rollback gives age `0`. A shared snapshot is cached per 60-second bucket and invalidated on each record.
- **Private atomic writes**: Mode `0600` on Unix before any byte is written, via sibling-temp + sync + rename off the UI thread; newest write wins.
- **Recording gates**:
  - Records **nothing**: sensitive hits, view activations, Calendar hits, update hits, login hits, quit hits, and synthetic config-error rows.
  - Records **global usage only** (no query): streamer-mode hits and suggested hits.
  - Only eligible queries are stored in `frecency.json`.

## Privacy and streamer mode

- **Ownership and persistence**: The shell owns streamer mode; plugins only mark items and metadata sensitive. Mode persists in the shell data directory across restarts.
- **Toggle UX**: Built-in "Turn Streamer Mode On/Off" item toggles it. Success shows no HUD (the footer badge is enough). If saving fails, mode still turns on in memory and shows a HUD noting it was not saved.
- **Masking rules (while streamer mode is on)**:
  - Sensitive items show their stand-in label followed by bullets. Subtitles and accessories remain visible, so plugins must never put sensitive content there.
  - Sensitive icons become a generic symbol tile with no thumbnails.
  - Detail panes show a fixed hidden message instead of content; sensitive metadata values are masked (keys stay visible).
  - Search stays enabled and filters sensitive items while keeping matches masked.
  - Calendar rows, the calendar picker, and the meeting reminder popup are omitted.
  - In views containing sensitive items, the search field renders one bullet per typed character while passing the real text to the plugin. Root search text stays visible.
  - Actions like Copy and Paste continue to work on masked items.
- **Hold-to-preview**:
  - Pressing and holding Option (Alt) alone reveals only the selected sensitive item's hidden preview (including sensitive metadata).
  - Requires a fresh physical press (Option held as part of the opening shortcut never starts a preview).
  - Release, other input, navigation, selection/mode change, hiding the panel, focus loss, or pointer press / wheel scroll outside the preview ends the hold. Passive pointer movement and scrolling inside the preview keep it active.
- **Sensitive domains**: All Clipboard History items are sensitive (stand-in labels: `Text`, `Image`, `Link`, `Files`). Dev Tools message fields and decrypted text are sensitive; users can still copy while masked.

## Dates

- **Representation**: Uses Blood's `std.time` (`Timestamp`, `parse_rfc3339`, `format_civil`, `Clock.zone_offset`). Supported nanosecond range is roughly **1677 to 2262**; out-of-range dates are unavailable.
- **Parsing**: Signs, Unix seconds and milliseconds, negative values, and a space separator instead of `T` are supported. Leap second `2016-12-31T23:59:60Z` normalizes to `2017-01-01T00:00:00Z`. Fractional seconds may drop trailing zeros, never precision.
- **Shared bounds**: Timestamp converter, clipboard suggestions, JWT claim previews, and date previews share the same range check; unit conversions check for overflow.
- **Local time**: Resolves the zone offset at the requested instant. If the clock fails, Sigil reports a local-zone error and never assumes UTC.
- **Quicklink custom date formats**: Accept only `%Y %y %m %d %e %H %M %S %N %a %A %b %B %F %T %%`, plus `%z` and `%:z`. Any other directive (e.g. `%Z`, `%V`) or trailing `%` fails validation before formatting without a clock. Template output is capped at **1 MiB**.
