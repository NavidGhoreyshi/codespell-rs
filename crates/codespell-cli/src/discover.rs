//! File discovery: a port of the `os.walk` block at the end of
//! `_codespell.main`, including `fnmatch`'s exact translation rules.

use std::path::{Path, PathBuf};

/// A faithful port of `CPython`'s `fnmatch.translate` (3.12).
///
/// The parts that matter and are easy to get wrong:
///
/// * `[!seq]` becomes `[^seq]`, and a leading `^` or `[` inside a class is
///   escaped;
/// * invalid ranges are *removed* rather than being an error, so `[z-a]`
///   translates to a pattern that can never match — upstream codespell's
///   "invalid glob" usage error is only reachable for patterns whose
///   translation is still not a valid regex;
/// * an empty class becomes "never match" and `[!]` becomes "any character";
/// * `*` never stops at a `/`, because fnmatch is not path-aware.
///
/// Python applies the translation with `re.match`, which anchors at the start
/// only, so the port must anchor explicitly with `\A` and `\z`: a bare
/// `.*`-prefixed pattern would otherwise be a substring search in Rust.
///
/// `(?!...)` (never match) is spelled `[^\s\S]` here: the `regex` crate has no
/// lookaround, and that class provably matches nothing.
///
/// Star handling is simplified from Python's atomic groups (`(?>.*?fixed)`) to
/// plain `.*`: the translated pattern is anchored at both ends, so for a
/// whole-string match the two are equivalent, and the `regex` crate runs in
/// linear time regardless.
pub fn translate(pattern: &str) -> Result<regex::Regex, regex::Error> {
    let body = translate_body(pattern);
    regex::Regex::new(&format!("\\A(?s:{body})\\z"))
}

// Single-letter names copied from CPython's `fnmatch.translate` so the two can
// be compared line by line; renaming them would make the port harder to audit.
#[allow(clippy::many_single_char_names, clippy::too_many_lines)]
fn translate_body(pat: &str) -> String {
    #[derive(PartialEq)]
    enum Item {
        Star,
        Lit(String),
    }
    let p: Vec<char> = pat.chars().collect();
    let n = p.len();
    let mut res: Vec<Item> = Vec::new();
    let mut i = 0usize;

    while i < n {
        let c = p[i];
        i += 1;
        match c {
            '*' => {
                if res.last() != Some(&Item::Star) {
                    res.push(Item::Star);
                }
            }
            '?' => res.push(Item::Lit(".".to_string())),
            '[' => {
                let mut j = i;
                if j < n && p[j] == '!' {
                    j += 1;
                }
                if j < n && p[j] == ']' {
                    j += 1;
                }
                while j < n && p[j] != ']' {
                    j += 1;
                }
                if j >= n {
                    res.push(Item::Lit("\\[".to_string()));
                } else {
                    let mut stuff = slice(&p, i, j);
                    if stuff.contains('-') {
                        let mut chunks: Vec<String> = Vec::new();
                        let mut k = if p[i] == '!' { i + 2 } else { i + 1 };
                        while let Some(found) = find_char(&p, '-', k, j) {
                            chunks.push(slice(&p, i, found));
                            i = found + 1;
                            k = found + 3;
                        }
                        let chunk = slice(&p, i, j);
                        if chunk.is_empty() {
                            if let Some(last) = chunks.last_mut() {
                                last.push('-');
                            }
                        } else {
                            chunks.push(chunk);
                        }
                        // Remove empty ranges -- invalid in RE.
                        let mut k = chunks.len();
                        while k > 1 {
                            k -= 1;
                            let left_last = chunks[k - 1].chars().next_back();
                            let right_first = chunks[k].chars().next();
                            if let (Some(a), Some(b)) = (left_last, right_first) {
                                if a > b {
                                    let mut merged = chunks[k - 1].clone();
                                    merged.pop();
                                    let skip = chunks[k].chars().next().map_or(0, char::len_utf8);
                                    merged.push_str(&chunks[k][skip..]);
                                    chunks[k - 1] = merged;
                                    chunks.remove(k);
                                }
                            }
                        }
                        stuff = chunks
                            .iter()
                            .map(|s| s.replace('\\', "\\\\").replace('-', "\\-"))
                            .collect::<Vec<_>>()
                            .join("-");
                    } else {
                        stuff = stuff.replace('\\', "\\\\");
                    }
                    // Escape set operations (&&, ~~ and ||).
                    let mut escaped = String::with_capacity(stuff.len());
                    for ch in stuff.chars() {
                        if matches!(ch, '&' | '~' | '|') {
                            escaped.push('\\');
                        }
                        escaped.push(ch);
                    }
                    stuff = escaped;
                    i = j + 1;
                    if stuff.is_empty() {
                        res.push(Item::Lit("[^\\s\\S]".to_string()));
                    } else if stuff == "!" {
                        res.push(Item::Lit(".".to_string()));
                    } else {
                        if let Some(rest) = stuff.strip_prefix('!') {
                            stuff = format!("^{rest}");
                        } else if stuff.starts_with('^') || stuff.starts_with('[') {
                            stuff = format!("\\{stuff}");
                        }
                        res.push(Item::Lit(format!("[{stuff}]")));
                    }
                }
            }
            other => res.push(Item::Lit(regex::escape(&other.to_string()))),
        }
    }

    let mut out = String::new();
    for item in &res {
        match item {
            Item::Star => out.push_str(".*"),
            Item::Lit(s) => out.push_str(s),
        }
    }
    out
}

