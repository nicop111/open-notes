use std::collections::HashMap;

use crate::{Result, core};

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BlockStyle {
    Title,
    Heading,
    Subheading,
    Body,
    Monospaced,
    Bullet,
    Dashed,
    Numbered,
    Checklist,
    Quote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Highlight,
    Link,
    Mention,
    Math,
}

macro_rules! mirror_enum {
    ($ffi:ident, $core:path, [$($v:ident),+]) => {
        impl From<$core> for $ffi {
            fn from(v: $core) -> Self {
                match v { $(<$core>::$v => $ffi::$v),+ }
            }
        }
        impl From<$ffi> for $core {
            fn from(v: $ffi) -> Self {
                match v { $($ffi::$v => <$core>::$v),+ }
            }
        }
    };
}

mirror_enum!(
    BlockStyle,
    core::BlockStyle,
    [
        Title, Heading, Subheading, Body, Monospaced, Bullet, Dashed, Numbered, Checklist, Quote
    ]
);
mirror_enum!(
    Mark,
    core::Mark,
    [
        Bold, Italic, Underline, Strike, Code, Highlight, Link, Mention, Math
    ]
);

/// A formatted range `[start, end)` in UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Span {
    pub start: i32,
    pub end: i32,
    pub mark: Mark,
    pub value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RichText {
    pub text: String,
    pub spans: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TableRow {
    pub id: String,
    pub cells: Vec<RichText>,
}

/// How an image block was cut out of its original (FORMAT.md, "Cropped images").
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ImageCrop {
    pub source_id: String,
    /// x, y of top left, top right, bottom right, bottom left (8 values), in pixels of the
    /// upright original.
    pub corners: Vec<i64>,
}

impl From<core::ImageCrop> for ImageCrop {
    fn from(c: core::ImageCrop) -> Self {
        Self {
            source_id: c.source_id,
            corners: c.corners.iter().flatten().copied().collect(),
        }
    }
}

impl ImageCrop {
    fn corners(&self) -> Result<core::imaging::Corners> {
        corners(&self.corners)
    }
}

fn corners(values: &[i64]) -> Result<core::imaging::Corners> {
    match values {
        &[a, b, c, d, e, f, g, h] => Ok([[a, b], [c, d], [e, f], [g, h]]),
        _ => Err(crate::CoreError::InvalidData {
            details: "a crop needs 8 corner coordinates".into(),
        }),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Block {
    Text {
        id: String,
        style: BlockStyle,
        content: RichText,
        indent: i32,
        checked: bool,
        collapsed: bool,
    },
    Table {
        id: String,
        rows: Vec<TableRow>,
        header_row: bool,
    },
    Attachment {
        id: String,
        attachment_id: String,
        caption: String,
        width: Option<u32>,
        crop: Option<ImageCrop>,
    },
    Divider {
        id: String,
    },
    /// A block type this version does not know; `raw_json` is the complete object, written
    /// back unchanged.
    Unknown {
        id: String,
        block_type: String,
        raw_json: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct NoteDocument {
    pub version: i32,
    pub blocks: Vec<Block>,
    /// Per-note "sort checked items"; `None` follows the setting.
    pub sort_checked: Option<bool>,
}

impl From<core::Span> for Span {
    fn from(s: core::Span) -> Self {
        Span {
            start: s.start,
            end: s.end,
            mark: s.mark.into(),
            value: s.value,
        }
    }
}

impl From<Span> for core::Span {
    fn from(s: Span) -> Self {
        core::Span {
            start: s.start,
            end: s.end,
            mark: s.mark.into(),
            value: s.value,
        }
    }
}

impl From<core::RichText> for RichText {
    fn from(r: core::RichText) -> Self {
        RichText {
            text: r.text,
            spans: r.spans.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<RichText> for core::RichText {
    fn from(r: RichText) -> Self {
        core::RichText {
            text: r.text,
            spans: r.spans.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<core::Block> for Block {
    fn from(b: core::Block) -> Self {
        match b {
            core::Block::Text(t) => Block::Text {
                id: t.id,
                style: t.style.into(),
                content: t.content.into(),
                indent: t.indent,
                checked: t.checked,
                collapsed: t.collapsed,
            },
            core::Block::Table(t) => Block::Table {
                id: t.id,
                rows: t
                    .rows
                    .into_iter()
                    .map(|r| TableRow {
                        id: r.id,
                        cells: r.cells.into_iter().map(Into::into).collect(),
                    })
                    .collect(),
                header_row: t.header_row,
            },
            core::Block::Attachment(a) => Block::Attachment {
                id: a.id,
                attachment_id: a.attachment_id,
                caption: a.caption,
                width: a.width,
                crop: a.crop.map(Into::into),
            },
            core::Block::Divider(d) => Block::Divider { id: d.id },
            core::Block::Unknown(u) => Block::Unknown {
                id: u.id,
                block_type: u.block_type,
                raw_json: serde_json::Value::Object(u.raw).to_string(),
            },
        }
    }
}

impl TryFrom<Block> for core::Block {
    type Error = crate::CoreError;

    fn try_from(b: Block) -> Result<Self> {
        Ok(match b {
            Block::Text {
                id,
                style,
                content,
                indent,
                checked,
                collapsed,
            } => core::Block::Text(core::TextBlock {
                id,
                style: style.into(),
                content: content.into(),
                indent,
                checked,
                collapsed,
            }),
            Block::Table {
                id,
                rows,
                header_row,
            } => core::Block::Table(core::TableBlock {
                id,
                rows: rows
                    .into_iter()
                    .map(|r| core::TableRow {
                        id: r.id,
                        cells: r.cells.into_iter().map(Into::into).collect(),
                    })
                    .collect(),
                header_row,
            }),
            Block::Attachment {
                id,
                attachment_id,
                caption,
                width,
                crop,
            } => core::Block::Attachment(core::AttachmentBlock {
                id,
                attachment_id,
                caption,
                width,
                crop: match crop {
                    Some(c) => Some(core::ImageCrop {
                        corners: c.corners()?,
                        source_id: c.source_id,
                    }),
                    None => None,
                },
            }),
            Block::Divider { id } => core::Block::Divider(core::DividerBlock { id }),
            Block::Unknown {
                id,
                block_type,
                raw_json,
            } => {
                let raw = match serde_json::from_str(&raw_json)? {
                    serde_json::Value::Object(map) => map,
                    _ => {
                        return Err(crate::CoreError::InvalidData {
                            details: "unknown block JSON must be an object".into(),
                        });
                    }
                };
                core::Block::Unknown(core::UnknownBlock {
                    id,
                    block_type,
                    raw,
                })
            }
        })
    }
}

impl From<core::NoteDocument> for NoteDocument {
    fn from(d: core::NoteDocument) -> Self {
        NoteDocument {
            version: d.version,
            blocks: d.blocks.into_iter().map(Into::into).collect(),
            sort_checked: d.sort_checked,
        }
    }
}

impl TryFrom<NoteDocument> for core::NoteDocument {
    type Error = crate::CoreError;

    fn try_from(d: NoteDocument) -> Result<Self> {
        Ok(core::NoteDocument {
            version: d.version,
            blocks: d
                .blocks
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_>>()?,
            sort_checked: d.sort_checked,
        })
    }
}

/// Values derived from a document, computed in one call (e.g. for list columns and search).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DocumentInfo {
    pub title: String,
    pub preview: String,
    pub plain_text: String,
    pub tags: Vec<String>,
    pub mentions: Vec<String>,
    pub linked_note_ids: Vec<String>,
    pub attachment_ids: Vec<String>,
    pub checklist_done: u32,
    pub checklist_total: u32,
    pub is_empty: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ShortcutMatch {
    /// Length of the matched prefix in UTF-16 code units.
    pub prefix_length: u32,
    pub style: BlockStyle,
}

/// Reads a note document. Blank input yields a new empty note.
#[uniffi::export]
pub fn decode_document(json: String) -> Result<NoteDocument> {
    Ok(core::codec::decode_document(&json)?.into())
}

/// Writes a note document as JSON.
#[uniffi::export]
pub fn encode_document(document: NoteDocument) -> Result<String> {
    Ok(core::codec::encode_document(&document.try_into()?)?)
}

/// Copy with all spans normalized (sorted, clamped, merged).
#[uniffi::export]
pub fn normalize_document(document: NoteDocument) -> Result<NoteDocument> {
    let document: core::NoteDocument = document.try_into()?;
    Ok(document.normalized().into())
}

#[uniffi::export]
pub fn normalize_rich_text(text: RichText) -> RichText {
    core::RichText::from(text).normalized().into()
}

/// A new empty note: a single title line.
#[uniffi::export]
pub fn empty_note_document() -> NoteDocument {
    core::NoteDocument::empty_note().into()
}

/// One paragraph per line; the first line becomes the title.
#[uniffi::export]
pub fn document_from_plain_text(text: String) -> NoteDocument {
    core::NoteDocument::from_plain_text(&text).into()
}

#[uniffi::export]
pub fn document_info(document: NoteDocument, preview_length: u32) -> Result<DocumentInfo> {
    let d: core::NoteDocument = document.try_into()?;
    let (checklist_done, checklist_total) = d.checklist_progress();
    Ok(DocumentInfo {
        title: d.title(),
        preview: d.preview_text(preview_length as usize),
        plain_text: d.plain_text(),
        tags: d.tags(),
        mentions: d.mentions(),
        linked_note_ids: d.linked_note_ids(),
        attachment_ids: d.attachment_ids(),
        checklist_done,
        checklist_total,
        is_empty: d.is_empty(),
    })
}

/// `#tags` in a text: lower-cased, without `#`, in order of first appearance.
#[uniffi::export]
pub fn extract_tags(text: String) -> Vec<String> {
    core::derived::extract_tags(&text)
}

/// Number of each `numbered` paragraph, `None` for other blocks.
#[uniffi::export]
pub fn list_numbers(document: NoteDocument) -> Result<Vec<Option<u32>>> {
    let d: core::NoteDocument = document.try_into()?;
    Ok(core::structure::list_numbers(&d.blocks))
}

/// For each block, whether it is hidden inside a collapsed section.
#[uniffi::export]
pub fn hidden_by_collapse(document: NoteDocument) -> Result<Vec<bool>> {
    let d: core::NoteDocument = document.try_into()?;
    Ok(core::structure::hidden_by_collapse(&d.blocks))
}

#[uniffi::export]
pub fn number_label(number: u32, indent: i32) -> String {
    core::structure::number_label(number, indent)
}

#[uniffi::export]
pub fn match_markdown_shortcut(text: String) -> Option<ShortcutMatch> {
    core::structure::match_markdown_shortcut(&text).map(|(len, style)| ShortcutMatch {
        prefix_length: len as u32,
        style: style.into(),
    })
}

/// Markdown export. `attachment_names` maps attachment ids to file names for image links.
#[uniffi::export]
pub fn export_markdown(
    document: NoteDocument,
    attachment_names: HashMap<String, String>,
) -> Result<String> {
    let d: core::NoteDocument = document.try_into()?;
    Ok(core::markdown::export_markdown(&d, |id| {
        attachment_names.get(id).cloned()
    }))
}

#[uniffi::export]
pub fn note_link_url(note_id: String) -> String {
    core::derived::note_link_url(&note_id)
}

#[uniffi::export]
pub fn note_id_from_link(url: String) -> Option<String> {
    core::derived::note_id_from_link(&url).map(str::to_owned)
}

/// Size of a cropped image (FORMAT.md, "Cropped images"), as `[width, height]`.
#[uniffi::export]
pub fn crop_output_size(corners: Vec<i64>) -> Result<Vec<u32>> {
    let (w, h) = core::imaging::crop_output_size(&self::corners(&corners)?);
    Ok(vec![w, h])
}

/// Whether the 8 corner coordinates make a usable crop (convex, clockwise, not empty).
#[uniffi::export]
pub fn crop_corners_valid(corners: Vec<i64>) -> bool {
    self::corners(&corners).is_ok_and(|c| core::imaging::valid_corners(&c))
}
