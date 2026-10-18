//! The note document model (spec/FORMAT.md, "Note document").

use serde::de::{self, Deserializer};
use serde::ser::{Error as _, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::text::utf16_len;

/// Current document format version.
pub const CURRENT_VERSION: i32 = 1;

/// Deepest nesting level of lists and quotes.
pub const MAX_INDENT: i32 = 6;

/// Random UUIDv4 string, used for every id so records can be created offline on any device.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

macro_rules! wire_enum {
    ($(#[$meta:meta])* $name:ident, fallback = $fallback:expr, { $($variant:ident = $wire:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn wire_name(self) -> &'static str {
                match self { $($name::$variant => $wire),+ }
            }

            pub fn from_wire_name(name: &str) -> Option<Self> {
                match name { $($wire => Some($name::$variant),)+ _ => None }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.wire_name())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let name = String::deserialize(d)?;
                let fallback: Option<$name> = $fallback;
                Self::from_wire_name(&name)
                    .or(fallback)
                    .ok_or_else(|| de::Error::custom(format!("unknown {} '{}'", stringify!($name), name)))
            }
        }
    };
}

wire_enum!(
    /// Paragraph style of a [`TextBlock`]. Unknown styles are read as [`BlockStyle::Body`].
    BlockStyle, fallback = Some(BlockStyle::Body), {
        Title = "title",
        Heading = "heading",
        Subheading = "subheading",
        Body = "body",
        Monospaced = "monospaced",
        Bullet = "bullet",
        Dashed = "dashed",
        Numbered = "numbered",
        Checklist = "checklist",
        Quote = "quote",
    }
);

impl Default for BlockStyle {
    fn default() -> Self {
        BlockStyle::Body
    }
}

impl BlockStyle {
    pub fn is_list(self) -> bool {
        matches!(self, BlockStyle::Bullet | BlockStyle::Dashed | BlockStyle::Numbered | BlockStyle::Checklist)
    }

    /// Level for collapsible sections (`title` 0 > `heading` 1 > `subheading` 2), `None` otherwise.
    pub fn heading_level(self) -> Option<u8> {
        match self {
            BlockStyle::Title => Some(0),
            BlockStyle::Heading => Some(1),
            BlockStyle::Subheading => Some(2),
            _ => None,
        }
    }

    /// Styles kept when pressing enter (the new line continues the list, quote or code).
    pub fn continues_on_enter(self) -> bool {
        self.is_list() || matches!(self, BlockStyle::Quote | BlockStyle::Monospaced)
    }
}

wire_enum!(
    /// Inline formatting. The declaration order is significant: it is the tie breaker when
    /// sorting spans and the nesting order of the Markdown export.
    Mark, fallback = None, {
        Bold = "bold",
        Italic = "italic",
        Underline = "underline",
        Strike = "strike",
        Code = "code",
        Highlight = "highlight",
        Link = "link",
        Mention = "mention",
    }
);

impl Mark {
    /// Marks that identify a whole thing (a link target, a person) rather than a style.
    pub fn is_atomic(self) -> bool {
        matches!(self, Mark::Link | Mark::Mention)
    }
}

/// A formatted range `[start, end)` in UTF-16 code units.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Span {
    pub start: i32,
    pub end: i32,
    #[serde(rename = "type")]
    pub mark: Mark,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl Span {
    pub fn new(start: i32, end: i32, mark: Mark, value: Option<String>) -> Self {
        Span { start, end, mark, value }
    }
}

/// Plain text plus formatted ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichText {
    #[serde(default)]
    pub text: String,
    #[serde(default, deserialize_with = "known_spans")]
    pub spans: Vec<Span>,
}

/// Reads a span list, dropping spans of unknown types (spec: "Unknown span types are dropped").
fn known_spans<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Span>, D::Error> {
    #[derive(Deserialize)]
    struct RawSpan {
        start: i32,
        end: i32,
        #[serde(rename = "type")]
        mark: String,
        #[serde(default)]
        value: Option<String>,
    }
    let raw = Vec::<RawSpan>::deserialize(d)?;
    Ok(raw
        .into_iter()
        .filter_map(|s| Mark::from_wire_name(&s.mark).map(|mark| Span { start: s.start, end: s.end, mark, value: s.value }))
        .collect())
}

