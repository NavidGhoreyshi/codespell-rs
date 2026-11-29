//! The matching engine: a port of `parse_file` + `parse_lines` from
//! `codespell_lib/_codespell.py`.
//!
//! Output is buffered per file instead of printed as it is found. That is what
//! lets the CLI check files in parallel with rayon while still emitting results
//! in exactly the oracle's discovery order.
//!
//! Lines are borrowed, never cloned, unless a fix actually rewrites them: the
//! read path must not allocate per line.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::BufRead;

use rustc_hash::FxHashSet;

use crate::case;
use crate::dict::{Dict, Found};
use crate::ignore;
use crate::report::{CheckOutcome, Colors, Options, Quiet};
use crate::text;
use crate::word::{self, Pattern};

/// Default `--uri-regex`, with its redundant `(?=$|\s)` lookahead dropped:
/// `[^\s]+` already stops at the last non-space character, so the lookahead can
/// never fail.
pub const URI_REGEX_DEF: &str =
    r"(\b(?:https?|[ts]?ftp|file|git|smb)://[^\s]+|\b[\w.%+-]+@[\w.-]+\b)";

/// Prompt sink for `-i`: the engine writes the question into the stdout buffer,
/// then reads one line from the terminal.
pub trait Interact {
    /// Write whatever the engine has buffered so far to the real stdout and
    /// clear it, so an interactive prompt appears in the right place.
    fn flush(&mut self, pending: &mut String);
    fn read_line(&mut self) -> Option<String>;
}

/// A compiled, immutable engine. Cheap to share across threads.
pub struct Engine<'d> {
    dict: &'d Dict,
    colors: Colors,
    pub opts: Options,
    word_re: Option<Pattern>,
    ignore_re: Option<Pattern>,
    uri_re: Pattern,
    multiline_re: Option<Pattern>,
    ignore_cased: FxHashSet<String>,
    uri_ignore: FxHashSet<String>,
    exclude_lines: FxHashSet<String>,
}

/// Inputs that are not plain CLI flags.
#[derive(Default)]
pub struct EngineInputs {
    pub word_regex: Option<String>,
    pub ignore_regex: Option<String>,
    pub uri_regex: Option<String>,
    pub ignore_multiline_regex: Option<String>,
    pub ignore_words_cased: FxHashSet<String>,
    pub uri_ignore_words: FxHashSet<String>,
    pub exclude_lines: FxHashSet<String>,
}

impl<'d> Engine<'d> {
    /// Compile the engine's patterns.
    ///
    /// # Errors
    /// One of the user-supplied regular expressions does not compile.
    pub fn new(dict: &'d Dict, opts: Options, inp: EngineInputs) -> Result<Self, EngineError> {
        let word_re = match inp.word_regex.as_deref() {
            Some(p) if p != word::WORD_REGEX_DEF => {
                Some(Pattern::new(p).map_err(EngineError::Regex)?)
            }
            _ => None,
        };
        let ignore_re = match inp.ignore_regex.as_deref() {
            Some(p) => Some(Pattern::new(p).map_err(EngineError::Regex)?),
            None => None,
        };
        let uri_re = Pattern::new(inp.uri_regex.as_deref().unwrap_or(URI_REGEX_DEF))
            .map_err(EngineError::Regex)?;
        let multiline_re = match inp.ignore_multiline_regex.as_deref() {
            Some(p) => Some(Pattern::new(&format!("(?s){p}")).map_err(EngineError::Regex)?),
            None => None,
        };
        Ok(Self {
            dict,
            colors: Colors::new(opts.colors),
            opts,
            word_re,
            ignore_re,
            uri_re,
            multiline_re,
            ignore_cased: inp.ignore_words_cased,
            uri_ignore: inp.uri_ignore_words,
            exclude_lines: inp.exclude_lines,
        })
    }

    /// Check a whole file's text (already decoded), returning buffered output.
    #[must_use]
    pub fn check_text(&self, filename: &str, text: &str) -> CheckOutcome {
        self.check_text_with::<dyn Interact>(filename, text, None)
    }

