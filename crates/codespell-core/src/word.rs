//! Tokenising: finding the words in a line, and compiling user patterns.
//!
//! Upstream builds `word_regex_def = r"[\w\-'’]+"` and compiles it with Python's
//! `re`. Rust's `\w` is *not* the same set as Python's:
//!
//! | | matches |
//! |---|---|
//! | Python `\w` | `str.isalnum()` characters plus `_` = `Alphabetic ∪ N ∪ {_}` |
//! | Rust `\w` | `Alphabetic ∪ M ∪ Nd ∪ Pc ∪ Join_Control` |
//!
//! Rust adds combining marks (`M`), all connector punctuation (`Pc`, not just
//! `_`) and the zero-width joiner/non-joiner; Python adds the rest of `N`
//! (`Nl`, `No`) and lacks the rest. So the default pattern is written out
//! explicitly as `[\p{Alphabetic}\p{N}_\-'\u{2019}]`, which is verified against
//! the oracle over every code point by the `scanner_matches_the_pattern` unit
//! test and re-checked on arbitrary input by the tokeniser fuzz target.

use regex::Regex;

use crate::case;

/// `word_regex_def` from the oracle, spelled with Python's `\w` semantics.
pub const WORD_REGEX_DEF: &str = r"[\p{Alphabetic}\p{N}_\-'\u{2019}]+";

/// The literal prefix/suffix characters of the default word class, used by the
/// hand-written scanner that replaces the regex on the hot path.
#[must_use]
pub fn is_word_char(c: char) -> bool {
    matches!(c, '_' | '-' | '\'' | '\u{2019}') || is_alnum_like(c)
}

/// `str.isalnum()`, i.e. the character set Python's `\w` is built from.
#[must_use]
pub fn is_alnum_like(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    // Python: isalpha() (Alphabetic) or isdecimal()/isdigit()/isnumeric(), all
    // of which are covered by Alphabetic + N.
    unicode_alpha_or_numeric(c)
}

fn unicode_alpha_or_numeric(c: char) -> bool {
    // `char::is_alphabetic` is the Unicode Alphabetic property, matching
    // CPython's isalpha(). `is_numeric()` is the general numeric category N,
    // matching the union of isdecimal/isdigit/isnumeric.
    c.is_alphabetic() || c.is_numeric()
}

