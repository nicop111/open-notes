//! Validation rules for names that appear on the wire (spec/SYNC.md).

/// Record type names known to v1. Others are valid on the wire but kept unapplied by clients.
pub mod record_type {
    pub const FOLDER: &str = "folder";
    pub const NOTE: &str = "note";
    pub const ATTACHMENT: &str = "attachment";
    pub const SMART_FOLDER: &str = "smartFolder";
    pub const CLIP: &str = "clip";
    pub const SETTINGS: &str = "settings";
    pub const ALL: [&str; 6] = [FOLDER, NOTE, ATTACHMENT, SMART_FOLDER, CLIP, SETTINGS];
}

/// 1–32 ASCII letters.
pub fn is_valid_record_type(name: &str) -> bool {
    (1..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphabetic())
}

/// 1–128 characters from `A–Z a–z 0–9 - _ .` (also used for blob ids). `.` and `..` alone are
/// refused so ids are safe as file names.
pub fn is_valid_record_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id != "."
        && id != ".."
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Trimmed and lower-cased; `None` if empty, longer than 64 characters or containing control
/// characters.
pub fn normalize_username(username: &str) -> Option<String> {
    let name = opennotes_core::text::trim(username).to_lowercase();
    let len = name.chars().count();
    ((1..=64).contains(&len) && !name.chars().any(char::is_control)).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_types() {
        assert!(is_valid_record_id("5d1f8a8e-3c2b-4f7a-9e61-0b2d4c6e8f10"));
        assert!(!is_valid_record_id(""));
        assert!(!is_valid_record_id(".."));
        assert!(!is_valid_record_id("a/b"));
        assert!(!is_valid_record_id(&"x".repeat(129)));
        assert!(is_valid_record_type("smartFolder"));
        assert!(!is_valid_record_type("smart_folder"));
    }

    #[test]
    fn usernames() {
        assert_eq!(normalize_username("  Alice "), Some("alice".into()));
        assert_eq!(normalize_username("   "), None);
        assert_eq!(normalize_username("a\u{7}b"), None);
        assert_eq!(normalize_username("ÄÖ"), Some("äö".into()));
    }
}
