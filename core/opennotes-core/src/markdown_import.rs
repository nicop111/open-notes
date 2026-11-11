//! A note from simple Markdown text, line by line – for text that agents and scripts write
//! (the `opennotes` command line client). Understood: `#`/`##`/`###` headings, `* ` bullets,
//! `- ` dashes, `1. ` numbers, `- [ ] ` / `- [x] ` checklist items (each with 4 spaces or a tab
//! per indent level), `> ` quotes, `---` dividers and fenced code. Inline Markdown stays as
//! typed. Single blank lines only separate blocks; each further one keeps an empty line.

use crate::model::{Block, BlockStyle, DividerBlock, NoteDocument, RichText, TextBlock, new_id};

/// The note for `text`; the first line is the title when it is a `# ` heading or `title_first`
/// is set.
pub fn import_markdown(text: &str, title_first: bool) -> NoteDocument {
    let mut blocks = Vec::new();
    let mut in_code = false;
    let mut blank_run = 0;
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            blocks.push(text_block(BlockStyle::Monospaced, line, 0, false));
            continue;
        }
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                blocks.push(text_block(BlockStyle::Body, "", 0, false));
            }
            continue;
        }
        blank_run = 0;
        blocks.push(parse_line(line));
    }
    if title_first
        && let Some(Block::Text(first)) = blocks.first_mut()
        && first.style == BlockStyle::Body
    {
        first.style = BlockStyle::Title;
    }
    if blocks.is_empty() {
        return NoteDocument::empty_note();
    }
    NoteDocument::new(blocks)
}

fn text_block(style: BlockStyle, text: &str, indent: i32, checked: bool) -> Block {
    let mut block = TextBlock::new(style, RichText::plain(text));
    block.indent = indent;
    block.checked = checked;
    Block::Text(block)
}

fn parse_line(line: &str) -> Block {
    // Indent: a tab or 4 spaces per level (2 spaces count too, as many editors write them).
    let mut columns = 0;
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        match c {
            ' ' => columns += 1,
            '\t' => columns += 4,
            _ => break,
        }
        rest = &rest[1..];
    }
    let indent = (columns / 4).max(if columns >= 2 { 1 } else { 0 }).min(8) as i32;
    if rest == "---" || rest == "***" || rest == "___" {
        return Block::Divider(DividerBlock { id: new_id() });
    }
    for (prefix, style) in [
        ("### ", BlockStyle::Subheading),
        ("## ", BlockStyle::Heading),
        ("# ", BlockStyle::Title),
    ] {
        if let Some(text) = rest.strip_prefix(prefix) {
            return text_block(style, text.trim(), 0, false);
        }
    }
    for marker in ["- ", "* ", "+ "] {
        if let Some(item) = rest.strip_prefix(marker) {
            for (check, checked) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
                if let Some(text) = item.strip_prefix(check) {
                    return text_block(BlockStyle::Checklist, text, indent, checked);
                }
            }
            if item == "[ ]" || item == "[x]" || item == "[X]" {
                return text_block(BlockStyle::Checklist, "", indent, item != "[ ]");
            }
            let style = if marker == "- " {
                BlockStyle::Dashed
            } else {
                BlockStyle::Bullet
            };
            return text_block(style, item, indent, false);
        }
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if digits > 0
        && let Some(text) = rest[digits..]
            .strip_prefix(". ")
            .or_else(|| rest[digits..].strip_prefix(") "))
    {
        return text_block(BlockStyle::Numbered, text, indent, false);
    }
    if let Some(quote) = rest.strip_prefix('>') {
        return text_block(BlockStyle::Quote, quote.trim_start(), 0, false);
    }
    text_block(BlockStyle::Body, rest, 0, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(doc: &NoteDocument) -> Vec<(BlockStyle, String, i32, bool)> {
        doc.blocks
            .iter()
            .filter_map(|b| b.as_text())
            .map(|t| (t.style, t.content.text.clone(), t.indent, t.checked))
            .collect()
    }

    #[test]
    fn lists_headings_and_checklists() {
        let doc = import_markdown(
            "# Trip\n\nPack:\n- [ ] passport\n- [x] tickets\n    - [ ] copies\n* towel\n- socks\n2. call Ada\n> quoted\n## Later\n---\n```\nlet x = 1;\n```",
            false,
        );
        use BlockStyle::*;
        assert_eq!(
            lines(&doc),
            vec![
                (Title, "Trip".into(), 0, false),
                (Body, "Pack:".into(), 0, false),
                (Checklist, "passport".into(), 0, false),
                (Checklist, "tickets".into(), 0, true),
                (Checklist, "copies".into(), 1, false),
                (Bullet, "towel".into(), 0, false),
                (Dashed, "socks".into(), 0, false),
                (Numbered, "call Ada".into(), 0, false),
                (Quote, "quoted".into(), 0, false),
                (Heading, "Later".into(), 0, false),
                (Monospaced, "let x = 1;".into(), 0, false),
            ]
        );
        assert!(matches!(doc.blocks[10], Block::Divider(_)));
    }

    #[test]
    fn plain_text_with_a_title_line() {
        let doc = import_markdown("Groceries\nMilk\n\n\nEggs", true);
        use BlockStyle::*;
        assert_eq!(
            lines(&doc),
            vec![
                (Title, "Groceries".into(), 0, false),
                (Body, "Milk".into(), 0, false),
                (Body, "".into(), 0, false),
                (Body, "Eggs".into(), 0, false),
            ]
        );
        assert_eq!(lines(&import_markdown("", true)), vec![(Title, "".into(), 0, false)]);
    }

    #[test]
    fn export_round_trip_keeps_structure() {
        let doc = import_markdown("# A\n\nText\n\n- [ ] one\n- [x] two\n\n* b\n\n1. n", false);
        let back = import_markdown(&crate::markdown::export_markdown(&doc, |_| None), false);
        assert_eq!(lines(&doc), lines(&back));
    }
}
