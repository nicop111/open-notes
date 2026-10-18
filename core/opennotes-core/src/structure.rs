//! Rules for displaying a document's structure: list numbering, collapsed sections, number
//! labels and the Markdown-like typing shortcuts. Editors on every platform should behave alike.

use crate::model::{Block, BlockStyle, MAX_INDENT};

/// Number shown in front of each `numbered` paragraph (`None` for every other block).
/// Numbering is tracked per indent level; deeper levels restart when returning to a shallower
/// one, and any non-list block restarts everything. Indents outside `0..=6` are clamped.
pub fn list_numbers(blocks: &[Block]) -> Vec<Option<u32>> {
    let mut counters = [0u32; MAX_INDENT as usize + 1];
    blocks
        .iter()
        .map(|block| {
            let Some(text) = block.as_text().filter(|t| t.style.is_list()) else {
                counters = [0; MAX_INDENT as usize + 1];
                return None;
            };
            let indent = text.indent.clamp(0, MAX_INDENT) as usize;
            counters[indent + 1..].iter_mut().for_each(|c| *c = 0);
            if text.style == BlockStyle::Numbered {
                counters[indent] += 1;
                Some(counters[indent])
            } else {
                counters[indent] = 0;
                None
            }
        })
        .collect()
}

/// For each block, whether it is hidden inside a collapsed heading's section. A section ends at
/// the next heading of the same or a higher level (`title` > `heading` > `subheading`).
pub fn hidden_by_collapse(blocks: &[Block]) -> Vec<bool> {
    let mut collapsed_level: Option<u8> = None;
    blocks
        .iter()
        .map(|block| {
            let text = block.as_text();
            let level = text.and_then(|t| t.style.heading_level());
            if let (Some(l), Some(c)) = (level, collapsed_level)
                && l <= c
            {
                collapsed_level = None;
            }
            let hidden = collapsed_level.is_some();
            if !hidden && level.is_some() && text.is_some_and(|t| t.collapsed) {
                collapsed_level = level;
            }
            hidden
        })
        .collect()
}

/// Label of a numbered item: `1.` at indent 0, `a.` at 1, `i.` at 2, then repeating.
pub fn number_label(number: u32, indent: i32) -> String {
    match indent % 3 {
        0 => format!("{number}."),
        1 => format!("{}.", alpha(number)),
        _ => format!("{}.", roman(number)),
    }
}

fn alpha(n: u32) -> String {
    let mut x = n;
    let mut out = Vec::new();
    while x > 0 {
        x -= 1;
        out.push((b'a' + (x % 26) as u8) as char);
        x /= 26;
    }
    out.iter().rev().collect()
}

fn roman(n: u32) -> String {
    const TABLE: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut x = n;
    let mut out = String::new();
    for (value, symbol) in TABLE {
        while x >= value {
            x -= value;
            out.push_str(symbol);
        }
    }
    out
}

/// Prefixes that turn a body paragraph into another style while typing, checked in order.
pub const MARKDOWN_SHORTCUTS: &[(&str, BlockStyle)] = &[
    ("[] ", BlockStyle::Checklist),
    ("[ ] ", BlockStyle::Checklist),
    ("- ", BlockStyle::Dashed),
    ("* ", BlockStyle::Bullet),
    ("• ", BlockStyle::Bullet),
    ("1. ", BlockStyle::Numbered),
    ("1) ", BlockStyle::Numbered),
    ("> ", BlockStyle::Quote),
    ("### ", BlockStyle::Subheading),
    ("## ", BlockStyle::Heading),
    ("# ", BlockStyle::Title),
    ("``` ", BlockStyle::Monospaced),
];

/// If `text` starts with a shortcut: the prefix length in UTF-16 code units and the new style.
pub fn match_markdown_shortcut(text: &str) -> Option<(usize, BlockStyle)> {
    MARKDOWN_SHORTCUTS
        .iter()
        .find(|(prefix, _)| text.starts_with(prefix))
        .map(|(prefix, style)| (crate::text::utf16_len(prefix), *style))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(number_label(3, 0), "3.");
        assert_eq!(number_label(28, 1), "ab.");
        assert_eq!(number_label(1994, 2), "mcmxciv.");
    }

    #[test]
    fn shortcuts() {
        assert_eq!(match_markdown_shortcut("- "), Some((2, BlockStyle::Dashed)));
        assert_eq!(
            match_markdown_shortcut("[] buy"),
            Some((3, BlockStyle::Checklist))
        );
        assert_eq!(match_markdown_shortcut("-x"), None);
    }
}