    /// Check text, optionally driving `-i` prompts.
    #[must_use]
    pub fn check_text_with<I: Interact + ?Sized>(
        &self,
        filename: &str,
        text: &str,
        mut interact: Option<&mut I>,
    ) -> CheckOutcome {
        let mut out = CheckOutcome::default();
        let mut summary: BTreeMap<String, u32> = BTreeMap::new();

        if filename != "-" && self.opts.check_filenames {
            self.check_filename(filename, &mut out, &mut summary);
        }

        let fragments = self.fragments(text);
        let mut changes: Vec<(usize, String, String)> = Vec::new();
        // Global line index -> rewritten text. Python mutates `lines[i]` in
        // place, so later matches on the same line (and the interactive prompt)
        // see the text that has already been fixed. The overlay reproduces that
        // without cloning every line of every file.
        let mut overlay: BTreeMap<usize, String> = BTreeMap::new();

        for (is_ignored, start_line, lines) in &fragments {
            if *is_ignored {
                continue;
            }
            let (bad, made) = self.parse_lines(
                filename,
                *start_line,
                lines,
                &mut overlay,
                &mut out.stdout,
                &mut summary,
                interact.as_deref_mut(),
            );
            out.bad_count += bad;
            changes.extend(made);
        }

        // Reassemble the file only when something actually changed.
        if !changes.is_empty() {
            let mut rebuilt = Vec::with_capacity(fragments.iter().map(|f| f.2.len()).sum());
            for (_, start_line, lines) in &fragments {
                for (i, line) in lines.iter().enumerate() {
                    match overlay.get(&(start_line + i)) {
                        Some(new) => rebuilt.push(new.clone()),
                        None => rebuilt.push((*line).to_string()),
                    }
                }
            }
            out.lines = Some(rebuilt);
            out.changed = true;
        }

        if out.changed
            && self.opts.write_changes
            && filename != "-"
            && self.opts.quiet_level & Quiet::FIXES == 0
        {
            let _ = writeln!(
                out.stderr,
                "{}FIXED:{} {}{}{}",
                self.colors.fword,
                self.colors.disable,
                self.colors.file,
                filename,
                self.colors.disable
            );
            for (line_num, wrong, right) in &changes {
                let (cf, cl, cw, cr) = self.colorize(filename, *line_num, wrong, right);
                let _ = writeln!(out.stderr, "  {cf}:{cl}: {cw} ==> {cr}");
            }
        }
        out.summary = summary.into_iter().collect();
        out
    }

    fn colorize(
        &self,
        filename: &str,
        line_num: usize,
        wrong: &str,
        right: &str,
    ) -> (String, String, String, String) {
        let c = self.colors;
        (
            format!("{}{filename}{}", c.file, c.disable),
            format!("{}{line_num}{}", c.file, c.disable),
            format!("{}{wrong}{}", c.wword, c.disable),
            format!("{}{right}{}", c.fword, c.disable),
        )
    }

