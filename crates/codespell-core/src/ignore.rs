//! Ignore mechanisms: the inline directives, `[sic]`, and URI filtering.
//!
//! Three of the oracle's patterns use features Rust's `regex` crate does not
//! have (`(?!-)` lookahead and `(?=$|\s)`), and one of them is a *redundant*
//! lookahead. They are implemented as hand-written scanners here so the
//! semantics are exact and no `fancy-regex` backtracking is needed on the hot
//! path.

use crate::word;

pub const IGNORE_TAG: &str = "codespell:ignore";
pub const IGNORE_NEXT_LINE_TAG: &str = "codespell:ignore-next-line";

/// Characters Python's `\w` matches, i.e. `\w` in the directive patterns.
fn is_w(c: char) -> bool {
    c == '_' || word::is_alnum_like(c)
}

/// Python `\s`: Unicode whitespace.
fn is_s(c: char) -> bool {
    c.is_whitespace()
}

fn is_boundary(prev: Option<char>, next: Option<char>) -> bool {
    let a = prev.is_some_and(is_w);
    let b = next.is_some_and(is_w);
    a != b
}

/// Find `tag` occurrences that satisfy
/// `[^\w\s]\s*TAG(?!-)\b(\s+(?P<words>[\w,]*))?` (`allow_dash` controls the
/// `(?!-)` guard, which exists so `codespell:ignore` does not also match
/// `codespell:ignore-next-line`).
///
/// Returns `(match_start, match_end, words)` for the *first* match, mirroring
/// `re.search`.
fn search_directive(line: &str, tag: &str, guard_dash: bool) -> Option<(usize, usize, String)> {
    let mut search_from = 0;
    while let Some(rel) = line[search_from..].find(tag) {
        let tag_start = search_from + rel;
        let tag_end = tag_start + tag.len();

        // `[^\w\s]` then `\s*`: walk back over whitespace to a non-word,
        // non-space character.
        let before = &line[..tag_start];
        let mut chars = before.char_indices().rev().peekable();
        let mut boundary_ok = false;
        let mut match_start = 0;
        for (i, c) in chars.by_ref() {
            if is_s(c) {
                continue;
            }
            // The character must be non-word.
            if is_w(c) {
                break;
            }
            boundary_ok = true;
            match_start = i;
            break;
        }
        let _ = chars.peek();

        // The tag must not be followed by '-' (only for the plain tag), and
        // `\b` must hold after it.
        let next = line[tag_end..].chars().next();
        let dash_ok = !(guard_dash && next == Some('-'));
        // `\b` sits immediately after the tag, so its left neighbour is the
        // tag's last character, not the character before the tag.
        let prev = line[..tag_end].chars().next_back();
        let word_boundary = is_boundary(prev, next);

        if boundary_ok && dash_ok && word_boundary {
            // Optional `(?P<words>)`: `\s+` then `[\w,]*`.
            let rest = &line[tag_end..];
            let mut words = String::new();
            let mut consumed = 0;
            let mut seen_space = false;
            for (i, c) in rest.char_indices() {
                if !seen_space {
                    if is_s(c) {
                        seen_space = true;
                        consumed = i + c.len_utf8();
                        continue;
                    }
                    break;
                }
                if is_w(c) || c == ',' {
                    consumed = i + c.len_utf8();
                } else {
                    break;
                }
            }
            if consumed > 0 {
                words = rest[..consumed].trim_start().to_string();
            }
            return Some((match_start, tag_end + consumed, words));
        }
        // Advance past this occurrence and retry, like a backtracking engine.
        search_from = tag_start + 1;
    }
    None
}

/// `inline_ignore_regex.search(line)`.
#[must_use]
pub fn search_inline_ignore(line: &str) -> Option<(usize, usize, String)> {
    search_directive(line, IGNORE_TAG, true)
}

/// `ignore_next_line_regex.search(line)`.
#[must_use]
pub fn search_ignore_next_line(line: &str) -> Option<(usize, usize, String)> {
    search_directive(line, IGNORE_NEXT_LINE_TAG, false)
}

/// Split a directive's word list the way `set(filter(None, words.split(",")))` does.
#[must_use]
pub fn split_words(words: &str) -> Vec<String> {
    words
        .split(',')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// `sic_regex.match(line, pos)`: `[\"'’”)\s]*\[sic\]`, case insensitive, anchored
/// at `pos`.
#[must_use]
pub fn sic_at(line: &str, pos: usize) -> bool {
    if pos > line.len() || !line.is_char_boundary(pos) {
        return false;
    }
    let rest = &line[pos..];
    let mut i = 0;
    for (off, c) in rest.char_indices() {
        if matches!(c, '"' | '\'' | '\u{2019}' | '\u{201d}' | ')') || is_s(c) {
            i = off + c.len_utf8();
            continue;
        }
        break;
    }
    rest[i..].to_ascii_lowercase().starts_with("[sic]")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_ignore_needs_a_leading_non_word_char() {
        let m = search_inline_ignore("# codespell:ignore").expect("match");
        assert_eq!(m.0, 0);
        // Nothing before the tag: no match, exactly like re.search.
        assert!(search_inline_ignore("codespell:ignore").is_none());
    }

    #[test]
    fn inline_ignore_does_not_swallow_next_line_directives() {
        assert!(search_inline_ignore("# codespell:ignore-next-line").is_none());
        let m = search_ignore_next_line("# codespell:ignore-next-line").expect("match");
        assert_eq!(m.0, 0);
    }

    #[test]
    fn word_lists_are_parsed() {
        let m = search_inline_ignore("// codespell:ignore foo,bar").unwrap();
        assert_eq!(split_words(&m.2), vec!["foo", "bar"]);
        let m = search_inline_ignore("// codespell:ignore").unwrap();
        assert_eq!(split_words(&m.2), [] as [std::string::String; 0]);
        // Trailing spaces are not part of the word list.
        let m = search_inline_ignore("// codespell:ignore   ").unwrap();
        assert_eq!(split_words(&m.2), [] as [std::string::String; 0]);
    }

    #[test]
    fn sic_markers_are_recognised() {
        assert!(sic_at(" [sic]", 0));
        assert!(sic_at("\"[sic]", 0));
        assert!(sic_at("’[SIC]", 0));
        assert!(!sic_at(" [sic", 0));
        assert!(!sic_at("x [sic]", 0));
    }
}
