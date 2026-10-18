//! Export to GitHub flavoured Markdown.

use regex::Regex;
use std::sync::LazyLock;

use crate::model::{Block, BlockStyle, Mark, NoteDocument, RichText, TableBlock, TextBlock};
use crate::structure::list_numbers;
use crate::text::{slice_utf16, trim_end, utf16_len};

/// Converts a document to Markdown. `attachment_name` maps an attachment id to the file name
/// used in the image link; when it returns `None` the id itself is used.
pub fn export_markdown(
    document: &NoteDocument,
    attachment_name: impl Fn(&str) -> Option<String>,
) -> String {
    let numbers = list_numbers(&document.blocks);
    let mut out = String::new();
    let mut previous_was_list = false;
    for (index, block) in document.blocks.iter().enumerate() {
        let is_list = block.as_text().is_some_and(|t| t.style.is_list());
        if !out.is_empty() {
            out.push_str(if is_list && previous_was_list {
                "\n"
            } else {
                "\n\n"
            });
        }
        previous_was_list = is_list;
        match block {
            Block::Text(b) => out.push_str(&text_block(b, numbers[index])),
            Block::Table(b) => out.push_str(&table(b)),
            Block::Attachment(b) => {
                let name =
                    attachment_name(&b.attachment_id).unwrap_or_else(|| b.attachment_id.clone());
                out.push_str(&format!("![{}]({})", escape(&b.caption), name));
            }
            Block::Divider(_) => out.push_str("---"),
            Block::Unknown(_) => {}
        }
    }
    format!("{}\n", trim_end(&out))
}

fn text_block(block: &TextBlock, number: Option<u32>) -> String {
    let text = inline(&block.content);
    let indent = "    ".repeat(block.indent.max(0) as usize);
    match block.style {
        BlockStyle::Title => format!("# {text}"),
        BlockStyle::Heading => format!("## {text}"),
        BlockStyle::Subheading => format!("### {text}"),
        BlockStyle::Body => text,
        BlockStyle::Monospaced => format!("```\n{}\n```", block.content.text),
        BlockStyle::Bullet => format!("{indent}* {text}"),
        BlockStyle::Dashed => format!("{indent}- {text}"),
        BlockStyle::Numbered => format!("{indent}{}. {text}", number.unwrap_or(1)),
        BlockStyle::Checklist => format!(
            "{indent}- [{}] {text}",
            if block.checked { "x" } else { " " }
        ),
        BlockStyle::Quote => format!("{}{text}", "> ".repeat(block.indent.max(0) as usize + 1)),
    }
}

fn table(block: &TableBlock) -> String {
    let columns = block.column_count();
    if columns == 0 {
        return String::new();
    }
    let row = |cells: &[RichText]| {
        let rendered: Vec<String> = (0..columns)
            .map(|c| {
                cells
                    .get(c)
                    .map(|cell| inline(cell).replace('|', "\\|"))
                    .unwrap_or_default()
            })
            .collect();
        format!("| {} |", rendered.join(" | "))
    };
    let separator = format!("|{}", " --- |".repeat(columns));
    let mut lines = Vec::new();
    // Markdown tables always need a header row; use an empty one if the table has none.
    match block.rows.split_first() {
        Some((first, rest)) if block.header_row => {
            lines.push(row(&first.cells));
            lines.push(separator);
            lines.extend(rest.iter().map(|r| row(&r.cells)));
        }
        _ => {
            lines.push(row(&[]));
            lines.push(separator);
            lines.extend(block.rows.iter().map(|r| row(&r.cells)));
        }
    }
    lines.join("\n")
}

/// Renders inline marks of the normalized spans. Each segment between span boundaries is wrapped in all marks covering
/// it, so overlapping spans always produce valid Markdown.
pub fn inline(text: &RichText) -> String {
    let rich = &text.normalized();
    if rich.spans.is_empty() {
        return escape(&rich.text);
    }
    let len = utf16_len(&rich.text) as i32;
    let mut points: Vec<i32> = rich
        .spans
        .iter()
        .flat_map(|s| [s.start, s.end])
        .chain([0, len])
        .map(|p| p.clamp(0, len))
        .collect();
    points.sort_unstable();
    points.dedup();
    let mut out = String::new();
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let segment = slice_utf16(&rich.text, a as usize, b as usize);
        if segment.is_empty() {
            continue;
        }
        // A formula is written once, as `$source$`, without escaping or other marks.
        if let Some(math) = rich
            .spans
            .iter()
            .find(|s| s.mark == Mark::Math && s.start <= a && s.end >= b)
        {
            if math.start == a {
                out.push('$');
                out.push_str(slice_utf16(&rich.text, a as usize, math.end as usize));
                out.push('$');
            }
            continue;
        }
        let mut marks: Vec<_> = rich
            .spans
            .iter()
            .filter(|s| s.start <= a && s.end >= b)
            .collect();
        marks.sort_by_key(|s| s.mark);
        let piece = if marks.iter().any(|s| s.mark == Mark::Code) {
            format!("`{segment}`")
        } else {
            escape(segment)
        };
        // Markdown emphasis cannot start or end with whitespace, so keep spaces outside.
        let core = piece.trim_start_matches(' ');
        let leading = &piece[..piece.len() - core.len()];
        let inner = core.trim_end_matches(' ');
        let trailing = &core[inner.len()..];
        let mut inner = inner.to_owned();
        if !inner.is_empty() {
            for span in marks {
                inner = match span.mark {
                    Mark::Bold => format!("**{inner}**"),
                    Mark::Italic => format!("_{inner}_"),
                    Mark::Strike => format!("~~{inner}~~"),
                    Mark::Highlight => format!("=={inner}=="),
                    Mark::Underline => format!("<u>{inner}</u>"),
                    Mark::Link => format!("[{inner}]({})", span.value.as_deref().unwrap_or("")),
                    Mark::Mention | Mark::Code | Mark::Math => inner,
                };
            }
        }
        out.push_str(leading);
        out.push_str(&inner);
        out.push_str(trailing);
    }
    out
}

static SPECIAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([\\`*_\[\]~])").unwrap());

fn escape(text: &str) -> String {
    SPECIAL.replace_all(text, r"\$1").into_owned()
}