    /// `FileOpener.get_lines`: split into fragments, marking ignored regions.
    fn fragments<'t>(&self, text: &'t str) -> Vec<(bool, usize, Vec<&'t str>)> {
        let Some(re) = self.multiline_re.as_ref() else {
            return vec![(false, 0, text::split_lines_keep_ends(text))];
        };
        let mut fragments = Vec::new();
        let mut line_number = 0usize;
        let mut pos = 0usize;
        for (ms, me) in re.find_all(text) {
            let lines = py_splitlines(&text[pos..ms]);
            fragments.push((false, line_number, lines.clone()));
            line_number += lines.len();
            let mlines = py_splitlines(&text[ms..me]);
            let n = mlines.len();
            fragments.push((true, line_number, mlines));
            line_number += n.saturating_sub(1);
            pos = me;
        }
        fragments.push((false, line_number, py_splitlines(&text[pos..])));
        fragments
    }

    /// `check_filenames` diagnostics: `path: typo ==> fix`.
    fn check_filename(
        &self,
        filename: &str,
        out: &mut CheckOutcome,
        summary: &mut BTreeMap<String, u32>,
    ) {
        let (buf, ranges) = self.tokenize(filename);
        for (s, e) in ranges {
            let token = &buf[s..e];
            if self.ignore_cased.contains(token) {
                continue;
            }
            let lookup = lower(token);
            let Some(found) = self.dict.get(&lookup) else {
                continue;
            };
            let fixword = case::fix_case(token, found.data);
            if self.opts.summary && found.fix {
                *summary.entry(lookup.to_string()).or_insert(0) += 1;
            }
            let Some(reason_suffix) = reason_text(found, self.opts.quiet_level, self.colors) else {
                continue;
            };
            out.bad_count += 1;
            let (cf, _, cw, cr) = self.colorize(filename, 0, token, &fixword);
            let _ = writeln!(out.stdout, "{cf}: {cw} ==> {cr}{reason_suffix}");
        }
    }

    /// Tokenise `text` after applying `--ignore-regex`.
    ///
    /// The buffer is returned because Python's offsets are then
    /// (bug-compatibly) also used to index the *original* line.
    fn tokenize<'t>(&self, text: &'t str) -> (Cow<'t, str>, Vec<(usize, usize)>) {
        let buf = match &self.ignore_re {
            Some(re) => Cow::Owned(re.replace_all_space(text)),
            None => Cow::Borrowed(text),
        };
        let ranges = match &self.word_re {
            None => word::scan_default(&buf),
            Some(re) => re.find_all(&buf),
        };
        (buf, ranges)
    }

    #[allow(clippy::too_many_lines)]
    #[allow(clippy::too_many_arguments)]
    fn parse_lines<I: Interact + ?Sized>(
        &self,
        filename: &str,
        start_line: usize,
        lines: &[&str],
        overlay: &mut BTreeMap<usize, String>,
        stdout: &mut String,
        summary: &mut BTreeMap<String, u32>,
        mut interact: Option<&mut I>,
    ) -> (i64, Vec<(usize, String, String)>) {
        let mut bad_count = 0i64;
        let mut changes_made: Vec<(usize, String, String)> = Vec::new();
        let mut next_line_ignore: Option<Vec<String>> = None;

        for i in 0..lines.len() {
            let line_index = start_line + i;
            // `lines[i]` as it stands now, including any rewrite already applied
            // on this line. Only `-w` can rewrite, so only `-w` pays for the
            // owned copy; the read path keeps borrowing.
            let owned: Option<String> = if self.opts.write_changes {
                Some(
                    overlay
                        .get(&line_index)
                        .cloned()
                        .unwrap_or_else(|| lines[i].to_string()),
                )
            } else {
                None
            };
            let current: &str = owned.as_deref().map_or(lines[i], |s| s);
            let line = text::rstrip(current);
            let pending_next_line_ignore = next_line_ignore.take();
            let mut directive_words: Vec<String> = Vec::new();
            if line.contains(ignore::IGNORE_NEXT_LINE_TAG) {
                if let Some((_, _, words)) = ignore::search_ignore_next_line(line) {
                    directive_words = ignore::split_words(&words);
                    next_line_ignore = Some(directive_words.clone());
                }
            }
            if line.is_empty() || self.exclude_lines.contains(line) {
                continue;
            }
            let line_number = line_index;

            let mut extra_words: Vec<String> = Vec::new();
            if line.contains(ignore::IGNORE_TAG) {
                if let Some((_, _, words)) = ignore::search_inline_ignore(line) {
                    extra_words = ignore::split_words(&words);
                    if extra_words.is_empty() {
                        continue;
                    }
                }
            }
            extra_words.extend(directive_words.iter().cloned());
            if let Some(pending) = pending_next_line_ignore {
                if pending.is_empty() {
                    continue;
                }
                extra_words.extend(pending);
            }

            let mut fixed_words: Vec<String> = Vec::new();
            let mut asked_for: Vec<String> = Vec::new();

            let blanked;
            let work = if self.uri_ignore.contains("*") {
                blanked = self.uri_re.replace_all_space(line);
                blanked.as_str()
            } else {
                line
            };
            let (tokenbuf, ranges) = self.tokenize(work);

            // apply_uri_ignore_words: drop the first match for each ignored word
            // that appears inside a URI.
            let mut drop = vec![false; ranges.len()];
            if !self.uri_ignore.is_empty() && !self.uri_ignore.contains("*") {
                for (us, ue) in uri_spans(&self.uri_re, work) {
                    let (ubuf, uranges) = self.tokenize(&work[us..ue]);
                    for (ws, we) in uranges {
                        let uri_word = &ubuf[ws..we];
                        if !self.uri_ignore.contains(uri_word) {
                            continue;
                        }
                        if let Some(k) = (0..ranges.len())
                            .find(|&k| !drop[k] && &tokenbuf[ranges[k].0..ranges[k].1] == uri_word)
                        {
                            drop[k] = true;
                        }
                    }
                }
            }

            for (k, &(tok_start, tok_end)) in ranges.iter().enumerate() {
                if drop[k] {
                    continue;
                }
                let token = &tokenbuf[tok_start..tok_end];
                if token.is_empty() || self.ignore_cased.contains(token) {
                    continue;
                }
                let lookup = lower(token);
                let Some(found) = self.dict.get(&lookup) else {
                    continue;
                };
                if extra_words.iter().any(|w| w == lookup.as_ref()) {
                    continue;
                }

                // A 'misspelling' that is really a string escape: `\name` is not
                // a typo of `name`, unless stripping the escape letter still
                // yields a known misspelling.
                if tok_start > 0 {
                    let before = line
                        .get(..tok_start.min(line.len()))
                        .and_then(|s| s.chars().next_back());
                    if before == Some('\\')
                        && matches!(
                            token.as_bytes().first(),
                            Some(b'a' | b'b' | b'f' | b'n' | b'r' | b't' | b'v')
                        )
                        && !self.dict.contains(&lookup[1..])
                    {
                        continue;
                    }
                }
                if self.opts.ignore_sic && ignore::sic_at(line, tok_end) {
                    continue;
                }

                let mut context_shown = false;
                let mut fix = found.fix;
                let mut fixword = case::fix_case(token, found.data);

                if self.opts.interactive > 0 && !asked_for.iter().any(|w| w == &*lookup) {
                    if let Some(ctx) = self.opts.context {
                        context_shown = true;
                        print_context(lines, i, ctx, stdout);
                    }
                    if let Some(inter) = interact.as_deref_mut() {
                        // Python passes `lines[i]`, i.e. the line as rewritten by
                        // any earlier match on it.
                        let prompt_line: &str =
                            overlay.get(&line_index).map_or(current, String::as_str);
                        let (nf, nw) = ask_for_word_fix(
                            prompt_line,
                            (tok_start, tok_end),
                            token,
                            found,
                            self.opts.interactive,
                            &self.colors,
                            filename,
                            i + 1,
                            inter,
                            stdout,
                        );
                        fix = nf;
                        fixword = nw;
                    }
                    asked_for.push(lookup.to_string());
                }

                if self.opts.summary && fix {
                    *summary.entry(lookup.to_string()).or_insert(0) += 1;
                }
                if fixed_words.iter().any(|w| w == token) {
                    continue;
                }
                if self.opts.write_changes && fix {
                    // `re.sub(rf"\b{word}\b", fixword, lines[i])` on the line as
                    // it currently stands, so later fixes see earlier ones.
                    let updated = {
                        let base = overlay.get(&line_index).map_or(current, String::as_str);
                        sub_word_bounded(base, token, &fixword)
                    };
                    overlay.insert(line_index, updated);
                    fixed_words.push(token.to_string());
                    changes_made.push((line_number + 1, token.to_string(), fixword));
                    continue;
                }
                if self.opts.interactive & 2 != 0 && !fix && found.reason.is_empty() {
                    continue;
                }

                let Some(reason_suffix) = reason_text(found, self.opts.quiet_level, self.colors)
                else {
                    continue;
                };
                bad_count += 1;
                if !context_shown {
                    if let Some(ctx) = self.opts.context {
                        print_context(lines, i, ctx, stdout);
                    }
                }
                let (cf, cl, cw, cr) = self.colorize(filename, line_number + 1, token, &fixword);
                if filename != "-" {
                    let _ = writeln!(stdout, "{cf}:{cl}: {cw} ==> {cr}{reason_suffix}");
                } else if self.opts.stdin_single_line {
                    let _ = writeln!(stdout, "{cl}: {cw} ==> {cr}{reason_suffix}");
                } else {
                    let _ = writeln!(
                        stdout,
                        "{cl}: {}\n\t{cw} ==> {cr}{reason_suffix}",
                        text::strip(line)
                    );
                }
            }
        }
        (bad_count, changes_made)
    }
}

