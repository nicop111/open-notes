//! Search helpers (core `search`): the FTS query, match counts and matching outside the index
//! (clipboard clips).

use opennotes_core::search;

/// A match outside the full-text index: snippet with matches between `⟦` and `⟧`, and how many
/// words match.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TextMatch {
    pub snippet: String,
    pub count: u32,
}

/// The FTS5 `MATCH` expression for user input (every term a prefix), `None` without terms.
#[uniffi::export]
pub fn search_fts_query(query: String) -> Option<String> {
    search::fts_query(&query)
}

/// How many words of `text` match a term of `query`.
#[uniffi::export]
pub fn search_count_matches(text: String, query: String) -> u32 {
    search::count_matches(&text, &query)
}

/// Matches `query` against `text` with the note search's rule (all terms, as word prefixes).
#[uniffi::export]
pub fn search_match_text(text: String, query: String) -> Option<TextMatch> {
    search::match_text(&text, &query).map(|m| TextMatch {
        snippet: m.snippet,
        count: m.count,
    })
}

/// UTF-16 ranges `[start, end)` of the words in `text` matching a term of `query` (to highlight
/// search hits in an open note).
#[uniffi::export]
pub fn search_match_ranges(text: String, query: String) -> Vec<MatchRange> {
    search::match_ranges(&text, &query)
        .into_iter()
        .map(|r| MatchRange {
            start: text[..r.start].encode_utf16().count() as u32,
            end: text[..r.end].encode_utf16().count() as u32,
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MatchRange {
    pub start: u32,
    pub end: u32,
}
