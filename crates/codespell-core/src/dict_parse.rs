//! Dictionary line parsing, shared verbatim between `build.rs` (which bakes the
//! builtin dictionaries into static tables) and the runtime (which parses
//! `-D` custom dictionaries).
//!
//! This mirrors `codespell_lib/_spellchecker.py` exactly:
//!
//! ```python
//! [key, data] = line.split("->")
//! key = key.lower(); data = data.lower()
//! if key not in ignore_words: add_misspelling(key, data, misspellings)
//! for x, table in translate_tables:      # ("'", "’")
//!     if x in key:
//!         alt_key = key.translate(table); alt_data = data.translate(table)
//!         if alt_key not in ignore_words: add_misspelling(alt_key, alt_data, ...)
//! ```
//!
//! and `add_misspelling`:
//!
//! ```python
//! data = data.strip()
//! if "," in data:
//!     fix = False
//!     data, reason = data.rsplit(",", 1)
//!     reason = reason.lstrip()
//! else:
//!     fix = True; reason = ""
//! ```
//!
//! A trailing comma therefore means "a fix exists but must never be applied
//! automatically"; anything after the last comma is a human-readable reason.

/// A dictionary entry after parsing. Owned so it can be produced by `build.rs`
/// and by the runtime custom-dictionary loader alike.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryOwned {
    pub key: String,
    pub data: String,
    /// False for entries whose value ends in a comma: reported, never applied.
    pub fix: bool,
    pub reason: String,
}

/// Why a line could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The apostrophe translation table from `_spellchecker.alt_chars`.
const ALT_CHARS: (&str, &str) = ("'", "\u{2019}");

/// True when `line` is a comment or blank, which upstream dictionary files do not
/// contain but the loader tolerates so that hand-written files behave predictably.
fn is_ignorable(line: &str) -> bool {
    let t = line.trim();
    t.is_empty()
}

/// Parse one dictionary line into its key and entry, applying the apostrophe
/// variant expansion. Returns `Ok(None)` for lines that carry no entry.
///
/// # Errors
/// The line does not contain exactly one `->` separator.
///
/// `line` must not carry a trailing newline (callers strip it).
pub fn parse_line(line: &str) -> Result<Option<(EntryOwned, Option<EntryOwned>)>, ParseError> {
    if is_ignorable(line) {
        return Ok(None);
    }
    let mut parts = line.split("->");
    let key = match (parts.next(), parts.next(), parts.next()) {
        (Some(k), Some(d), None) => (k.to_lowercase(), d.to_lowercase()),
        _ => {
            return Err(ParseError(format!(
                "dictionary line must contain exactly one '->': {line:?}"
            )))
        }
    };
    let (key, data) = key;
    let primary = make_entry(key.clone(), &data);

    // "generate alternative misspellings/fixes" -- only when the key contains a
    // straight apostrophe, and the substitution is applied to the fix as well.
    let alt = if key.contains(ALT_CHARS.0) {
        Some(make_entry(
            key.replace(ALT_CHARS.0, ALT_CHARS.1),
            &data.replace(ALT_CHARS.0, ALT_CHARS.1),
        ))
    } else {
        None
    };
    Ok(Some((primary, alt)))
}

/// `add_misspelling`: strip, split the reason off at the last comma, and record
/// whether the fix may be applied automatically.
#[must_use]
pub fn make_entry(key: String, data: &str) -> EntryOwned {
    let data = data.trim();
    let (data, fix, reason) = match data.rsplit_once(',') {
        Some((d, r)) => (d, false, r.trim_start()),
        None => (data, true, ""),
    };
    EntryOwned {
        key,
        data: data.to_string(),
        fix,
        reason: reason.to_string(),
    }
}

/// Escape a string for inclusion in generated Rust source.
#[must_use]
pub fn rust_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_entry_is_auto_fixed() {
        let (e, alt) = parse_line("teh->the").unwrap().unwrap();
        assert!(alt.is_none());
        assert_eq!(e.key, "teh");
        assert_eq!(e.data, "the");
        assert!(e.fix);
        assert_eq!(e.reason, "");
    }

    #[test]
    fn trailing_comma_disables_the_fix() {
        // aache->cache, ache,   =>   data "cache, ache", no auto fix, no reason
        let (e, _) = parse_line("aache->cache, ache,").unwrap().unwrap();
        assert_eq!(e.data, "cache, ache");
        assert!(!e.fix);
        assert_eq!(e.reason, "");
    }

    #[test]
    fn reason_is_split_at_the_last_comma() {
        let (e, _) = parse_line("foo->bar, a reason").unwrap().unwrap();
        assert_eq!(e.data, "bar");
        assert!(!e.fix);
        assert_eq!(e.reason, "a reason");
    }

    #[test]
    fn both_sides_are_lowercased() {
        let (e, _) = parse_line("Teh->The").unwrap().unwrap();
        assert_eq!(e.key, "teh");
        assert_eq!(e.data, "the");
    }

    #[test]
    fn apostrophe_entries_get_a_curly_variant() {
        let (e, alt) = parse_line("doesn't->does not").unwrap().unwrap();
        assert_eq!(e.key, "doesn't");
        let alt = alt.expect("alt variant");
        assert_eq!(alt.key, "doesn\u{2019}t");
    }

    #[test]
    fn missing_arrow_is_an_error() {
        assert!(parse_line("teh the").is_err());
        assert!(parse_line("a->b->c").is_err());
    }

    #[test]
    fn empty_lines_are_skipped() {
        assert!(parse_line("").unwrap().is_none());
        assert!(parse_line("   ").unwrap().is_none());
    }
}