/// `Some(reason text)` when the finding should be printed, `None` when a quiet
/// level suppresses it.
fn reason_text(found: Found<'_>, quiet: u32, colors: Colors) -> Option<String> {
    if found.reason.is_empty() {
        if quiet & Quiet::NON_AUTOMATIC_FIXES != 0 {
            return None;
        }
        Some(String::new())
    } else {
        if quiet & Quiet::DISABLED_FIXES != 0 {
            return None;
        }
        Some(format!(
            "  | {}{}{}",
            colors.file, found.reason, colors.disable
        ))
    }
}

/// Lowercase for lookup, borrowing when the token is already lowercase.
fn lower(s: &str) -> Cow<'_, str> {
    if s.is_ascii() {
        if s.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(s.to_ascii_lowercase())
        } else {
            Cow::Borrowed(s)
        }
    } else {
        let l = case::lower(s);
        if l == s {
            Cow::Borrowed(s)
        } else {
            Cow::Owned(l)
        }
    }
}

/// `uri_regex.findall(line)`, returning the spans of the capturing group.
fn uri_spans(re: &Pattern, line: &str) -> Vec<(usize, usize)> {
    re.group1_spans(line)
}

/// Python `str.splitlines(True)`.
fn py_splitlines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let (len, split) = match b {
            b'\n' | b'\r' => {
                if b == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    (2, true)
                } else {
                    (1, true)
                }
            }
            0x0b | 0x0c | 0x1c | 0x1d | 0x1e => (1, true),
            _ => (1, false),
        };
        if split {
            out.push(&text[start..i + len]);
            i += len;
            start = i;
        } else {
            i += len;
        }
    }
    if start < bytes.len() {
        out.push(&text[start..]);
    }
    out
}

