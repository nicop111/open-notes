//! The slash menu (as in Notion): typing `/` on an empty line opens a menu of block styles and
//! things to insert; typing on filters it ("/che" → Checklist). Every editor shows these
//! commands in this order and applies them by [`SlashCommand::id`].

use crate::model::BlockStyle;

/// What a command does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashAction {
    /// Turns the line into this style.
    Style(BlockStyle),
    /// Inserts something (`id` says what: divider, table, image, file, drawing, formula, link).
    Insert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlashCommand {
    /// Stable id the editors apply (`title`, `checklist`, `table` …).
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    /// Other words that find it.
    pub keywords: &'static [&'static str],
    pub action: SlashAction,
}

const fn style(
    id: &'static str,
    label: &'static str,
    description: &'static str,
    keywords: &'static [&'static str],
    style: BlockStyle,
) -> SlashCommand {
    SlashCommand {
        id,
        label,
        description,
        keywords,
        action: SlashAction::Style(style),
    }
}

const fn insert(
    id: &'static str,
    label: &'static str,
    description: &'static str,
    keywords: &'static [&'static str],
) -> SlashCommand {
    SlashCommand {
        id,
        label,
        description,
        keywords,
        action: SlashAction::Insert,
    }
}

/// All commands, in menu order.
pub const SLASH_COMMANDS: &[SlashCommand] = &[
    style(
        "text",
        "Text",
        "Plain text",
        &["body", "paragraph", "normal"],
        BlockStyle::Body,
    ),
    style(
        "title",
        "Title",
        "The note's title",
        &["h1"],
        BlockStyle::Title,
    ),
    style(
        "heading",
        "Heading",
        "A section heading",
        &["h2"],
        BlockStyle::Heading,
    ),
    style(
        "subheading",
        "Subheading",
        "A smaller heading",
        &["h3"],
        BlockStyle::Subheading,
    ),
    style(
        "checklist",
        "Checklist",
        "Items to tick off",
        &["todo", "task", "check", "box"],
        BlockStyle::Checklist,
    ),
    style(
        "bullet",
        "Bulleted List",
        "A list with bullets",
        &["ul", "unordered", "point"],
        BlockStyle::Bullet,
    ),
    style(
        "dashed",
        "Dashed List",
        "A list with dashes",
        &["dash", "minus"],
        BlockStyle::Dashed,
    ),
    style(
        "numbered",
        "Numbered List",
        "A list with numbers",
        &["ol", "ordered", "1"],
        BlockStyle::Numbered,
    ),
    style(
        "quote",
        "Quote",
        "A quotation",
        &["citation", "blockquote"],
        BlockStyle::Quote,
    ),
    style(
        "code",
        "Code",
        "Monospaced text in a box",
        &["monospace", "pre", "snippet"],
        BlockStyle::Monospaced,
    ),
    insert(
        "divider",
        "Divider",
        "A line across the note",
        &["line", "separator", "hr", "rule"],
    ),
    insert("table", "Table", "Rows and columns", &["grid", "columns"]),
    insert(
        "image",
        "Image",
        "A picture from a file",
        &["photo", "picture"],
    ),
    insert(
        "file",
        "File",
        "Attach any file",
        &["attachment", "pdf", "document"],
    ),
    insert(
        "drawing",
        "Drawing",
        "Sketch with the pen",
        &["sketch", "pen", "draw"],
    ),
    insert(
        "formula",
        "Formula",
        "Math in LaTeX",
        &["math", "latex", "equation"],
    ),
    insert(
        "link",
        "Link",
        "A web address or another note",
        &["url", "web", "address"],
    ),
];

/// The query of a line that opens the menu: `/` followed by nothing or letters and digits
/// ("/che" → "che"). `None` for any other line.
pub fn slash_query(line: &str) -> Option<&str> {
    let query = line.strip_prefix('/')?;
    (query.chars().count() <= 20 && query.chars().all(char::is_alphanumeric)).then_some(query)
}

/// The commands matching `query` (any word of the label or a keyword starts with it, case
/// ignored): label matches first, in menu order.
pub fn slash_commands(query: &str) -> Vec<&'static SlashCommand> {
    let query = query.to_lowercase();
    if query.is_empty() {
        return SLASH_COMMANDS.iter().collect();
    }
    let in_label = |c: &SlashCommand| {
        c.label
            .to_lowercase()
            .split(' ')
            .any(|w| w.starts_with(&query))
    };
    let in_keywords = |c: &SlashCommand| c.keywords.iter().any(|k| k.starts_with(&query));
    let mut out: Vec<_> = SLASH_COMMANDS.iter().filter(|c| in_label(c)).collect();
    out.extend(
        SLASH_COMMANDS
            .iter()
            .filter(|c| !in_label(c) && in_keywords(c)),
    );
    out
}

/// The command with this id.
pub fn slash_command(id: &str) -> Option<&'static SlashCommand> {
    SLASH_COMMANDS.iter().find(|c| c.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(query: &str) -> Vec<&str> {
        slash_commands(query).iter().map(|c| c.id).collect()
    }

    #[test]
    fn queries() {
        assert_eq!(slash_query("/"), Some(""));
        assert_eq!(slash_query("/che"), Some("che"));
        assert_eq!(slash_query("/two words"), None);
        assert_eq!(slash_query("text /x"), None);
        assert_eq!(slash_query("/path/to"), None);
    }

    #[test]
    fn filtering() {
        assert_eq!(ids("").len(), SLASH_COMMANDS.len());
        assert_eq!(ids("che"), ["checklist"]);
        assert_eq!(ids("LIST"), ["bullet", "dashed", "numbered"]);
        // Label words first, then keywords: "todo" only by keyword.
        assert_eq!(ids("todo"), ["checklist"]);
        assert_eq!(ids("h2"), ["heading"]);
        assert_eq!(ids("d"), ["dashed", "divider", "drawing", "file"]);
        assert!(ids("zzz").is_empty());
        assert_eq!(slash_command("table").unwrap().label, "Table");
    }
}
