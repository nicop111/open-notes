//! Smart folders: saved filters evaluated on each device (spec/FORMAT.md, "Smart folder").

use serde::{Deserialize, Deserializer, Serialize, Serializer};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Relative date range. Unknown values written by newer clients are read as "not set".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DateFilter {
    Today,
    Last7Days,
    Last30Days,
    LastYear,
}

impl DateFilter {
    pub fn days(self) -> i64 {
        match self {
            DateFilter::Today => 1,
            DateFilter::Last7Days => 7,
            DateFilter::Last30Days => 30,
            DateFilter::LastYear => 365,
        }
    }

    pub fn wire_name(self) -> &'static str {
        match self {
            DateFilter::Today => "today",
            DateFilter::Last7Days => "7d",
            DateFilter::Last30Days => "30d",
            DateFilter::LastYear => "365d",
        }
    }

    pub fn from_wire_name(name: &str) -> Option<Self> {
        [
            DateFilter::Today,
            DateFilter::Last7Days,
            DateFilter::Last30Days,
            DateFilter::LastYear,
        ]
        .into_iter()
        .find(|d| d.wire_name() == name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TagMatch {
    #[default]
    Any,
    All,
}

impl Serialize for TagMatch {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            TagMatch::Any => "any",
            TagMatch::All => "all",
        })
    }
}

impl<'de> Deserialize<'de> for TagMatch {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(if String::deserialize(d)? == "all" {
            TagMatch::All
        } else {
            TagMatch::Any
        })
    }
}

fn serialize_date<S: Serializer>(value: &Option<DateFilter>, s: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(d) => s.serialize_str(d.wire_name()),
        None => s.serialize_none(),
    }
}

fn deserialize_date<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateFilter>, D::Error> {
    Ok(Option::<String>::deserialize(d)?
        .as_deref()
        .and_then(DateFilter::from_wire_name))
}

/// Criteria of a smart folder. Every criterion that is set must match; an empty filter
/// matches every note.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartFilter {
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub tag_match: TagMatch,
    #[serde(
        default,
        serialize_with = "serialize_date",
        deserialize_with = "deserialize_date",
        skip_serializing_if = "Option::is_none"
    )]
    pub edited: Option<DateFilter>,
    #[serde(
        default,
        serialize_with = "serialize_date",
        deserialize_with = "deserialize_date",
        skip_serializing_if = "Option::is_none"
    )]
    pub created: Option<DateFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_checklist: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_attachments: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_mentions: Option<bool>,
    /// Restrict to these folders; `""` stands for the default "Notes" folder.
    #[serde(default)]
    pub folder_ids: Vec<String>,
}

/// The facts about a note a filter looks at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilterCandidate {
    pub folder_id: Option<String>,
    /// Lower-cased tags, as returned by `NoteDocument::tags`.
    pub tags: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub has_checklist: bool,
    pub has_attachments: bool,
    pub pinned: bool,
    pub has_mentions: bool,
}

impl SmartFilter {
    pub fn matches(&self, note: &FilterCandidate, now: i64) -> bool {
        if !self.tags.is_empty() {
            let mut wanted = self.tags.iter().map(|t| t.to_lowercase());
            let has = |t: String| note.tags.contains(&t);
            let ok = match self.tag_match {
                TagMatch::All => wanted.all(has),
                TagMatch::Any => wanted.any(has),
            };
            if !ok {
                return false;
            }
        }
        if self
            .edited
            .is_some_and(|d| note.updated_at < now - d.days() * DAY_MS)
        {
            return false;
        }
        if self
            .created
            .is_some_and(|d| note.created_at < now - d.days() * DAY_MS)
        {
            return false;
        }
        let differs = |wanted: Option<bool>, actual: bool| wanted.is_some_and(|w| w != actual);
        if differs(self.has_checklist, note.has_checklist)
            || differs(self.has_attachments, note.has_attachments)
            || differs(self.pinned, note.pinned)
            || differs(self.has_mentions, note.has_mentions)
        {
            return false;
        }
        if !self.folder_ids.is_empty() {
            let folder = note.folder_id.as_deref().unwrap_or("");
            if !self.folder_ids.iter().any(|f| f == folder) {
                return false;
            }
        }
        true
    }
}
