//! Links in plain text (spec/FORMAT.md, "Links in text"): detecting web addresses so apps can
//! make them clickable, and "Cleanup links" – removing tracking parameters from addresses that
//! are pasted into a note or the clipboard.

use crate::text::utf16_len;

/// A web address found in text. `start`/`end` are UTF-16 offsets into the text, `url` is the
/// address to open (`www.` addresses get `https://`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedLink {
    pub start: usize,
    pub end: usize,
    pub url: String,
}

const PREFIXES: [&str; 3] = ["https://", "http://", "www."];

/// Characters that end an address.
fn ends_link(c: char) -> bool {
    crate::text::is_whitespace(c) || c.is_control() || matches!(c, '<' | '>' | '"' | '`')
}

/// Characters an address may not directly follow (so `user@www.x` or `a.www.x` aren't links).
fn joins_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '@')
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.is_char_boundary(prefix.len())
        && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Cuts trailing punctuation that belongs to the sentence, and closing brackets that were not
/// opened inside the address ("(see https://x.org/a)" → "https://x.org/a").
fn trim_end(candidate: &str) -> &str {
    let mut s = candidate;
    loop {
        let Some(last) = s.chars().last() else {
            return s;
        };
        let cut = match last {
            '.' | ',' | ':' | ';' | '!' | '?' | '\'' | '*' | '…' => true,
            ')' | ']' | '}' => {
                let open = match last {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                s.matches(last).count() > s.matches(open).count()
            }
            _ => false,
        };
        if !cut {
            return s;
        }
        s = &s[..s.len() - last.len_utf8()];
    }
}

/// All web addresses in `text`, in order.
pub fn detect_links(text: &str) -> Vec<DetectedLink> {
    let mut links = Vec::new();
    let mut previous: Option<char> = None;
    let mut iter = text.char_indices();
    while let Some((i, c)) = iter.next() {
        let rest = &text[i..];
        let prefix = PREFIXES
            .iter()
            .find(|p| starts_with_ignore_case(rest, p))
            .filter(|_| !previous.is_some_and(joins_word));
        let Some(prefix) = prefix else {
            previous = Some(c);
            continue;
        };
        let len = rest.find(ends_link).unwrap_or(rest.len());
        let candidate = trim_end(&rest[..len]);
        // Something has to follow the prefix, starting with a letter or digit.
        let valid = candidate.len() > prefix.len()
            && candidate[prefix.len()..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
        if !valid {
            previous = Some(c);
            continue;
        }
        let start = utf16_len(&text[..i]);
        let url = if prefix.starts_with("www") {
            format!("https://{candidate}")
        } else {
            candidate.to_owned()
        };
        links.push(DetectedLink {
            start,
            end: start + utf16_len(candidate),
            url,
        });
        // Continue after the address.
        let end = i + candidate.len();
        previous = candidate.chars().last();
        while iter.clone().next().is_some_and(|(j, _)| j < end) {
            iter.next();
        }
    }
    links
}

/// Query parameters that only track where a click came from, on every site. Names are compared
/// case-insensitively; `utm_*` is matched as a prefix.
const TRACKING_PARAMS: &[&str] = &[
    "fbclid",
    "gclid",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "msclkid",
    "yclid",
    "twclid",
    "ttclid",
    "li_fat_id",
    "mc_cid",
    "mc_eid",
    "igshid",
    "igsh",
    "_hsenc",
    "_hsmi",
    "__hssc",
    "__hstc",
    "__hsfp",
    "hsctatracking",
    "mkt_tok",
    "oly_anon_id",
    "oly_enc_id",
    "rb_clickid",
    "s_cid",
    "vero_id",
    "vero_conv",
    "wickedid",
    "_openstat",
    "ref_src",
    "ref_url",
    "srsltid",
    "epik",
];

/// Parameters that track only on some sites: (site, parameters). A site matches its domain and
/// subdomains; `amazon` matches any host with a label `amazon` (amazon.de, www.amazon.co.uk).
const SITE_PARAMS: &[(&str, &[&str])] = &[
    ("youtube.com", &["si", "feature", "pp"]),
    ("youtu.be", &["si", "feature"]),
    ("spotify.com", &["si", "context"]),
    ("x.com", &["s", "t"]),
    ("twitter.com", &["s", "t"]),
    ("instagram.com", &["igsh", "igshid", "img_index"]),
    (
        "tiktok.com",
        &["_r", "_t", "is_from_webapp", "sender_device"],
    ),
    ("linkedin.com", &["trk", "trackingid", "lipi", "rcm"]),
    ("reddit.com", &["share_id", "rdt"]),
    (
        "amazon",
        &[
            "ref",
            "ref_",
            "_encoding",
            "content-id",
            "psc",
            "qid",
            "sr",
            "sprefix",
            "crid",
            "dib",
            "dib_tag",
            "th",
        ],
    ),
];

/// Prefixes of site parameters (Amazon's `pd_rd_*` / `pf_rd_*`).
const SITE_PREFIXES: &[(&str, &[&str])] = &[("amazon", &["pd_rd_", "pf_rd_"])];

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?;
    Some(host.to_ascii_lowercase())
}

fn site_matches(host: &str, site: &str) -> bool {
    if site == "amazon" {
        host.split('.').any(|label| label == "amazon")
    } else {
        host == site || host.ends_with(&format!(".{site}"))
    }
}

fn is_tracking(name: &str, host: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if name.starts_with("utm_") || TRACKING_PARAMS.contains(&name.as_str()) {
        return true;
    }
    let site_param = SITE_PARAMS
        .iter()
        .any(|(site, params)| site_matches(host, site) && params.contains(&name.as_str()));
    site_param
        || SITE_PREFIXES.iter().any(|(site, prefixes)| {
            site_matches(host, site) && prefixes.iter().any(|p| name.starts_with(p))
        })
}

/// The address without its tracking parameters (and Amazon's `/ref=…` path segment). Anything
/// that is not an `http`/`https` address comes back unchanged; the rest of the address is kept
/// exactly as it was (no re-encoding), including the fragment.
pub fn clean_url(url: &str) -> String {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return url.to_owned();
    }
    let Some(host) = host_of(url) else {
        return url.to_owned();
    };
    let (main, fragment) = match url.find('#') {
        Some(i) => url.split_at(i),
        None => (url, ""),
    };
    let (path, query) = match main.find('?') {
        Some(i) => (&main[..i], Some(&main[i + 1..])),
        None => (main, None),
    };
    let mut path = path.to_owned();
    if site_matches(&host, "amazon")
        && let Some(i) = path.find("/ref=")
    {
        // "/dp/B0…/ref=sr_1_3" → "/dp/B0…"
        let end = path[i + 1..].find('/').map_or(path.len(), |j| i + 1 + j);
        path.replace_range(i..end, "");
    }
    let mut out = path;
    if let Some(query) = query {
        let kept: Vec<&str> = query
            .split('&')
            .filter(|part| {
                let name = part.split('=').next().unwrap_or("");
                !part.is_empty() && !is_tracking(name, &host)
            })
            .collect();
        if !kept.is_empty() {
            out.push('?');
            out.push_str(&kept.join("&"));
        }
    }
    out.push_str(fragment);
    out
}

