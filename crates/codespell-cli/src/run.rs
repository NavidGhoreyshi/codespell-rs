//! Putting it together: the body of `_codespell.main`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use codespell_core::config::{self, Section};
use codespell_core::dict::{self, Dict};
use codespell_core::engine::{self, Engine, EngineInputs, Interact};
use codespell_core::report::{merge_summary, CheckOutcome, Options, Quiet};
use codespell_core::text::{self, Encoding};
use codespell_core::{EX_DATAERR, EX_OK};
use rustc_hash::FxHashSet;

use crate::args::{self, Args, Parsed};
use crate::discover::{self, GlobMatch, Target};

pub enum Failure {
    /// argparse itself: usage line + "prog: error: ...", exit 2.
    Argparse(String),
    /// `_usage_error`: usage line then the message, exit 64.
    Usage(String),
    /// `configparser.Error`: exit 78.
    Config(String),
    Io(String),
}

impl From<args::ParseError> for Failure {
    fn from(e: args::ParseError) -> Self {
        Failure::Argparse(e.0)
    }
}

pub fn main(prog: &str, argv: &[String], version_text: &str) -> Result<i32, Failure> {
    let (opts, used_cfg_files) = parse_all(prog, argv, version_text)?;
    run(prog, opts, &used_cfg_files)
}

/// Parse argv and config files, returning the effective options or, for
/// `-h`/`--version`, printing and exiting.
fn parse_all(
    prog: &str,
    argv: &[String],
    version_text: &str,
) -> Result<(Args, Vec<String>), Failure> {
    let first = match args::parse(prog, argv, version_text)? {
        Parsed::Ok(a) => a,
        Parsed::Help(text) => {
            print_out(&text);
            std::process::exit(EX_OK);
        }
        Parsed::Version(text) => {
            print_out(&format!("{text}\n"));
            std::process::exit(EX_OK);
        }
    };

    // Collect config files.
    let mut cfg_files: Vec<String> = vec!["setup.cfg".into(), ".codespellrc".into()];
    if let Some(c) = &first.config {
        cfg_files.push(c.clone());
    }
    let mut toml_files: Vec<String> = Vec::new();
    if Path::new("pyproject.toml").is_file() {
        toml_files.push("pyproject.toml".to_string());
    }
    let mut toml_required = false;
    if let Some(t) = &first.toml {
        toml_files.push(t.clone());
        toml_required = true;
    }

    let mut section = Section::default();
    for tf in &toml_files {
        match config::read_toml(
            Path::new(tf),
            toml_required && tf == first.toml.as_ref().unwrap(),
        ) {
            Ok(Some(sec)) => {
                for (k, v) in sec.iter() {
                    section.set(k.clone(), v.clone());
                }
            }
            Ok(None) => {}
            Err(e) => return Err(Failure::Config(e.0)),
        }
    }
    let mut used_cfg_files = Vec::new();
    for cf in &cfg_files {
        match config::read_ini(Path::new(cf)) {
            Ok(Some(sec)) => {
                used_cfg_files.push(cf.clone());
                for (k, v) in sec.iter() {
                    section.set(k.clone(), v.clone());
                }
            }
            Ok(None) => {}
            Err(e) => return Err(Failure::Config(e.0)),
        }
    }

    if section.is_empty() {
        return Ok((first, used_cfg_files));
    }

    let cfg_args = section.to_args();
    // argparse: parse the config args into a fresh namespace, then re-parse the
    // command line on top of it so the command line wins.
    let base = match args::parse_over(prog, &cfg_args, Args::defaults(), version_text)? {
        Parsed::Ok(a) => a,
        Parsed::Help(t) => {
            print_out(&t);
            std::process::exit(EX_OK);
        }
        Parsed::Version(t) => {
            print_out(&format!("{t}\n"));
            std::process::exit(EX_OK);
        }
    };
    let merged = match args::parse_over(prog, argv, base, version_text)? {
        Parsed::Ok(a) => a,
        Parsed::Help(t) => {
            print_out(&t);
            std::process::exit(EX_OK);
        }
        Parsed::Version(t) => {
            print_out(&format!("{t}\n"));
            std::process::exit(EX_OK);
        }
    };
    Ok((merged, used_cfg_files))
}