fn slice(p: &[char], a: usize, b: usize) -> String {
    p[a.min(p.len())..b.min(p.len())].iter().collect()
}

fn find_char(p: &[char], target: char, from: usize, end: usize) -> Option<usize> {
    (from..end.min(p.len())).find(|&k| p[k] == target)
}

/// `GlobMatch`: any pattern matching the name wins.
pub struct GlobMatch {
    patterns: Vec<regex::Regex>,
}

impl GlobMatch {
    pub fn new(patterns: &[String]) -> Result<Self, regex::Error> {
        let mut compiled = Vec::with_capacity(patterns.len());
        for p in patterns {
            compiled.push(translate(p)?);
        }
        Ok(Self { patterns: compiled })
    }

    #[must_use]
    pub fn is_match(&self, name: &str) -> bool {
        self.patterns.iter().any(|re| re.is_match(name))
    }
}

/// `is_hidden`: a basename beginning with `.`, unless `-H`.
#[must_use]
pub fn is_hidden(path: &Path, check_hidden: bool) -> bool {
    let base = path
        .file_name()
        .map_or_else(String::new, |f| f.to_string_lossy().into_owned());
    if base.is_empty() || base == "." || base == ".." {
        return false;
    }
    !check_hidden && base.starts_with('.')
}

/// One planned check: the path as it should appear in output, plus the path on
/// disk.
#[derive(Clone, Debug)]
pub struct Target {
    pub display: String,
    pub path: PathBuf,
}

/// Walk the file arguments in the oracle's order.
///
/// `os.walk` yields a directory's files (sorted by name) before descending,
/// recurses in readdir order, and prunes `dirs` in place. A skipped directory
/// is pruned entirely; a *hidden* directory argument skips only its own files,
/// because upstream `continue`s instead of pruning — nested non-hidden
/// directories are still walked.
pub fn walk(
    roots: &[String],
    skip: &GlobMatch,
    check_hidden: bool,
) -> Result<Vec<Target>, std::io::Error> {
    let mut sorted: Vec<&String> = roots.iter().collect();
    sorted.sort();
    let mut out = Vec::new();
    for root in sorted {
        if is_hidden(Path::new(root), check_hidden) {
            continue;
        }
        let path = PathBuf::from(root);
        if path.is_dir() {
            walk_dir(&path, skip, check_hidden, &mut out)?;
        } else if !skip.is_match(root) {
            out.push(Target {
                display: root.clone(),
                path,
            });
        }
    }
    Ok(out)
}

