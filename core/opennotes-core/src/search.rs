//! Search helpers shared by all clients: the query terms, matching outside the full-text index
//! (clipboard clips) and counting matches.
//!
//! The rule is the one the clients' FTS5 queries use (`unicode61` tokenizer, every term a
//! prefix, all terms required): a query is split into terms at every character that is not
//! alphanumeric; a word matches a term when it starts with it, ignoring case. Snippets mark
//! matches between `⟦` and `⟧`, like the FTS `snippet()` the note search returns.

/// Start and end marker of a match in a snippet.
pub const MATCH_START: char = '⟦';
pub const MATCH_END: char = '⟧';

/// Words of context kept around the first match in a snippet.
const SNIPPET_WORDS: usize = 12;

/// The query's terms, lowercased; empty when the query has no letters or digits.
pub fn query_terms(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The FTS5 `MATCH` expression for `query` (every term a quoted prefix), `None` without terms.
pub fn fts_query(query: &str) -> Option<String> {
    let terms: Vec<String> = query_terms(query)
        .into_iter()
        .map(|t| format!("\"{t}\"*"))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

/// Byte ranges of the words in `text` (maximal runs of alphanumeric characters).
fn words(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        match (c.is_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, text.len()));
    }
    out
}

fn word_matches(word: &str, terms: &[String]) -> Option<usize> {
    let lower = word.to_lowercase();
    terms.iter().position(|t| lower.starts_with(t.as_str()))
}

/// How many words of `text` match a term of `query`.
pub fn count_matches(text: &str, query: &str) -> u32 {
    let terms = query_terms(query);
    if terms.is_empty() {
        return 0;
    }
    words(text)
        .into_iter()
        .filter(|&(s, e)| word_matches(&text[s..e], &terms).is_some())
        .count() as u32
}

/// Byte ranges of the words in `text` that match a term of `query`, in order (for highlighting
/// the hits in an open note).
pub fn match_ranges(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let terms = query_terms(query);
    if terms.is_empty() {
        return Vec::new();
    }
    words(text)
        .into_iter()
        .filter(|&(s, e)| word_matches(&text[s..e], &terms).is_some())
        .map(|(s, e)| s..e)
        .collect()
}

/// A match of a query in a text outside the full-text index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextMatch {
    /// The text around the first match, matches between `⟦` and `⟧`, `…` where text was cut.
    pub snippet: String,
    /// Matching words in the whole text.
    pub count: u32,
}

/// Matches `query` against `text` with the rule of the note search (all terms, as prefixes).
/// `None` when a term is missing or the query has no terms.
pub fn match_text(text: &str, query: &str) -> Option<TextMatch> {
    let terms = query_terms(query);
    if terms.is_empty() {
        return None;
    }
    let words = words(text);
    let hits: Vec<(usize, usize)> = words
        .iter()
        .enumerate()
        .filter_map(|(i, &(s, e))| word_matches(&text[s..e], &terms).map(|t| (i, t)))
        .collect();
    if (0..terms.len()).any(|t| !hits.iter().any(|&(_, ht)| ht == t)) {
        return None;
    }
    let first = hits[0].0;
    let from = first.saturating_sub(SNIPPET_WORDS / 4);
    let to = (from + SNIPPET_WORDS).min(words.len());
    let mut snippet = String::new();
    if from > 0 {
        snippet.push('…');
    }
    let mut pos = words[from].0;
    for (i, &(s, e)) in words.iter().enumerate().take(to).skip(from) {
        snippet.push_str(&text[pos..s]);
        if hits.iter().any(|&(h, _)| h == i) {
            snippet.push(MATCH_START);
            snippet.push_str(&text[s..e]);
            snippet.push(MATCH_END);
        } else {
            snippet.push_str(&text[s..e]);
        }
        pos = e;
    }
    if to < words.len() {
        snippet.push('…');
    } else {
        snippet.push_str(&text[pos..]);
    }
    Some(TextMatch {
        snippet: snippet.split_whitespace().collect::<Vec<_>>().join(" "),
        count: hits.len() as u32,
    })
}

/// Matches a clipboard clip: its text, or a file clip's file name.
pub fn match_clip(clip: &crate::records::Clip, query: &str) -> Option<TextMatch> {
    match &clip.file {
        Some(file) => match_text(&file.file_name, query),
        None => match_text(&clip.text, query),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_and_fts() {
        assert_eq!(query_terms("  Hello, wörld! "), vec!["hello", "wörld"]);
        assert_eq!(fts_query("a-b").as_deref(), Some("\"a\"* \"b\"*"));
        assert_eq!(fts_query(" ,. "), None);
    }

    #[test]
    fn counts_prefix_matches_ignoring_case() {
        assert_eq!(count_matches("Milk, milkshake and MILK. Silk", "milk"), 3);
        assert_eq!(count_matches("Milk and eggs", "egg milk"), 2);
        assert_eq!(count_matches("anything", ""), 0);
    }

    #[test]
    fn ranges_of_matching_words() {
        assert_eq!(
            match_ranges("Buy milk, eggs", "egg mil"),
            vec![4..8, 10..14]
        );
        assert!(match_ranges("Buy milk", "").is_empty());
    }

    #[test]
    fn match_needs_every_term() {
        assert!(match_text("Milk and eggs", "milk bread").is_none());
        let m = match_text("Buy milk and eggs", "egg milk").unwrap();
        assert_eq!(m.snippet, "Buy ⟦milk⟧ and ⟦eggs⟧");
        assert_eq!(m.count, 2);
    }

    #[test]
    fn snippet_cuts_long_text() {
        let text = (0..40)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let m = match_text(&text, "w20").unwrap();
        assert!(m.snippet.starts_with("…w17 w18 w19 ⟦w20⟧"));
        assert!(m.snippet.ends_with('…'));
        assert_eq!(m.count, 1);
    }

    #[test]
    fn file_clips_match_their_name() {
        let mut clip = crate::records::Clip::new(String::new(), 0, 60);
        clip.file = Some(crate::records::ClipFile {
            file_name: "Quarterly report.pdf".into(),
            mime_type: "application/pdf".into(),
            byte_size: 1,
            sha256: String::new(),
            width: None,
            height: None,
        });
        assert!(match_clip(&clip, "report").is_some());
        assert!(match_clip(&clip, "invoice").is_none());
    }
}