impl RichText {
    pub fn plain(text: impl Into<String>) -> Self {
        RichText { text: text.into(), spans: Vec::new() }
    }

    /// Length in UTF-16 code units.
    pub fn len_utf16(&self) -> usize {
        utf16_len(&self.text)
    }

    pub fn is_blank(&self) -> bool {
        crate::text::is_blank(&self.text)
    }

    /// Sorted, clamped to the text, without empty spans, and with overlapping or touching spans
    /// of the same mark and value merged. Writers should store normalized spans.
    pub fn normalized(&self) -> RichText {
        if self.spans.is_empty() {
            return self.clone();
        }
        let len = self.len_utf16() as i32;
        // Group by (mark, value) in order of first appearance, like the reference implementation.
        let mut groups: Vec<((Mark, Option<String>), Vec<Span>)> = Vec::new();
        for span in &self.spans {
            let clamped = Span { start: span.start.clamp(0, len), end: span.end.clamp(0, len), ..span.clone() };
            if clamped.end <= clamped.start {
                continue;
            }
            let key = (clamped.mark, clamped.value.clone());
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, group)) => group.push(clamped),
                None => groups.push((key, vec![clamped])),
            }
        }
        let mut merged = Vec::with_capacity(self.spans.len());
        for (_, mut group) in groups {
            group.sort_by_key(|s| s.start);
            let mut out: Vec<Span> = Vec::with_capacity(group.len());
            for span in group {
                match out.last_mut() {
                    Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
                    _ => out.push(span),
                }
            }
            merged.extend(out);
        }
        merged.sort_by_key(|s| (s.start, s.end, s.mark));
        RichText { text: self.text.clone(), spans: merged }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextBlock {
    #[serde(default = "new_id")]
    pub id: String,
    #[serde(default)]
    pub style: BlockStyle,
    #[serde(default)]
    pub content: RichText,
    #[serde(default)]
    pub indent: i32,
    #[serde(default)]
    pub checked: bool,
    #[serde(default)]
    pub collapsed: bool,
}