/// `text` with every detected address cleaned ([`clean_url`]); used when text is pasted.
pub fn clean_links_in_text(text: &str) -> String {
    let links = detect_links(text);
    if links.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for link in links {
        let start = crate::text::byte_index(text, link.start);
        let end = crate::text::byte_index(text, link.end);
        out.push_str(&text[last..start]);
        let original = &text[start..end];
        let cleaned = clean_url(&link.url);
        // `www.` addresses stay without the scheme the detection added.
        let cleaned = if original.len() < link.url.len() {
            cleaned
                .strip_prefix("https://")
                .map(str::to_owned)
                .unwrap_or(cleaned)
        } else {
            cleaned
        };
        out.push_str(&cleaned);
        last = end;
    }
    out.push_str(&text[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(usize, usize, String)> {
        detect_links(text)
            .into_iter()
            .map(|l| (l.start, l.end, l.url))
            .collect()
    }

    #[test]
    fn detects_addresses_in_sentences() {
        assert_eq!(
            found("See https://example.org/a_(b). And www.test.de!"),
            vec![
                (4, 29, "https://example.org/a_(b)".into()),
                (35, 46, "https://www.test.de".into()),
            ]
        );
        assert_eq!(
            found("(https://x.org/y)"),
            vec![(1, 16, "https://x.org/y".into())]
        );
        assert!(found("mail me: ann@www.example.org, http:// nothing").is_empty());
    }

    #[test]
    fn offsets_are_utf16() {
        assert_eq!(found("😀 http://a.b"), vec![(3, 13, "http://a.b".into())]);
    }

    #[test]
    fn cleans_tracking_parameters() {
        assert_eq!(
            clean_url("https://ex.org/p?id=3&utm_source=x&UTM_Medium=y&fbclid=z#top"),
            "https://ex.org/p?id=3#top"
        );
        assert_eq!(
            clean_url("https://youtu.be/abc?si=XYZ&t=42"),
            "https://youtu.be/abc?t=42"
        );
        assert_eq!(
            clean_url(
                "https://www.amazon.de/Some-Thing/dp/B0ABC/ref=sr_1_3?keywords=k&qid=1&sr=8-3"
            ),
            "https://www.amazon.de/Some-Thing/dp/B0ABC?keywords=k"
        );
        // Site parameters only apply to their site.
        assert_eq!(
            clean_url("https://ex.org/?s=search"),
            "https://ex.org/?s=search"
        );
        assert_eq!(
            clean_url("mailto:a@b.c?utm_source=x"),
            "mailto:a@b.c?utm_source=x"
        );
    }

    #[test]
    fn cleans_links_inside_text() {
        assert_eq!(
            clean_links_in_text("look www.x.com/?utm_campaign=a and https://y.org?gclid=1."),
            "look www.x.com/ and https://y.org."
        );
    }
}