fn walk_dir(
    dir: &Path,
    skip: &GlobMatch,
    check_hidden: bool,
    out: &mut Vec<Target>,
) -> Result<(), std::io::Error> {
    let display = dir.to_string_lossy().into_owned();
    if skip.is_match(&display) {
        return Ok(());
    }
    let entries: Vec<(PathBuf, String, bool)> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(Result::ok)
            .map(|e| {
                let p = e.path();
                let is_dir = p.is_dir();
                (p, e.file_name().to_string_lossy().into_owned(), is_dir)
            })
            .collect(),
        Err(_) => return Ok(()),
    };
    let mut subdirs = Vec::new();
    let mut files = Vec::new();
    for (p, name, is_dir) in entries {
        if is_dir {
            subdirs.push((p, name));
        } else {
            files.push((p, name));
        }
    }
    // `os.walk` sorts `files` by name but keeps readdir order for `dirs`.
    files.sort_by(|a, b| a.1.cmp(&b.1));

    if !is_hidden(dir, check_hidden) {
        for (p, name) in files {
            if is_hidden(Path::new(&name), check_hidden) {
                continue;
            }
            if skip.is_match(&name) {
                continue;
            }
            if skip.is_match(&p.to_string_lossy()) {
                continue;
            }
            out.push(Target {
                display: p.to_string_lossy().into_owned(),
                path: p,
            });
        }
    }
    for (p, name) in subdirs {
        if skip.is_match(&name) || is_hidden(Path::new(&name), check_hidden) {
            continue;
        }
        // `os.walk(followlinks=False)` lists a symlinked directory but never
        // descends into it.
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        walk_dir(&p, skip, check_hidden, out)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn re(p: &str) -> regex::Regex {
        translate(p).unwrap()
    }

    #[test]
    fn star_matches_across_separators() {
        let r = re("*.po");
        assert!(r.is_match("a.po"));
        assert!(r.is_match("deep/dir/a.po"));
        assert!(!r.is_match("a.po.bak"));
    }

    #[test]
    fn question_mark_is_one_char() {
        let r = re("a?c");
        assert!(r.is_match("abc"));
        assert!(!r.is_match("ac"));
        assert!(!r.is_match("abbc"));
    }

    #[test]
    fn classes_and_negation() {
        assert!(re("[0-9]*").is_match("1abc"));
        assert!(!re("[0-9]*").is_match("xabc"));
        assert!(!re("[!0-9]*").is_match("1abc"));
        assert!(re("[!0-9]*").is_match("xabc"));
    }

    #[test]
    fn unterminated_class_is_literal() {
        assert!(re("a[b").is_match("a[b"));
        assert!(!re("a[b").is_match("ab"));
    }

    /// `CPython` 3.12: `[z-a]` is a range-inverted class, which `translate()`
    /// repairs into a pattern that never matches rather than raising.
    #[test]
    fn inverted_range_never_matches() {
        let r = re("[z-a]");
        for s in ["a", "z", "m", "", "abc"] {
            assert!(!r.is_match(s), "{s:?} should not match");
        }
    }

    /// `CPython` 3.12: `[]]` is a class containing `]`.
    #[test]
    fn leading_close_bracket_is_literal_in_class() {
        assert!(re("[]]").is_match("]"));
        assert!(!re("[]]").is_match("x"));
    }

    /// `CPython` 3.12: `[!]` consumes the `!` and `]` while scanning for the
    /// closing bracket, so it degrades to the literal `[!]`.
    #[test]
    fn lone_bang_class_is_literal() {
        assert!(re("[!]").is_match("[!]"));
        assert!(!re("[!]").is_match("q"));
    }

    #[test]
    fn empty_class_is_literal_brackets() {
        assert!(re("[]").is_match("[]"));
    }

    #[test]
    fn dot_is_literal() {
        assert!(re(".git").is_match(".git"));
        assert!(!re(".git").is_match("xgit"));
    }

    #[test]
    fn consecutive_stars_collapse() {
        assert!(re("a**b").is_match("axxb"));
        assert!(re("a**b").is_match("ab"));
    }

    #[test]
    fn set_operators_are_escaped() {
        assert!(re("[a&b]").is_match("&"));
        assert!(re("[a&b]").is_match("a"));
        assert!(!re("[a&b]").is_match("c"));
    }
}