impl TextBlock {
    pub fn new(style: BlockStyle, content: RichText) -> Self {
        TextBlock { id: new_id(), style, content, indent: 0, checked: false, collapsed: false }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableRow {
    #[serde(default = "new_id")]
    pub id: String,
    pub cells: Vec<RichText>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableBlock {
    #[serde(default = "new_id")]
    pub id: String,
    pub rows: Vec<TableRow>,
    #[serde(default)]
    pub header_row: bool,
}

impl TableBlock {
    pub fn column_count(&self) -> usize {
        self.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentBlock {
    #[serde(default = "new_id")]
    pub id: String,
    pub attachment_id: String,
    #[serde(default)]
    pub caption: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DividerBlock {
    #[serde(default = "new_id")]
    pub id: String,
}

/// A block type this version does not know. The complete JSON object (including `type`) is
/// kept and written back unchanged, so newer content survives older clients.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownBlock {
    pub id: String,
    pub block_type: String,
    pub raw: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Text(TextBlock),
    Table(TableBlock),
    Attachment(AttachmentBlock),
    Divider(DividerBlock),
    Unknown(UnknownBlock),
}

impl Block {
    pub fn id(&self) -> &str {
        match self {
            Block::Text(b) => &b.id,
            Block::Table(b) => &b.id,
            Block::Attachment(b) => &b.id,
            Block::Divider(b) => &b.id,
            Block::Unknown(b) => &b.id,
        }
    }

    pub fn as_text(&self) -> Option<&TextBlock> {
        match self {
            Block::Text(b) => Some(b),
            _ => None,
        }
    }

    /// The rich texts of this block that can carry spans (paragraph content or table cells).
    pub fn rich_texts(&self) -> Vec<&RichText> {
        match self {
            Block::Text(b) => vec![&b.content],
            Block::Table(b) => b.rows.iter().flat_map(|r| r.cells.iter()).collect(),
            _ => Vec::new(),
        }
    }
}

impl Serialize for Block {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let (kind, body) = match self {
            Block::Text(b) => ("text", serde_json::to_value(b)),
            Block::Table(b) => ("table", serde_json::to_value(b)),
            Block::Attachment(b) => ("attachment", serde_json::to_value(b)),
            Block::Divider(b) => ("divider", serde_json::to_value(b)),
            Block::Unknown(b) => return b.raw.serialize(s),
        };
        let Value::Object(fields) = body.map_err(S::Error::custom)? else {
            return Err(S::Error::custom("block did not serialize to an object"));
        };
        let mut out = Map::with_capacity(fields.len() + 1);
        out.insert("type".into(), Value::String(kind.into()));
        out.extend(fields);
        out.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Block {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut obj = Map::<String, Value>::deserialize(d)?;
        let kind = match obj.get("type") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Number(n)) => Some(n.to_string()),
            Some(Value::Bool(b)) => Some(b.to_string()),
            Some(_) => return Err(de::Error::custom("block type must be a string")),
        };
        let raw = obj.clone();
        obj.remove("type");
        let body = Value::Object(obj);
        let parsed = match kind.as_deref() {
            Some("text") => Block::Text(serde_json::from_value(body).map_err(de::Error::custom)?),
            Some("table") => Block::Table(serde_json::from_value(body).map_err(de::Error::custom)?),
            Some("attachment") => Block::Attachment(serde_json::from_value(body).map_err(de::Error::custom)?),
            Some("divider") => Block::Divider(serde_json::from_value(body).map_err(de::Error::custom)?),
            _ => {
                let id = match raw.get("id") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    Some(Value::Bool(b)) => b.to_string(),
                    _ => new_id(),
                };
                Block::Unknown(UnknownBlock { id, block_type: kind.unwrap_or_else(|| "unknown".into()), raw })
            }
        };
        Ok(parsed)
    }
}

fn current_version() -> i32 {
    CURRENT_VERSION
}

/// The content of a note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteDocument {
    #[serde(default = "current_version")]
    pub version: i32,
    #[serde(default)]
    pub blocks: Vec<Block>,
}

impl Default for NoteDocument {
    fn default() -> Self {
        NoteDocument { version: CURRENT_VERSION, blocks: Vec::new() }
    }
}

impl NoteDocument {
    pub fn new(blocks: Vec<Block>) -> Self {
        NoteDocument { version: CURRENT_VERSION, blocks }
    }

    /// A new empty note: a single title line.
    pub fn empty_note() -> Self {
        NoteDocument::new(vec![Block::Text(TextBlock::new(BlockStyle::Title, RichText::default()))])
    }

    /// One paragraph per line; the first line becomes the title.
    pub fn from_plain_text(text: &str) -> Self {
        let blocks = text
            .split('\n')
            .enumerate()
            .map(|(i, line)| {
                let style = if i == 0 { BlockStyle::Title } else { BlockStyle::Body };
                Block::Text(TextBlock::new(style, RichText::plain(line)))
            })
            .collect();
        NoteDocument::new(blocks)
    }

    /// Whether this client fully understands the document. Newer documents should be opened
    /// read-only (spec/FORMAT.md).
    pub fn is_supported_version(&self) -> bool {
        self.version <= CURRENT_VERSION
    }

    /// Copy with every rich text normalized.
    pub fn normalized(&self) -> NoteDocument {
        let blocks = self
            .blocks
            .iter()
            .map(|block| match block {
                Block::Text(b) => Block::Text(TextBlock { content: b.content.normalized(), ..b.clone() }),
                Block::Table(b) => Block::Table(TableBlock {
                    rows: b
                        .rows
                        .iter()
                        .map(|r| TableRow { id: r.id.clone(), cells: r.cells.iter().map(RichText::normalized).collect() })
                        .collect(),
                    ..b.clone()
                }),
                other => other.clone(),
            })
            .collect();
        NoteDocument { version: self.version, blocks }
    }

    /// Copy with attachment references rewritten, e.g. after importing under new ids.
    pub fn map_attachment_ids(&self, mut transform: impl FnMut(&str) -> String) -> NoteDocument {
        let blocks = self
            .blocks
            .iter()
            .map(|block| match block {
                Block::Attachment(b) => Block::Attachment(AttachmentBlock { attachment_id: transform(&b.attachment_id), ..b.clone() }),
                other => other.clone(),
            })
            .collect();
        NoteDocument { version: self.version, blocks }
    }
}
