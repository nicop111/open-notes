//! Values derived from a document: title, preview, search text, tags, mentions …
//!
//! They are never stored in the format; clients compute them (e.g. for list columns and the
//! search index) and must get identical results, so the rules live here.

use regex::Regex;
use std::sync::LazyLock;

use crate::model::{Block, Mark, NoteDocument};
use crate::text::{is_blank, take_utf16, trim};

/// URL prefix of links between notes.
pub const NOTE_LINK_PREFIX: &str = "opennotes://note/";

/// Default maximum preview length in UTF-16 code units.
pub const PREVIEW_LENGTH: usize = 200;

pub fn note_link_url(note_id: &str) -> String {
    format!("{NOTE_LINK_PREFIX}{note_id}")
}

/// The linked note id, or `None` if `url` is not a note link.
pub fn note_id_from_link(url: &str) -> Option<&str> {
    url.strip_prefix(NOTE_LINK_PREFIX)
}

impl NoteDocument {
    /// One entry per visual line: paragraph lines, one line per table row (cells joined by a
    /// space) and attachment captions.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for block in &self.blocks {
            match block {
                Block::Text(b) => lines.extend(b.content.text.split('\n').map(str::to_owned)),
                Block::Table(b) => lines.extend(b.rows.iter().map(|row| {
                    row.cells
                        .iter()
                        .map(|c| c.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                })),
                Block::Attachment(b) => lines.push(b.caption.clone()),
                Block::Divider(_) | Block::Unknown(_) => {}
            }
        }
        lines
    }

    /// The first non-blank line, trimmed.
    pub fn title(&self) -> String {
        self.lines()
            .iter()
            .find(|l| !is_blank(l))
            .map(|l| trim(l).to_owned())
            .unwrap_or_default()
    }

    /// All non-blank lines after the title, trimmed and joined by spaces, at most `max_length`
    /// UTF-16 code units (never splitting a surrogate pair).
    pub fn preview_text(&self, max_length: usize) -> String {
        let joined = self
            .lines()
            .iter()
            .filter(|l| !is_blank(l))
            .skip(1)
            .map(|l| trim(l))
            .collect::<Vec<_>>()
            .join(" ");
        take_utf16(&joined, max_length).to_owned()
    }

    /// Plain text for full text search: all lines joined by `\n`.
    pub fn plain_text(&self) -> String {
        self.lines().join("\n")
    }

    /// Whether the note has no content worth keeping (only blank text and empty tables).
    pub fn is_empty(&self) -> bool {
        self.blocks.iter().all(|block| match block {
            Block::Text(b) => b.content.is_blank(),
            Block::Table(b) => b.rows.iter().all(|r| r.cells.iter().all(|c| c.is_blank())),
            _ => false,
        })
    }

    /// `#tags` in the text: lower-cased, without `#`, in order of first appearance.
    pub fn tags(&self) -> Vec<String> {
        extract_tags(&self.plain_text())
    }

    /// Display names of @mentions, in order of first appearance.
    pub fn mentions(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for rich in self.blocks.iter().flat_map(Block::rich_texts) {
            for span in rich.spans.iter().filter(|s| s.mark == Mark::Mention) {
                if let Some(name) = &span.value
                    && !out.contains(name)
                {
                    out.push(name.clone());
                }
            }
        }
        out
    }

    /// Ids of notes this document links to, in order of first appearance.
    pub fn linked_note_ids(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for rich in self.blocks.iter().flat_map(Block::rich_texts) {
            for span in rich.spans.iter().filter(|s| s.mark == Mark::Link) {
                if let Some(id) = span.value.as_deref().and_then(note_id_from_link)
                    && !out.iter().any(|x| x == id)
                {
                    out.push(id.to_owned());
                }
            }
        }
        out
    }

    /// `(checked, total)` over checklist paragraphs.
    pub fn checklist_progress(&self) -> (u32, u32) {
        let items = self
            .blocks
            .iter()
            .filter_map(Block::as_text)
            .filter(|b| b.style == crate::model::BlockStyle::Checklist);
        items.fold((0, 0), |(done, total), b| {
            (done + b.checked as u32, total + 1)
        })
    }

    pub fn has_attachments(&self) -> bool {
        self.blocks
            .iter()
            .any(|b| matches!(b, Block::Attachment(_)))
    }

    /// Every attachment the note refers to, in block order: the shown one, then the original
    /// of a cropped image.
    pub fn attachment_ids(&self) -> Vec<String> {
        self.blocks
            .iter()
            .filter_map(|b| match b {
                Block::Attachment(a) => Some(
                    std::iter::once(a.attachment_id.clone())
                        .chain(a.crop.as_ref().map(|c| c.source_id.clone())),
                ),
                _ => None,
            })
            .flatten()
            .collect()
    }
}

static TAG_BODY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_\-/]{1,64}").unwrap());

/// Finds `#tags`: a `#` not preceded by an ASCII word character or another `#`, followed by
/// 1–64 letters, digits, `_`, `-` or `/` (longer runs are cut at 64 characters).
pub fn extract_tags(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut previous: Option<char> = None;
    let mut index = 0;
    while index < text.len() {
        let c = text[index..].chars().next().unwrap();
        let preceded_ok =
            !matches!(previous, Some(p) if p == '#' || p == '_' || p.is_ascii_alphanumeric());
        if c == '#'
            && preceded_ok
            && let Some(m) = TAG_BODY.find(&text[index + 1..])
        {
            let tag = m.as_str().to_lowercase();
            if !out.contains(&tag) {
                out.push(tag);
            }
            let end = index + 1 + m.end();
            previous = text[..end].chars().next_back();
            index = end;
            continue;
        }
        previous = Some(c);
        index += c.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags() {
        assert_eq!(
            extract_tags("#Work and #home, x#no ##no #a#b #ü-1/2"),
            vec!["work", "home", "a", "ü-1/2"]
        );
        let long = format!("#{}", "a".repeat(70));
        assert_eq!(extract_tags(&long), vec!["a".repeat(64)]);
    }
}