fn usage_error(msg: impl Into<String>) -> Failure {
    Failure::Usage(msg.into())
}

#[allow(clippy::too_many_lines)]
fn run(_prog: &str, mut opts: Args, used_cfg_files: &[String]) -> Result<i32, Failure> {
    if opts.quiet_level & 32 == 0 {
        let mut out = std::io::stdout().lock();
        if !used_cfg_files.is_empty() {
            let _ = writeln!(out, "Used config files:");
            for (i, f) in used_cfg_files.iter().enumerate() {
                let _ = writeln!(out, "    {}: {}", i + 1, f);
            }
        }
        let _ = out.flush();
    }

    if opts.interactive > 0 {
        opts.write_changes = true;
    }
    if opts.regex.is_some() && opts.write_changes {
        return Err(usage_error(
            "ERROR: --write-changes cannot be used together with --regex",
        ));
    }

    // ---- regexes
    let word_regex = opts.regex.clone();
    if let Some(p) = &word_regex {
        if let Err(e) = codespell_core::word::Pattern::new(p) {
            return Err(usage_error(format!(
                "ERROR: invalid --regex \"{p}\" ({})",
                py_regex_error(&e)
            )));
        }
    }
    if let Some(p) = &opts.ignore_regex {
        if let Err(e) = codespell_core::word::Pattern::new(p) {
            return Err(usage_error(format!(
                "ERROR: invalid --ignore-regex \"{p}\" ({})",
                py_regex_error(&e)
            )));
        }
    }
    if let Some(p) = &opts.ignore_multiline_regex {
        if let Err(e) = codespell_core::word::Pattern::new(&format!("(?s){p}")) {
            return Err(usage_error(format!(
                "ERROR: invalid --ignore-multiline-regex \"{p}\" ({})",
                py_regex_error(&e)
            )));
        }
    }
    if let Some(p) = &opts.uri_regex {
        if let Err(e) = codespell_core::word::Pattern::new(p) {
            return Err(usage_error(format!(
                "ERROR: invalid --uri-regex \"{p}\" ({})",
                py_regex_error(&e)
            )));
        }
    }

    // ---- ignore words
    let (ignore_lower, mut ignore_cased) = parse_ignore_words(opts.ignore_words_list.as_deref());
    if let Some(files) = &opts.ignore_words {
        for f in flatten(files) {
            if !Path::new(&f).is_file() {
                return Err(usage_error(format!(
                    "ERROR: cannot find ignore-words file: {f}"
                )));
            }
            let bytes = std::fs::read(&f).map_err(|e| Failure::Io(e.to_string()))?;
            let body = String::from_utf8_lossy(&bytes);
            for line in body.lines() {
                let w = text::strip(line);
                if w == w.to_lowercase() {
                    if !w.is_empty() {
                        ignore_cased.remove(w);
                        ignore_cased.insert(w.to_string());
                    }
                } else {
                    ignore_cased.insert(w.to_string());
                }
            }
        }
    }

    // ---- uri ignore words (both halves of the tuple are unioned)
    let (uri_lower, uri_cased) = parse_ignore_words(opts.uri_ignore_words_list.as_deref());
    let uri_ignore: FxHashSet<String> = uri_lower.union(&uri_cased).cloned().collect();

    // ---- dictionaries
    let dict_specs = flatten(
        &opts
            .dictionary
            .clone()
            .unwrap_or_else(|| vec!["-".to_string()]),
    );
    let mut tables: Vec<dict::BuiltinTable> = Vec::new();
    let mut custom: Vec<String> = Vec::new();
    for d in &dict_specs {
        if d == "-" {
            match dict::select_builtin(&opts.builtin) {
                Ok(ts) => tables.extend(ts),
                Err(name) => {
                    return Err(usage_error(format!(
                        "ERROR: Unknown builtin dictionary: {name}"
                    )))
                }
            }
        } else {
            if !Path::new(d).is_file() {
                return Err(usage_error(format!(
                    "ERROR: cannot find dictionary file: {d}"
                )));
            }
            custom.push(d.clone());
        }
    }

    // Order matters: the spec list interleaves builtins and custom files.
    let mut dict = Dict::new();
    dict.ignore_lower = ignore_lower;
    for d in &dict_specs {
        if d == "-" {
            // Re-walk the same expansion so interleaving is preserved.
            let ts = dict::select_builtin(&opts.builtin).map_err(|name| {
                usage_error(format!("ERROR: Unknown builtin dictionary: {name}"))
            })?;
            for (t, i) in ts {
                dict.push_static(t, i);
            }
        } else {
            dict.load_file(Path::new(d)).map_err(Failure::Io)?;
        }
    }
    let _ = (tables, custom);

    let colors = opts.colors;
    let summary_on = opts.summary;

    // ---- context
    let mut context = None;
    if let Some(c) = opts.context {
        if opts.before_context.is_some() || opts.after_context.is_some() {
            return Err(usage_error(
                "ERROR: --context/-C cannot be used together with --context-before/-B or --context-after/-A",
            ));
        }
        // Negative values are clamped to zero, like `max(0, ...)` upstream.
        let both = usize::try_from(c.max(0)).unwrap_or(0);
        context = Some((both, both));
    } else if opts.before_context.is_some() || opts.after_context.is_some() {
        let before = usize::try_from(opts.before_context.unwrap_or(0).max(0)).unwrap_or(0);
        let after = usize::try_from(opts.after_context.unwrap_or(0).max(0)).unwrap_or(0);
        context = Some((before, after));
    }

    // ---- exclude lines
    let mut exclude_lines: FxHashSet<String> = FxHashSet::default();
    if let Some(xf) = &opts.exclude_file {
        for f in flatten(xf) {
            let bytes = std::fs::read(&f).map_err(|e| Failure::Io(e.to_string()))?;
            let body = String::from_utf8_lossy(&bytes);
            for line in body.split_inclusive('\n') {
                exclude_lines.insert(text::rstrip(line).to_string());
            }
        }
    }

    // ---- skip globs
    let skip_patterns = opts.skip.as_ref().map_or_else(Vec::new, |s| flatten(s));
    let glob = GlobMatch::new(&skip_patterns).map_err(|_| {
        usage_error(
            "ERROR: --skip/-S has been fed an invalid glob, try escaping special characters",
        )
    })?;

    if opts.files.is_empty() {
        opts.files.push(".".to_string());
    }

    let engine_opts = Options {
        colors,
        write_changes: opts.write_changes,
        summary: summary_on,
        count: opts.count,
        quiet_level: u32::try_from(opts.quiet_level).unwrap_or(0),
        interactive: u8::try_from(opts.interactive).unwrap_or(0),
        check_filenames: opts.check_filenames,
        check_hidden: opts.check_hidden,
        hard_encoding_detection: opts.hard_encoding_detection,
        stdin_single_line: opts.stdin_single_line,
        ignore_sic: opts.ignore_sic,
        context,
    };
    let engine = Engine::new(
        &dict,
        engine_opts.clone(),
        EngineInputs {
            word_regex,
            ignore_regex: opts.ignore_regex.clone(),
            uri_regex: opts.uri_regex.clone(),
            ignore_multiline_regex: opts.ignore_multiline_regex.clone(),
            ignore_words_cased: ignore_cased,
            uri_ignore_words: uri_ignore,
            exclude_lines,
        },
    )
    .map_err(|e| usage_error(format!("ERROR: {e}")))?;

    let targets = discover::walk(&opts.files, &glob, opts.check_hidden)
        .map_err(|e| Failure::Io(e.to_string()))?;

    let interactive = engine_opts.interactive > 0;
    let outcomes: Vec<CheckOutcome> = if interactive {
        let mut sink = StdoutPrompter {
            out: std::io::stdout(),
            input: std::io::stdin(),
        };
        let mut v = Vec::new();
        for t in &targets {
            v.push(check_one(&engine, t, Some(&mut sink)));
        }
        v
    } else {
        use rayon::prelude::*;
        targets
            .par_iter()
            .map(|t| check_one(&engine, t, None))
            .collect()
    };

    let mut bad_count = 0i64;
    let mut any_changed = false;
    let mut summary_items: Vec<(String, u32)> = Vec::new();
    {
        let mut out = std::io::stdout().lock();
        let mut err = std::io::stderr().lock();
        let mut wrote_stdin_body = false;
        for o in &outcomes {
            let _ = out.write_all(o.stdout.as_bytes());
            let _ = err.write_all(o.stderr.as_bytes());
            bad_count += o.bad_count;
            any_changed |= o.changed;
            summary_items.extend(o.summary.iter().cloned());
            if o.stdout.starts_with("---\n") {
                wrote_stdin_body = true;
            }
        }
        let _ = wrote_stdin_body;
        if summary_on {
            let merged = merge_summary(summary_items);
            let _ = writeln!(out, "\n-------8<-------\nSUMMARY:");
            let _ = writeln!(out, "{}", codespell_core::report::format_summary(&merged));
        }
        if opts.count {
            let _ = writeln!(err, "{bad_count}");
        }
        let _ = out.flush();
        let _ = err.flush();
    }

    // Port extension: `-w` normally exits 0 even when it rewrote files.
    let non_zero = bad_count > 0 || (opts.exit_non_zero_on_fix && any_changed);
    Ok(if non_zero { EX_DATAERR } else { EX_OK })
}

