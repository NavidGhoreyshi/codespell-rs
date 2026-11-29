//! Python-compatible case mapping.
//!
//! `_text_util.fix_case` is:
//!
//! ```python
//! def fix_case(word, fixword):
//!     if word == word.capitalize():
//!         return ", ".join(w.strip().capitalize() for w in fixword.split(","))
//!     if word == word.upper():
//!         return fixword.upper()
//!     return fixword
//! ```
//!
//! Two things make this harder than it looks:
//!
//! * `str.capitalize()` uses Unicode **titlecase** for the first character,
//!   which Rust's standard library does not expose.
//! * The port must agree with the *oracle's* Unicode tables, not with this
//!   toolchain's. `case_tables.rs` is generated from the oracle's interpreter
//!   and records exactly where the two disagree.

use crate::case_tables::{LOWER_OVERRIDE, TITLECASE, UPPER_OVERRIDE};

fn lookup(table: &[(char, &'static str)], c: char) -> Option<&'static str> {
    table
        .binary_search_by(|(k, _)| k.cmp(&c))
        .ok()
        .map(|i| table[i].1)
}

/// Python's `str.upper()`.
#[must_use]
pub fn upper(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_uppercase();
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match lookup(UPPER_OVERRIDE, c) {
            Some(mapped) => out.push_str(mapped),
            None => out.extend(c.to_uppercase()),
        }
    }
    out
}

/// Python's `str.lower()`.
#[must_use]
pub fn lower(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match lookup(LOWER_OVERRIDE, c) {
            Some(mapped) => out.push_str(mapped),
            None => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// Titlecase of a single character, as `CPython`'s `str.capitalize()` applies it.
fn titlecase(c: char) -> String {
    if let Some(mapped) = lookup(TITLECASE, c) {
        return mapped.to_string();
    }
    // Fall back to Unicode's rule: uppercase, then lowercase everything after
    // the first character of the expansion (so "ß" -> "Ss", "ﬃ" -> "Ffi").
    let up = lookup(UPPER_OVERRIDE, c)
        .map_or_else(|| c.to_uppercase().collect::<String>(), str::to_string);
    let mut chars = up.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let mut out = String::with_capacity(up.len());
            out.push(first);
            for rest in chars {
                match lookup(LOWER_OVERRIDE, rest) {
                    Some(m) => out.push_str(m),
                    None => out.extend(rest.to_lowercase()),
                }
            }
            out
        }
    }
}

/// Python's `str.capitalize()`.
#[must_use]
pub fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if s.is_ascii() {
        let mut out = String::with_capacity(s.len());
        out.push(first.to_ascii_uppercase());
        for c in chars {
            out.push(c.to_ascii_lowercase());
        }
        return out;
    }
    let mut out = titlecase(first);
    for c in chars {
        match lookup(LOWER_OVERRIDE, c) {
            Some(m) => out.push_str(m),
            None => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// `_text_util.fix_case`: re-case a correction so it matches the misspelling.
#[must_use]
pub fn fix_case(word: &str, fixword: &str) -> String {
    if word == capitalize(word) {
        return fixword
            .split(',')
            .map(|w| capitalize(w.trim()))
            .collect::<Vec<_>>()
            .join(", ");
    }
    if word == upper(word) {
        return upper(fixword);
    }
    fixword.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercase_words_keep_lowercase_fixes() {
        assert_eq!(fix_case("teh", "the"), "the");
    }

    #[test]
    fn titlecase_words_get_titlecase_fixes() {
        assert_eq!(fix_case("Teh", "the"), "The");
        assert_eq!(fix_case("Teh", "the, thee"), "The, Thee");
    }

    #[test]
    fn uppercase_words_get_uppercase_fixes() {
        assert_eq!(fix_case("TEH", "the"), "THE");
    }

    #[test]
    fn mixed_case_is_left_alone() {
        // "tEh" is neither capitalized nor upper, so the fix is returned raw.
        assert_eq!(fix_case("tEh", "the"), "the");
        // A leading apostrophe leaves capitalize() unchanged, so the *titlecase*
        // branch does fire: every comma-separated alternative gets capitalized.
        // Verified against the oracle with `-D` (a dictionary entry for 'tis).
        assert_eq!(fix_case("'tis", "it is"), "It is");
    }

    #[test]
    fn capitalize_matches_cpython_for_tricky_inputs() {
        // Values produced by CPython 3.12 `str.capitalize()` (the oracle's
        // interpreter). Regenerate with scripts/gen_case_tables.py plus the
        // e2e case `case-tricky` if this ever needs to move.
        assert_eq!(capitalize("ǆx"), "ǅx");
        assert_eq!(capitalize("ßx"), "Ssx");
        assert_eq!(capitalize("ǳ"), "ǲ");
        assert_eq!(capitalize("ﬃ"), "Ffi");
        assert_eq!(capitalize("İstanbul"), "İstanbul");
        assert_eq!(capitalize("VA"), "Va");
        assert_eq!(capitalize("'Tis"), "'tis");
        assert_eq!(capitalize("ǰ"), "J̌");
        assert_eq!(capitalize("ŉ"), "ʼN");
        assert_eq!(capitalize(""), "");
    }

    #[test]
    fn upper_lower_match_cpython() {
        assert_eq!(upper("ß"), "SS");
        assert_eq!(lower("İ"), "i\u{307}");
        assert_eq!(upper("ǆ"), "Ǆ");
        assert_eq!(lower("Ǆ"), "ǆ");
        // U+019B gained an uppercase mapping in Unicode 16; the oracle's
        // Unicode 15 tables leave it alone, and so must we.
        assert_eq!(upper("\u{19b}"), "\u{19b}");
    }
}
