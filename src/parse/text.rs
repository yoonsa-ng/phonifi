//! Small values that appear in more than one section.

use crate::model::Band;
use std::net::IpAddr;

const MAX_NAME: usize = 64;

/// A name, model or kind: one clean line. `None` when it says nothing.
pub fn name(raw: &str) -> Option<String> {
    let clean: String =
        raw.chars().filter(|c| !invisible(*c)).skip_while(|c| c.is_whitespace()).take(MAX_NAME).collect();
    let clean = clean.trim_end();
    let nothing = ["", "unknown", "none", "null", "*"].iter().any(|n| clean.eq_ignore_ascii_case(n));
    (!nothing).then(|| clean.to_string())
}

/// Control characters, and the marks that turn text around or break lines.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// `Jane&#39;s &amp; Co` as it was meant. The router and many devices write
/// names the way a web page would.
pub fn unescape(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let code = rest.char_indices().take(10).find(|c| c.1 == ';').map(|c| &rest[1..c.0]);
        let meant = code.and_then(|code| match code {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => {
                let n = code.strip_prefix('#')?;
                let n = n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok());
                char::from_u32(n?)
            }
        });
        let length = meant.and(code).map_or(1, |code| code.len() + 2);
        out.push(meant.unwrap_or('&'));
        rest = &rest[length..];
    }
    out + rest
}

pub fn ip(raw: &str) -> Option<String> {
    raw.trim().parse::<IpAddr>().ok().filter(|ip| !ip.is_unspecified()).map(|ip| ip.to_string())
}

/// `HH:MM:SS` as seconds. Hours can exceed 99.
pub fn hms(raw: &str) -> Option<u64> {
    let mut parts = raw.trim().split(':').map(|p| {
        let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
        p.parse::<u32>().ok().filter(|_| digits).map(u64::from)
    });
    let (h, m, s) = (parts.next()??, parts.next()??, parts.next()??);
    (parts.next().is_none() && m < 60 && s < 60).then_some(h * 3600 + m * 60 + s)
}

/// From `2.4G Wireless1`, `5G` and similar.
pub fn band(raw: &str) -> Option<Band> {
    let raw = raw.trim_start();
    if raw.starts_with("2.4G") {
        Some(Band::G24)
    } else if raw.starts_with("5G") {
        Some(Band::G5)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_codes_are_decoded_once() {
        for (raw, meant) in [
            ("Jane&#39;s &amp; Co", "Jane's & Co"),
            ("Mini &#40;2&#41;", "Mini (2)"),
            ("&#x27;&lt;b&gt;&quot;", "'<b>\""),
            ("&amp;lt;", "&lt;"),
            ("Lamps & Blinds", "Lamps & Blinds"),
            ("&; &# &#; &#99999999; &#xd800; &nope; &", "&; &# &#; &#99999999; &#xd800; &nope; &"),
            ("書&斎;", "書&斎;"),
            ("", ""),
        ] {
            assert_eq!(unescape(raw), meant, "{raw}");
        }
    }

    #[test]
    fn names_are_cleaned_and_capped() {
        assert_eq!(name("  Desk\u{7}top\r\n ").as_deref(), Some("Desktop"));
        assert_eq!(name("\u{202e}gnp.exe").as_deref(), Some("gnp.exe"));
        assert_eq!(name(&"é".repeat(500)).unwrap().chars().count(), 64);
        assert_eq!(name("NONE of them").as_deref(), Some("NONE of them"));
        for nothing in ["", " \t", "\0", "Unknown", "unknown ", "*"] {
            assert_eq!(name(nothing), None, "{nothing:?}");
        }
    }

    #[test]
    fn times() {
        assert_eq!(hms("00:35:10"), Some(2110));
        assert_eq!(hms("121:00:09"), Some(435609));
        for bad in ["", "1:2", "00:60:00", "00:00:60", "1:2:3:4", "+1:00:00", "00:00:5e", "99999999999:00:00"] {
            assert_eq!(hms(bad), None, "{bad}");
        }
    }

    #[test]
    fn addresses() {
        assert_eq!(ip(" 192.168.50.7 ").as_deref(), Some("192.168.50.7"));
        for bad in ["", "0.0.0.0", "192.168.50", "192.168.50.700", "<b>"] {
            assert_eq!(ip(bad), None, "{bad}");
        }
    }
}