/// Best-effort translation of a Rust regex error into Python `re.error`'s
/// wording. Unmapped cases fall back to the Rust message; see DIVERGENCES.md.
fn py_regex_error(e: &regex::Error) -> String {
    let s = e.to_string();
    if s.contains("unclosed character class") {
        return "unterminated character set at position 0".to_string();
    }
    if s.contains("unclosed group") {
        return "missing ), unterminated subpattern at position 0".to_string();
    }
    if s.contains("repetition operator missing expression") {
        return "nothing to repeat at position 0".to_string();
    }
    if s.contains("unrecognized escape") {
        return "bad escape".to_string();
    }
    s.lines()
        .next()
        .unwrap_or("invalid regular expression")
        .to_string()
}

/// `_codespell.process_ignore_words` over a comma separated option.
fn parse_ignore_words(option: Option<&[String]>) -> (FxHashSet<String>, FxHashSet<String>) {
    let mut lower = FxHashSet::default();
    let mut cased = FxHashSet::default();
    if let Some(list) = option {
        for item in list {
            for word in item.split(',') {
                let w = text::strip(word);
                if w == w.to_lowercase() {
                    lower.insert(w.to_string());
                } else {
                    cased.insert(w.to_string());
                }
            }
        }
    }
    (lower, cased)
}