fn py_is_w(c: char) -> bool {
    c == '_' || word::is_alnum_like(c)
}

fn boundary_at(line: &str, pos: usize) -> bool {
    let prev = line[..pos].chars().next_back();
    let next = line[pos..].chars().next();
    prev.is_some_and(py_is_w) != next.is_some_and(py_is_w)
}

/// `re.sub(rf"\b{word}\b", fixword, line)` for a `word` with no regex
/// metacharacters (guaranteed: `-w` and `-r` are mutually exclusive and the
/// default tokeniser only emits token characters, `-` and `'`).
fn sub_word_bounded(line: &str, token: &str, fixword: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut start = 0;
    let mut from = 0;
    while let Some(rel) = line[from..].find(token) {
        let p = from + rel;
        let q = p + token.len();
        if boundary_at(line, p) && boundary_at(line, q) {
            out.push_str(&line[start..p]);
            out.push_str(fixword);
            start = q;
            from = q;
        } else {
            from = p + 1;
        }
    }
    out.push_str(&line[start..]);
    out
}

/// `print_context`: `>` marks the matching line, `:` its neighbours.
/// Clamped to the fragment, exactly like the oracle's `0 <= i < len(lines)`.
fn print_context(lines: &[&str], index: usize, ctx: (usize, usize), stdout: &mut String) {
    if lines.is_empty() {
        return;
    }
    let lo = index.saturating_sub(ctx.0);
    let hi = index.saturating_add(ctx.1).min(lines.len() - 1);
    for (i, line) in lines.iter().enumerate().take(hi + 1).skip(lo) {
        let marker = if i == index { '>' } else { ':' };
        let _ = writeln!(stdout, "{marker} {}", text::rstrip(line));
    }
}

