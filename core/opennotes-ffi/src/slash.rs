//! The slash menu (core `slash`): typing `/` on an empty line offers these commands.

use opennotes_core::slash;

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SlashCommandInfo {
    /// Stable id the editor applies (`title`, `checklist`, `table` …).
    pub id: String,
    pub label: String,
    pub description: String,
    /// The block style's wire name for style commands (`checklist`, `heading` …), `None` for
    /// things to insert.
    pub style: Option<String>,
}

/// The menu's query for a line ("/che" → "che"); `None` if the line doesn't open the menu.
#[uniffi::export]
pub fn slash_query(line: String) -> Option<String> {
    slash::slash_query(&line).map(str::to_owned)
}

/// The commands matching a query, in menu order.
#[uniffi::export]
pub fn slash_commands(query: String) -> Vec<SlashCommandInfo> {
    slash::slash_commands(&query)
        .into_iter()
        .map(|c| SlashCommandInfo {
            id: c.id.to_owned(),
            label: c.label.to_owned(),
            description: c.description.to_owned(),
            style: match c.action {
                slash::SlashAction::Style(style) => Some(style.wire_name().to_owned()),
                slash::SlashAction::Insert => None,
            },
        })
        .collect()
}