/// `flatten_clean_comma_separated_arguments`.
fn flatten(arguments: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for arg in arguments {
        for item in arg.split(',') {
            if !item.is_empty() {
                out.push(text::strip(item).to_string());
            }
        }
    }
    out
}

/// Check one target, writing the file when `-w` changed it.
fn check_one(
    engine: &Engine<'_>,
    target: &Target,
    mut interact: Option<&mut StdoutPrompter>,
) -> CheckOutcome {
    if target.display == "-" {
        let mut stdin = std::io::stdin().lock();
        let text = match engine::read_stdin_text(&mut stdin) {
            Ok(t) => t,
            Err(e) => {
                return CheckOutcome {
                    stderr: format!("ERROR: {e}\n"),
                    ..CheckOutcome::default()
                };
            }
        };
        let mut o = engine.check_text_with(
            "-",
            &text,
            interact.as_deref_mut().map(|i| i as &mut dyn Interact),
        );
        if o.changed {
            // `parse_file` prints the rewritten content after a `---` marker.
            let mut s = String::from("---\n");
            if let Some(lines) = &o.lines {
                for l in lines {
                    s.push_str(l);
                }
            }
            s.push_str(&o.stdout);
            o.stdout = s;
        }
        return o;
    }

    let path = &target.path;
    if !path.is_file() {
        return CheckOutcome::default();
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            let mut o = CheckOutcome::default();
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                o.stderr = format!("WARNING: Permission denied: {}\n", target.display);
            }
            return o;
        }
    };
    let mut o = CheckOutcome::default();
    if !text::is_text_file(&bytes) {
        if engine.opts.quiet_level & Quiet::BINARY_FILE == 0 {
            o.stderr = format!("WARNING: Binary file: {}\n", target.display);
        }
        return o;
    }
    let (body, encoding, warn) = if engine.opts.hard_encoding_detection {
        decode_detected(&bytes, engine.opts.quiet_level)
    } else {
        text::decode_internal(&target.display, &bytes, engine.opts.quiet_level)
    };
    o.stderr = warn;
    let mut res = engine.check_text_with(&target.display, &body, interact);
    res.stderr = format!("{}{}", o.stderr, res.stderr);
    if res.changed {
        if let Some(lines) = &res.lines {
            if let Err(e) = write_atomic(path, lines, encoding) {
                use std::fmt::Write as _;
                let _ = writeln!(res.stderr, "ERROR: {e}");
            }
        }
    }
    res
}