#[allow(clippy::too_many_arguments)]
fn ask_for_word_fix<I: Interact + ?Sized>(
    line: &str,
    span: (usize, usize),
    wrongword: &str,
    found: Found<'_>,
    interactivity: u8,
    colors: &Colors,
    filename: &str,
    lineno: usize,
    inter: &mut I,
    stdout: &mut String,
) -> (bool, String) {
    let cfilename = format!("{}{filename}{}", colors.file, colors.disable);
    let cline = format!("{}{lineno}{}", colors.file, colors.disable);
    let (ms, me) = span;
    let line_ui = format!(
        "{}{}{}{}{}",
        &line[..ms.min(line.len())],
        colors.wword,
        wrongword,
        colors.disable,
        line.get(me.min(line.len())..).unwrap_or("")
    );
    let mut fix = found.fix;
    let mut data = found.data.to_string();
    let mut fixword = case::fix_case(wrongword, &data);

    if fix && interactivity & 1 != 0 {
        let mut r = String::new();
        while r.is_empty() {
            let _ = write!(
                stdout,
                "{cfilename}:{cline}: {line_ui}\t{wrongword} ==> {fixword} (Y/n) "
            );
            inter.flush(stdout);
            r = inter.read_line().unwrap_or_default().trim().to_uppercase();
            if r.is_empty() {
                r = "Y".to_string();
            }
            if r != "Y" && r != "N" {
                stdout.push_str("Say 'y' or 'n'\n");
                r.clear();
            }
        }
        if r == "N" {
            fix = false;
        }
    } else if interactivity & 2 != 0 && found.reason.is_empty() {
        let opt: Vec<&str> = data.split(',').map(str::trim).collect();
        let mut chosen: Option<String> = None;
        loop {
            let _ = write!(
                stdout,
                "{cfilename}:{cline}: {line_ui} Choose an option (blank for none): "
            );
            for (i, o) in opt.iter().enumerate() {
                let _ = write!(stdout, " {i}) {}", case::fix_case(wrongword, o));
            }
            stdout.push_str(": ");
            inter.flush(stdout);
            let n = inter.read_line().unwrap_or_default().trim().to_string();
            if n.is_empty() {
                break;
            }
            match n.parse::<usize>() {
                Ok(i) if i < opt.len() => {
                    chosen = Some(opt[i].to_string());
                    break;
                }
                _ => stdout.push_str("Not a valid option\n\n"),
            }
        }
        if let Some(c) = chosen {
            fix = true;
            data = c;
        }
    }
    fixword = case::fix_case(wrongword, &data);
    (fix, fixword)
}

/// Read stdin as text the way `sys.stdin` does: UTF-8 with universal newline
/// translation (`\r\n` and `\r` both become `\n`).
/// # Errors
/// The reader failed, for example on a closed or interrupted stdin.
pub fn read_stdin_text(reader: &mut impl BufRead) -> std::io::Result<String> {
    let mut raw = Vec::new();
    reader.read_to_end(&mut raw)?;
    let s = String::from_utf8_lossy(&raw).into_owned();
    Ok(s.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Why the engine could not be built. The CLI turns this into a usage error
/// with the oracle's wording.
#[derive(Debug)]
pub enum EngineError {
    Regex(regex::Error),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::Regex(e) => write!(f, "{e}"),
        }
    }
}
