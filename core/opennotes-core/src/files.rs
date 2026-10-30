//! Files in notes and on the clipboard (spec/FORMAT.md, "Files"; decision 0018): the size limit
//! and which files previews show as text.

/// Largest file (attachment or clip file) in bytes: 100 MiB, the server's default blob limit.
pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;

/// Largest text file that downloads by itself when its preview opens (decision 0019): 100 KiB.
pub const PREVIEW_DOWNLOAD_BYTES: u64 = 100 * 1024;

/// Most bytes of a text file a preview shows.
pub const TEXT_PREVIEW_BYTES: usize = 1024 * 1024;

/// Whether a file of `byte_size` bytes may be added.
pub fn is_allowed_size(byte_size: u64) -> bool {
    byte_size <= MAX_FILE_BYTES
}

/// MIME types outside `text/*` that hold text.
const TEXT_MIME_TYPES: [&str; 16] = [
    "application/json",
    "application/ld+json",
    "application/x-ndjson",
    "application/xml",
    "application/javascript",
    "application/x-javascript",
    "application/ecmascript",
    "application/x-sh",
    "application/x-shellscript",
    "application/yaml",
    "application/x-yaml",
    "application/toml",
    "application/sql",
    "application/x-subrip",
    "application/x-tex",
    "image/svg+xml",
];

/// File name extensions (lower case) of text files, for files with a generic MIME type.
const TEXT_EXTENSIONS: [&str; 62] = [
    "txt",
    "text",
    "md",
    "markdown",
    "rst",
    "adoc",
    "org",
    "csv",
    "tsv",
    "json",
    "jsonl",
    "ndjson",
    "xml",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "properties",
    "env",
    "log",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "bat",
    "py",
    "rs",
    "kt",
    "kts",
    "java",
    "gradle",
    "js",
    "mjs",
    "ts",
    "tsx",
    "jsx",
    "c",
    "h",
    "cpp",
    "hpp",
    "cc",
    "cs",
    "go",
    "rb",
    "php",
    "swift",
    "lua",
    "pl",
    "r",
    "sql",
    "html",
    "htm",
    "css",
    "scss",
    "svg",
    "srt",
    "vtt",
    "tex",
    "diff",
];

/// File names without an extension that are text.
const TEXT_NAMES: [&str; 8] = [
    "readme",
    "license",
    "makefile",
    "dockerfile",
    "justfile",
    ".gitignore",
    ".env",
    ".editorconfig",
];

/// Whether a file is a text file by its type: a `text/*` MIME type, a known text type (also
/// `+json` / `+xml` suffixes), or – for any other type – a known text file name or extension.
/// Previews still check the content with [`text_preview`].
pub fn is_text_file(mime_type: &str, file_name: &str) -> bool {
    let mime = mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if mime.starts_with("text/")
        || TEXT_MIME_TYPES.contains(&mime.as_str())
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
    {
        return true;
    }
    let name = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    if TEXT_NAMES.contains(&name.as_str()) {
        return true;
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => TEXT_EXTENSIONS.contains(&ext),
        _ => false,
    }
}

/// Whether opening the preview downloads the file by itself (decision 0019): text files up to
/// [`PREVIEW_DOWNLOAD_BYTES`]. Other files wait for "Download".
pub fn downloads_for_preview(mime_type: &str, file_name: &str, byte_size: u64) -> bool {
    byte_size <= PREVIEW_DOWNLOAD_BYTES && is_text_file(mime_type, file_name)
}

/// What a preview shows of a text file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextPreview {
    pub text: String,
    /// The file is longer than [`TEXT_PREVIEW_BYTES`]; `text` is its beginning.
    pub truncated: bool,
}

/// The text of a text file's `bytes` (at most [`TEXT_PREVIEW_BYTES`], cut at a character
/// boundary, a UTF-8 byte order mark removed), or `None` if they are not UTF-8 text (invalid
/// UTF-8 or a NUL character). Line endings stay as they are.
pub fn text_preview(bytes: &[u8]) -> Option<TextPreview> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let truncated = bytes.len() > TEXT_PREVIEW_BYTES;
    let head = &bytes[..bytes.len().min(TEXT_PREVIEW_BYTES)];
    let text = match std::str::from_utf8(head) {
        Ok(text) => text,
        // A cut through a character at the end is fine; anything else is not UTF-8.
        Err(e) if truncated && e.error_len().is_none() => {
            std::str::from_utf8(&head[..e.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    if text.contains('\0') {
        return None;
    }
    Some(TextPreview {
        text: text.to_owned(),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_limit() {
        assert!(is_allowed_size(MAX_FILE_BYTES));
        assert!(!is_allowed_size(MAX_FILE_BYTES + 1));
    }

    #[test]
    fn text_files_by_type_and_name() {
        assert!(is_text_file("text/plain; charset=utf-8", "a.bin"));
        assert!(is_text_file("application/vnd.api+json", "x"));
        assert!(is_text_file("application/octet-stream", "notes.MD"));
        assert!(is_text_file("", "Makefile"));
        assert!(!is_text_file("application/pdf", "a.pdf"));
        assert!(!is_text_file("application/octet-stream", ".md"));
        assert!(!is_text_file("image/png", "a.png"));
    }

    #[test]
    fn small_text_files_download_for_the_preview() {
        assert!(downloads_for_preview("text/plain", "a.txt", PREVIEW_DOWNLOAD_BYTES));
        assert!(!downloads_for_preview("text/plain", "a.txt", PREVIEW_DOWNLOAD_BYTES + 1));
        assert!(!downloads_for_preview("application/pdf", "a.pdf", 10));
    }

    #[test]
    fn previews_check_the_content() {
        assert_eq!(text_preview(b"\xEF\xBB\xBFhi\r\n").unwrap().text, "hi\r\n");
        assert!(text_preview(b"a\0b").is_none());
        assert!(text_preview(&[0xff, 0xfe]).is_none());
        let mut long = vec![b'a'; TEXT_PREVIEW_BYTES - 1];
        long.extend("é".as_bytes());
        let preview = text_preview(&long).unwrap();
        assert!(preview.truncated);
        assert_eq!(preview.text.len(), TEXT_PREVIEW_BYTES - 1);
    }
}