/// `-e`: chardet-equivalent detection. Divergences are documented.
fn decode_detected(bytes: &[u8], quiet: u32) -> (String, Encoding, String) {
    let mut det = chardetng::EncodingDetector::new();
    det.feed(bytes, true);
    let enc = det.guess(None, true);
    let label = enc.name();
    if let Ok(s) = std::str::from_utf8(bytes) {
        if enc == encoding_rs::UTF_8 {
            return (s.to_string(), Encoding::Utf8, String::new());
        }
    }
    let (decoded, _, _) = enc.decode(bytes);
    let (index, label): (u8, &'static str) = if enc == encoding_rs::WINDOWS_1252 {
        (1, "Windows-1252")
    } else if enc == encoding_rs::UTF_8 {
        (0, "utf-8")
    } else {
        (2, leak_label(label))
    };
    let _ = quiet;
    (
        decoded.into_owned(),
        Encoding::Detected { label, index },
        String::new(),
    )
}

fn leak_label(label: &str) -> &'static str {
    // chardetng returns labels from a fixed, static table.
    match label {
        "windows-1252" => "Windows-1252",
        "ISO-8859-1" => "ISO-8859-1",
        "UTF-8" => "utf-8",
        "UTF-16LE" => "UTF-16LE",
        "UTF-16BE" => "UTF-16BE",
        other => Box::leak(other.to_string().into_boxed_str()),
    }
}

/// Write a fixed file atomically, preserving the original permissions and
/// following symlinks the way `open(path, "w")` would.
fn write_atomic(path: &Path, lines: &[String], encoding: Encoding) -> std::io::Result<()> {
    let target: PathBuf = match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => std::fs::canonicalize(path)?,
        _ => path.to_path_buf(),
    };
    let mut body = String::with_capacity(lines.iter().map(String::len).sum());
    for l in lines {
        body.push_str(l);
    }
    let encoded = text::encode(&body, encoding);
    let dir = target.parent().unwrap_or_else(|| Path::new("."));
    let tmp = dir.join(format!(
        ".{}.codespell-rs.tmp",
        target
            .file_name()
            .map_or_else(|| "out".into(), |f| f.to_string_lossy())
    ));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&encoded)?;
        f.sync_all().ok();
    }
    if let Ok(m) = std::fs::metadata(&target) {
        let _ = std::fs::set_permissions(&tmp, m.permissions());
    }
    std::fs::rename(&tmp, &target)
}

/// Prompt driver: flushes buffered findings, asks, reads a line.
struct StdoutPrompter {
    out: std::io::Stdout,
    input: std::io::Stdin,
}

impl Interact for StdoutPrompter {
    fn flush(&mut self, pending: &mut String) {
        let mut lock = self.out.lock();
        let _ = lock.write_all(pending.as_bytes());
        let _ = lock.flush();
        pending.clear();
    }

    fn read_line(&mut self) -> Option<String> {
        let mut s = String::new();
        // EOF and a read error both mean "no answer", exactly like the oracle's
        // `sys.stdin.readline()` returning "".
        match std::io::Stdin::read_line(&self.input, &mut s) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(s.trim_end_matches('\n').trim_end_matches('\r').to_string()),
        }
    }
}

fn print_out(s: &str) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(s.as_bytes());
    let _ = out.flush();
}

#[allow(unused)]
fn unused(_: BTreeMap<String, u32>) {}
