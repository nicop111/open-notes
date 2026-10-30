//! Files in notes and on the clipboard (FORMAT.md, "Files"; decision 0018): the size limit and
//! text previews.

use opennotes_core::files;

/// Largest file in bytes (100 MiB).
#[uniffi::export]
pub fn max_file_bytes() -> u64 {
    files::MAX_FILE_BYTES
}

/// Whether previews show the file as text (by MIME type, then name or extension).
#[uniffi::export]
pub fn is_text_file(mime_type: String, file_name: String) -> bool {
    files::is_text_file(&mime_type, &file_name)
}

/// What a preview shows of a text file.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TextPreview {
    pub text: String,
    /// Only the beginning (1 MiB) is shown.
    pub truncated: bool,
}

/// The text of a text file's bytes, `None` if they are not UTF-8 text.
#[uniffi::export]
pub fn text_preview(bytes: Vec<u8>) -> Option<TextPreview> {
    files::text_preview(&bytes).map(|p| TextPreview {
        text: p.text,
        truncated: p.truncated,
    })
}
