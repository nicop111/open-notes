//! Links in plain text: detection for clickable addresses and "Cleanup links".

use opennotes_core::links;

/// A web address in text: UTF-16 offsets and the address to open.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DetectedLink {
    pub start: u32,
    pub end: u32,
    pub url: String,
}

/// All web addresses in `text` (`www.` addresses get `https://` in `url`).
#[uniffi::export]
pub fn detect_links(text: String) -> Vec<DetectedLink> {
    links::detect_links(&text)
        .into_iter()
        .map(|l| DetectedLink {
            start: l.start as u32,
            end: l.end as u32,
            url: l.url,
        })
        .collect()
}

/// The address without tracking parameters.
#[uniffi::export]
pub fn clean_url(url: String) -> String {
    links::clean_url(&url)
}

/// `text` with every address in it cleaned (for pasting).
#[uniffi::export]
pub fn clean_links_in_text(text: String) -> String {
    links::clean_links_in_text(&text)
}