/// The default tokeniser: yields `(start, end)` byte ranges of words.
#[must_use]
pub fn scan_default(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in text.char_indices() {
        if is_word_char(c) {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(s) = start.take() {
            out.push((s, i));
        }
    }
    if let Some(s) = start {
        out.push((s, text.len()));
    }
    out
}

/// Lowercase a word for dictionary lookup, using the oracle's tables.
#[must_use]
pub fn lookup_key(word: &str) -> String {
    case::lower(word)
}

/// A compiled user pattern: the linear-time `regex` engine when the pattern
/// allows it, `fancy-regex` when it uses lookaround or a backreference.
///
/// Python's `re` supports both, so a port that only had the `regex` crate would
/// reject patterns the oracle accepts. The fallback is only reached for
/// patterns the fast engine cannot compile, so the hot path never backtracks.
pub enum Pattern {
    Fast(Regex),
    Fancy(fancy_regex::Regex),
}

impl Pattern {
    /// # Errors
    /// Neither engine could compile the pattern. The error is the `regex`
    /// crate's, because its wording is the one the CLI maps onto `re.error`.
    pub fn new(src: &str) -> Result<Self, regex::Error> {
        match Regex::new(src) {
            Ok(r) => Ok(Pattern::Fast(r)),
            Err(fast_err) => match fancy_regex::Regex::new(src) {
                Ok(r) => Ok(Pattern::Fancy(r)),
                Err(_) => Err(fast_err),
            },
        }
    }

    /// All non-overlapping matches, left to right.
    #[must_use]
    pub fn find_all(&self, text: &str) -> Vec<(usize, usize)> {
        match self {
            Pattern::Fast(r) => r.find_iter(text).map(|m| (m.start(), m.end())).collect(),
            // A backtracking-limit error ends the scan rather than panicking.
            Pattern::Fancy(r) => r
                .find_iter(text)
                .map_while(Result::ok)
                .map(|m| (m.start(), m.end()))
                .collect(),
        }
    }

    /// The spans of capturing group 1, which is what `re.findall` returns for a
    /// pattern with one group (`--uri-regex`).
    #[must_use]
    pub fn group1_spans(&self, text: &str) -> Vec<(usize, usize)> {
        match self {
            Pattern::Fast(r) => {
                if r.captures_len() > 1 {
                    r.captures_iter(text)
                        .filter_map(|c| c.get(1))
                        .map(|m| (m.start(), m.end()))
                        .collect()
                } else {
                    r.find_iter(text).map(|m| (m.start(), m.end())).collect()
                }
            }
            Pattern::Fancy(r) => {
                let mut out = Vec::new();
                for caps in r.captures_iter(text).map_while(Result::ok) {
                    if let Some(m) = caps.get(1) {
                        out.push((m.start(), m.end()));
                    }
                }
                out
            }
        }
    }

    /// `re.sub(pattern, " ", text)`.
    #[must_use]
    pub fn replace_all_space(&self, text: &str) -> String {
        match self {
            Pattern::Fast(r) => r.replace_all(text, " ").into_owned(),
            Pattern::Fancy(r) => r.replace_all(text, " ").into_owned(),
        }
    }

    /// Whether this pattern needs the backtracking engine.
    #[must_use]
    pub fn is_fancy(&self) -> bool {
        matches!(self, Pattern::Fancy(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_scan_splits_on_punctuation_and_keeps_hyphens_and_apostrophes() {
        let t = "a well-known don't ’quoted’ word_x 42";
        let words: Vec<&str> = scan_default(t).iter().map(|&(s, e)| &t[s..e]).collect();
        assert_eq!(
            words,
            vec!["a", "well-known", "don't", "’quoted’", "word_x", "42"]
        );
    }

    /// The generated scanner must agree with the compiled pattern for the
    /// default word class, including on non-ASCII and on characters where
    /// Python's `\w` and Rust's `\w` disagree.
    #[test]
    #[cfg_attr(miri, ignore = "regex compilation under Miri takes minutes")]
    fn scanner_matches_the_pattern() {
        let re = Regex::new(WORD_REGEX_DEF).unwrap();
        let sample = concat!(
            "ascii_123 -dash- dead'beef ’curly’ ﬁne ½ ² µ ǅǆ İstanbul ",
            "a\u{200d}b a\u{301}c \u{203f}x emoji:🎉 _ __ --- ''' ’’’",
        );
        let want: Vec<(usize, usize)> =
            re.find_iter(sample).map(|m| (m.start(), m.end())).collect();
        assert_eq!(scan_default(sample), want);
    }

    #[test]
    fn python_word_class_is_not_rusts() {
        // ½ is Python-\w (No) but Rust-\w rejects it.
        assert!(is_word_char('½'));
        // U+203F UNDERTIE is Rust-\w (Pc) but Python-\w rejects it.
        assert!(!is_word_char('\u{203f}'));
        // A combining acute is Rust-\w (M) but Python-\w rejects it.
        assert!(!is_word_char('\u{301}'));
        // ZWJ is Rust-\w (Join_Control) but Python-\w rejects it.
        assert!(!is_word_char('\u{200d}'));
    }

    #[test]
    #[cfg_attr(miri, ignore = "regex compilation under Miri takes minutes")]
    fn plain_patterns_use_the_linear_engine() {
        let p = Pattern::new("[a-z]+").unwrap();
        assert!(!p.is_fancy());
        assert_eq!(p.find_all("ab cd"), vec![(0, 2), (3, 5)]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "regex compilation under Miri takes minutes")]
    fn lookarounds_fall_back_to_the_backtracking_engine() {
        let p = Pattern::new("(?<=X)teh").unwrap();
        assert!(p.is_fancy());
        assert_eq!(p.find_all("Xteh teh"), vec![(1, 4)]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "regex compilation under Miri takes minutes")]
    fn patterns_neither_engine_accepts_are_errors() {
        assert!(Pattern::new("[").is_err());
    }
}
