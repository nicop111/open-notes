//! String helpers with the exact semantics the format relies on.
//!
//! Span offsets are UTF-16 code units (spec/FORMAT.md), while Rust strings are UTF-8, so every
//! offset based operation goes through these helpers. Whitespace follows the definition the
//! reference implementation used (Kotlin's `Char.isWhitespace`), so titles and previews are
//! identical on every platform.

/// Kotlin's `Char.isWhitespace`: Unicode space separators (Zs, Zl, Zp, including no-break
/// spaces) plus the ASCII controls `\t \n \v \f \r` and U+001C..U+001F. Unlike Rust's
/// `char::is_whitespace`, U+0085 (NEL) is *not* whitespace.
pub fn is_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{d}'
            | '\u{1c}'..='\u{20}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

/// Group of a note in a list sorted by title: the upper-cased first letter of the title, or `#`
/// for titles that start with something else (digits, symbols, emoji) or are empty.
pub fn title_group(title: &str) -> String {
    match trim(title).chars().next() {
        Some(c) if c.is_alphabetic() => c.to_uppercase().collect(),
        _ => "#".into(),
    }
}

pub fn is_blank(s: &str) -> bool {
    s.chars().all(is_whitespace)
}

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_whitespace)
}

pub fn trim_end(s: &str) -> &str {
    s.trim_end_matches(is_whitespace)
}

/// Length in UTF-16 code units.
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Byte index of the UTF-16 offset `offset`, clamped to the string. An offset inside a
/// surrogate pair (which a valid span never has) snaps to the start of that character.
pub fn byte_index(s: &str, offset: usize) -> usize {
    let mut units = 0;
    for (index, c) in s.char_indices() {
        let next = units + c.len_utf16();
        if next > offset {
            return index;
        }
        units = next;
    }
    s.len()
}

/// The substring between two UTF-16 offsets (clamped, snapped to character boundaries).
pub fn slice_utf16(s: &str, start: usize, end: usize) -> &str {
    let a = byte_index(s, start);
    let b = byte_index(s, end).max(a);
    &s[a..b]
}

/// The first `max` UTF-16 code units, never splitting a surrogate pair.
pub fn take_utf16(s: &str, max: usize) -> &str {
    &s[..byte_index(s, max)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_groups() {
        assert_eq!(title_group("  apple pie"), "A");
        assert_eq!(title_group("Über"), "Ü");
        assert_eq!(title_group("2024 plans"), "#");
        assert_eq!(title_group("😀 fun"), "#");
        assert_eq!(title_group(""), "#");
    }

    #[test]
    fn utf16_offsets() {
        let s = "😀 café";
        assert_eq!(utf16_len(s), 7);
        assert_eq!(slice_utf16(s, 0, 2), "😀");
        assert_eq!(slice_utf16(s, 3, 7), "café");
        assert_eq!(slice_utf16(s, 1, 3), "😀 "); // inside the pair snaps back to its start
        assert_eq!(take_utf16(s, 1), "");
        assert_eq!(slice_utf16(s, 5, 99), "fé");
    }

    #[test]
    fn kotlin_whitespace() {
        assert!(is_whitespace('\u{a0}'));
        assert!(is_whitespace('\u{1f}'));
        assert!(!is_whitespace('\u{85}'));
        assert!(!is_whitespace('\u{200b}'));
        assert_eq!(trim("\u{a0} x \t"), "x");
    }
}
