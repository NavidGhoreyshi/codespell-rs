//! Command-line parsing that reproduces Python `argparse` closely enough that
//! scripts keying off usage errors keep working: prefix abbreviation, clustered
//! short flags, `@PATH` argument files, negative-number positionals, and the
//! exact `usage:` / `error:` wording and exit code 2.
//!
//! `prog` comes from `argv[0]` exactly as argparse does, so installing the
//! binary as `codespell` makes the messages byte-identical to upstream.

use std::io::IsTerminal;

use crate::help;

// argparse exits 2 for every parse failure, which main.rs hardcodes.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `store_true` / `store_false`
    Flag(bool),
    /// `action="store"`
    Store,
    /// `action="append"`
    Append,
    /// `type=int`
    Int,
    /// `action="version"`
    Version,
    /// `-h`
    Help,
}

pub struct OptSpec {
    pub short: Option<char>,
    pub long: Option<&'static str>,
    pub dest: &'static str,
    pub kind: Kind,
    /// Metavar for the usage/help text (argparse derives it from `dest` if unset).
    pub metavar: &'static str,
    /// `choices` for int options: an inclusive range.
    pub choices: Option<(i64, i64)>,
    pub help: &'static str,
    /// `False` mirrors argparse's `help=SUPPRESS`: the option is accepted but
    /// never appears in `usage:` or `-h`, which keeps those byte-identical to
    /// the oracle while still allowing port extensions.
    pub visible: bool,
}

const fn opt(
    short: Option<char>,
    long: &'static str,
    dest: &'static str,
    kind: Kind,
    metavar: &'static str,
    choices: Option<(i64, i64)>,
    help: &'static str,
) -> OptSpec {
    OptSpec {
        short,
        long: Some(long),
        dest,
        kind,
        metavar,
        choices,
        help,
        visible: true,
    }
}

/// The option table, in argparse registration order (which drives both the
/// usage line and the help body).
pub static OPTIONS: &[OptSpec] = &[
    opt(None, "version", "version", Kind::Version, "", None, "show program's version number and exit"),
    opt(Some('d'), "disable-colors", "colors", Kind::Flag(false), "", None, "disable colors, even when printing to terminal"),
    opt(Some('c'), "enable-colors", "colors", Kind::Flag(true), "", None, "enable colors, even when not printing to terminal"),
    opt(Some('w'), "write-changes", "write_changes", Kind::Flag(true), "", None, "write changes in place if possible"),
    opt(
        Some('D'),
        "dictionary",
        "dictionary",
        Kind::Append,
        "DICTIONARY",
        None,
        "comma-separated list of custom dictionary files that contain spelling corrections. If this flag is not specified or equals \"-\" then the default dictionary is used.",
    ),
    opt(
        None,
        "builtin",
        "builtin",
        Kind::Store,
        "BUILTIN-LIST",
        None,
        // Filled in by `help::builtin_help`.
        "",
    ),
    opt(
        None,
        "ignore-regex",
        "ignore_regex",
        Kind::Store,
        "IGNORE_REGEX",
        None,
        "regular expression that is used to find patterns to ignore by treating as whitespace. When writing regular expressions, consider ensuring there are boundary non-word chars, e.g., \"\\bmatch\\b\". Defaults to empty/disabled.",
    ),
    opt(
        None,
        "ignore-multiline-regex",
        "ignore_multiline_regex",
        Kind::Store,
        "IGNORE_MULTILINE_REGEX",
        None,
        "regular expression that is used to ignore text that may span multi-line regions. The regex is run with re.DOTALL. For example to allow skipping of regions of Python code using begin/end comments one could use: --ignore-multiline-regex '# codespell:ignore-begin *\\n.*# codespell:ignore-end *\\n'. Defaults to empty/disabled.",
    ),
    opt(
        Some('I'),
        "ignore-words",
        "ignore_words",
        Kind::Append,
        "FILES",
        None,
        "comma-separated list of files that contain words to be ignored by codespell. Files must contain 1 word per line. Words are case sensitive based on how they are written in the dictionary file.",
    ),
    opt(
        Some('L'),
        "ignore-words-list",
        "ignore_words_list",
        Kind::Append,
        "WORDS",
        None,
        "comma-separated list of words to be ignored by codespell. Words are case sensitive based on how they are written in the dictionary file.",
    ),
    opt(
        None,
        "uri-ignore-words-list",
        "uri_ignore_words_list",
        Kind::Append,
        "WORDS",
        None,
        "comma-separated list of words to be ignored by codespell in URIs and emails only. Words are case sensitive based on how they are written in the dictionary file. If set to \"*\", all misspelling in URIs and emails will be ignored.",
    ),
    opt(
        Some('r'),
        "regex",
        "regex",
        Kind::Store,
        "REGEX",
        None,
        "regular expression that is used to find words. By default any alphanumeric character, the underscore, the hyphen, and the apostrophe are used to build words. This option cannot be specified together with --write-changes.",
    ),
    opt(
        None,
        "uri-regex",
        "uri_regex",
        Kind::Store,
        "URI_REGEX",
        None,
        "regular expression that is used to find URIs and emails. A default expression is provided.",
    ),
    opt(Some('s'), "summary", "summary", Kind::Flag(true), "", None, "print summary of fixes"),
    opt(
        None,
        "count",
        "count",
        Kind::Flag(true),
        "",
        None,
        "print the number of errors as the last line of stderr",
    ),
    opt(
        Some('S'),
        "skip",
        "skip",
        Kind::Append,
        "SKIP",
        None,
        "comma-separated list of files to skip. It accepts globs as well. E.g.: if you want codespell to skip .eps and .txt files, you'd give \"*.eps,*.txt\" to this option.",
    ),
    opt(
        Some('x'),
        "exclude-file",
        "exclude_file",
        Kind::Append,
        "FILES",
        None,
        "ignore whole lines that match those in the comma-separated list of files EXCLUDE. The lines in these files should match the to-be-excluded lines exactly",
    ),
    opt(
        Some('i'),
        "interactive",
        "interactive",
        Kind::Int,
        "MODE",
        Some((0, 3)),
        "set interactive mode when writing changes:\n- 0: no interactivity.\n- 1: ask for confirmation.\n- 2: ask user to choose one fix when more than one is available.\n- 3: both 1 and 2",
    ),
    opt(
        Some('q'),
        "quiet-level",
        "quiet_level",
        Kind::Int,
        "LEVEL",
        Some((0, 63)),
        "bitmask that allows suppressing messages:\n- 0: print all messages.\n- 1: disable warnings about wrong encoding.\n- 2: disable warnings about binary files.\n- 4: omit warnings about automatic fixes that were disabled in the dictionary.\n- 8: don't print anything for non-automatic fixes.\n- 16: don't print the list of fixed files.\n- 32: don't print configuration files.\nAs usual with bitmasks, these levels can be combined; e.g. use 3 for levels 1+2, 7 for 1+2+4, 23 for 1+2+4+16, etc. The default mask is 34.",
    ),
    opt(
        Some('e'),
        "hard-encoding-detection",
        "hard_encoding_detection",
        Kind::Flag(true),
        "",
        None,
        "use chardet to detect the encoding of each file. This can slow down codespell, but is more reliable in detecting encodings other than utf-8, iso8859-1, and ascii.",
    ),
    opt(Some('f'), "check-filenames", "check_filenames", Kind::Flag(true), "", None, "check file names as well"),
    opt(
        Some('H'),
        "check-hidden",
        "check_hidden",
        Kind::Flag(true),
        "",
        None,
        "check hidden files and directories (those starting with \".\") as well.",
    ),
    opt(Some('A'), "after-context", "after_context", Kind::Int, "LINES", None, "print LINES of trailing context"),
    opt(Some('B'), "before-context", "before_context", Kind::Int, "LINES", None, "print LINES of leading context"),
    opt(Some('C'), "context", "context", Kind::Int, "LINES", None, "print LINES of surrounding context"),
    opt(
        None,
        "ignore-sic",
        "ignore_sic",
        Kind::Flag(true),
        "",
        None,
        "ignore a misspelling immediately followed by the editorial \"[sic]\" marker (optionally preceded by a closing quote).",
    ),
    opt(
        None,
        "stdin-single-line",
        "stdin_single_line",
        Kind::Flag(true),
        "",
        None,
        "output just a single line for each misspelling in stdin mode",
    ),
    opt(None, "config", "config", Kind::Store, "CONFIG", None, "path to config file."),
    opt(None, "toml", "toml", Kind::Store, "TOML", None, "path to a pyproject.toml file."),
    // Port extension, hidden from usage/help so those stay byte-identical.
    OptSpec {
        short: None,
        long: Some("exit-non-zero-on-fix"),
        dest: "exit_non_zero_on_fix",
        kind: Kind::Flag(true),
        metavar: "",
        choices: None,
        help: "",
        visible: false,
    },
];

/// Parsed options. Field default values mirror argparse's.
///
/// One field per flag, deliberately: it is a transcription of the oracle's
/// argparse namespace, so `args.rs` can be diffed against `_codespell.py`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug)]
pub struct Args {
    pub colors: bool,
    pub write_changes: bool,
    pub dictionary: Option<Vec<String>>,
    pub builtin: String,
    pub ignore_regex: Option<String>,
    pub ignore_multiline_regex: Option<String>,
    pub ignore_words: Option<Vec<String>>,
    pub ignore_words_list: Option<Vec<String>>,
    pub uri_ignore_words_list: Option<Vec<String>>,
    pub regex: Option<String>,
    pub uri_regex: Option<String>,
    pub summary: bool,
    pub count: bool,
    pub skip: Option<Vec<String>>,
    pub exclude_file: Option<Vec<String>>,
    pub interactive: i32,
    pub quiet_level: i32,
    pub hard_encoding_detection: bool,
    pub check_filenames: bool,
    pub check_hidden: bool,
    pub after_context: Option<i32>,
    pub before_context: Option<i32>,
    pub context: Option<i32>,
    pub ignore_sic: bool,
    pub stdin_single_line: bool,
    pub exit_non_zero_on_fix: bool,
    pub config: Option<String>,
    pub toml: Option<String>,
    pub files: Vec<String>,
}

impl Args {
    #[must_use]
    pub fn defaults() -> Self {
        Self {
            colors: supports_ansi_colors(),
            write_changes: false,
            dictionary: None,
            builtin: "clear,rare".to_string(),
            ignore_regex: None,
            ignore_multiline_regex: None,
            ignore_words: None,
            ignore_words_list: None,
            uri_ignore_words_list: None,
            regex: None,
            uri_regex: None,
            summary: false,
            count: false,
            skip: None,
            exclude_file: None,
            interactive: 0,
            quiet_level: 34,
            hard_encoding_detection: false,
            check_filenames: false,
            check_hidden: false,
            after_context: None,
            before_context: None,
            context: None,
            ignore_sic: false,
            stdin_single_line: false,
            exit_non_zero_on_fix: false,
            config: None,
            toml: None,
            files: Vec::new(),
        }
    }

    fn set_flag(&mut self, dest: &str, value: bool) {
        match dest {
            "colors" => self.colors = value,
            "write_changes" => self.write_changes = value,
            "summary" => self.summary = value,
            "count" => self.count = value,
            "hard_encoding_detection" => self.hard_encoding_detection = value,
            "check_filenames" => self.check_filenames = value,
            "check_hidden" => self.check_hidden = value,
            "ignore_sic" => self.ignore_sic = value,
            "stdin_single_line" => self.stdin_single_line = value,
            "exit_non_zero_on_fix" => self.exit_non_zero_on_fix = value,
            _ => unreachable!("unknown flag dest {dest}"),
        }
    }

    fn set_value(&mut self, dest: &str, value: String) {
        match dest {
            "builtin" => self.builtin = value,
            "ignore_regex" => self.ignore_regex = Some(value),
            "ignore_multiline_regex" => self.ignore_multiline_regex = Some(value),
            "regex" => self.regex = Some(value),
            "uri_regex" => self.uri_regex = Some(value),
            "config" => self.config = Some(value),
            "toml" => self.toml = Some(value),
            _ => unreachable!("unknown value dest {dest}"),
        }
    }

    fn set_int(&mut self, dest: &str, value: i32) {
        match dest {
            "interactive" => self.interactive = value,
            "quiet_level" => self.quiet_level = value,
            "after_context" => self.after_context = Some(value),
            "before_context" => self.before_context = Some(value),
            "context" => self.context = Some(value),
            _ => unreachable!("unknown int dest {dest}"),
        }
    }

    fn append(&mut self, dest: &str, value: String) {
        let slot = match dest {
            "dictionary" => &mut self.dictionary,
            "ignore_words" => &mut self.ignore_words,
            "ignore_words_list" => &mut self.ignore_words_list,
            "uri_ignore_words_list" => &mut self.uri_ignore_words_list,
            "skip" => &mut self.skip,
            "exclude_file" => &mut self.exclude_file,
            _ => unreachable!("unknown append dest {dest}"),
        };
        slot.get_or_insert_with(Vec::new).push(value);
    }
}

/// `_supports_ansi_colors()` for the platforms we target: a TTY means colour.
#[must_use]
pub fn supports_ansi_colors() -> bool {
    #[cfg(windows)]
    {
        // Windows Terminal enables ANSI by default; conhost does not. The
        // upstream check queries the console mode, which needs the Win32 API.
        // TODO(windows): port GetConsoleMode once the Windows CI job exists.
        std::io::stdout().is_terminal()
    }
    #[cfg(not(windows))]
    {
        std::io::stdout().is_terminal()
    }
}

/// A parse failure: the message argparse would print after `prog: error: `.
#[derive(Debug)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What the caller should do instead of continuing.
///
/// `Ok` is boxed because `Args` is large and the help/version variants are not;
/// this is a once-per-process value, not a hot path.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Parsed {
    Ok(Args),
    /// `-h`: the text to print on stdout, exit 0.
    Help(String),
    /// `--version`: the text to print on stdout, exit 0.
    Version(String),
}

/// Parse `argv` (without the program name) plus the display name.
pub fn parse(prog: &str, argv: &[String], version_text: &str) -> Result<Parsed, ParseError> {
    let expanded = expand_at_files(argv)?;
    let mut ns = Args::defaults();
    parse_into(prog, &expanded, &mut ns, version_text, true)
}

/// Re-parse with an existing namespace (`parse_args(ns, namespace=options)`).
pub fn parse_over(
    prog: &str,
    argv: &[String],
    base: Args,
    version_text: &str,
) -> Result<Parsed, ParseError> {
    let expanded = expand_at_files(argv)?;
    let mut ns = base;
    parse_into(prog, &expanded, &mut ns, version_text, false)
}

// A faithful transcription of argparse's scan loop: splitting it into smaller
// functions would obscure the token-by-token correspondence with the original.
#[allow(clippy::too_many_lines)]
fn parse_into(
    prog: &str,
    argv: &[String],
    ns: &mut Args,
    version_text: &str,
    _fresh: bool,
) -> Result<Parsed, ParseError> {
    let mut extras: Vec<String> = Vec::new();
    let mut i = 0;
    let mut only_positional = false;
    while i < argv.len() {
        let tok = &argv[i];
        if only_positional {
            ns.files.push(tok.clone());
            i += 1;
            continue;
        }
        if tok == "--" {
            only_positional = true;
            i += 1;
            continue;
        }
        if let Some(rest) = tok.strip_prefix("--") {
            let (name, inline_val) = match rest.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (rest, None),
            };
            let spec = match resolve_long(name) {
                Ok(s) => s,
                Err(ResolveErr::Unknown) => {
                    extras.push(tok.clone());
                    i += 1;
                    continue;
                }
                Err(ResolveErr::Ambiguous(names)) => {
                    return Err(ParseError(format!(
                        "ambiguous option: --{name} could match {}",
                        names.join(", ")
                    )))
                }
            };
            if let Some(v) = inline_val {
                if matches!(spec.kind, Kind::Flag(_) | Kind::Version | Kind::Help) {
                    return Err(ParseError(format!(
                        "argument {}: ignored explicit argument '{}'",
                        action_name(spec),
                        v
                    )));
                }
                consume_value(spec, v, ns, version_text)?;
                i += 1;
                continue;
            }
            if matches!(spec.kind, Kind::Flag(_) | Kind::Version | Kind::Help) {
                if let Kind::Version = spec.kind {
                    return Ok(Parsed::Version(version_text.to_string()));
                }
                if let Kind::Help = spec.kind {
                    return Ok(Parsed::Help(help::render(prog)));
                }
                if let Kind::Flag(v) = spec.kind {
                    ns.set_flag(spec.dest, v);
                }
                i += 1;
                continue;
            }
            match argv.get(i + 1) {
                Some(v) => {
                    consume_value(spec, v.clone(), ns, version_text)?;
                    i += 2;
                }
                None => {
                    return Err(ParseError(format!(
                        "argument {}: expected one argument",
                        action_name(spec)
                    )))
                }
            }
            continue;
        }
        if tok.len() > 1 && tok.starts_with('-') && !is_negative_number(tok) {
            let chars: Vec<char> = tok[1..].chars().collect();
            let mut j = 0;
            while j < chars.len() {
                let c = chars[j];
                let Some(spec) = resolve_short(c) else {
                    extras.push(tok.clone());
                    break;
                };
                if matches!(spec.kind, Kind::Flag(_) | Kind::Version | Kind::Help) {
                    if let Kind::Version = spec.kind {
                        return Ok(Parsed::Version(version_text.to_string()));
                    }
                    if let Kind::Help = spec.kind {
                        return Ok(Parsed::Help(help::render(prog)));
                    }
                    if let Kind::Flag(v) = spec.kind {
                        ns.set_flag(spec.dest, v);
                    }
                    j += 1;
                    continue;
                }
                // Option that takes a value: the rest of the cluster is the value.
                let rest: String = chars[j + 1..].iter().collect();
                if rest.is_empty() {
                    match argv.get(i + 1) {
                        Some(v) => {
                            consume_value(spec, v.clone(), ns, version_text)?;
                            i += 1;
                            j = chars.len();
                        }
                        None => {
                            return Err(ParseError(format!(
                                "argument {}: expected one argument",
                                action_name(spec)
                            )))
                        }
                    }
                } else {
                    consume_value(spec, rest, ns, version_text)?;
                    j = chars.len();
                }
            }
            i += 1;
            continue;
        }
        ns.files.push(tok.clone());
        i += 1;
    }
    if extras.is_empty() {
        Ok(Parsed::Ok(ns.clone()))
    } else {
        Err(ParseError(format!(
            "unrecognized arguments: {}",
            extras.join(" ")
        )))
    }
}

fn consume_value(
    spec: &OptSpec,
    value: String,
    ns: &mut Args,
    _version: &str,
) -> Result<(), ParseError> {
    match spec.kind {
        Kind::Append => {
            ns.append(spec.dest, value);
            Ok(())
        }
        Kind::Store => {
            ns.set_value(spec.dest, value);
            Ok(())
        }
        Kind::Int => match value.trim().parse::<i64>() {
            Ok(n) => {
                if let Some((lo, hi)) = spec.choices {
                    if n < lo || n > hi {
                        let choices = (lo..=hi)
                            .map(|x| x.to_string())
                            .collect::<Vec<_>>()
                            .join(", ");
                        return Err(ParseError(format!(
                            "argument {}: invalid choice: '{}' (choose from {})",
                            action_name(spec),
                            value,
                            choices
                        )));
                    }
                }
                ns.set_int(spec.dest, i32::try_from(n).unwrap_or(0));
                Ok(())
            }
            Err(_) => Err(ParseError(format!(
                "argument {}: invalid int value: '{}'",
                action_name(spec),
                value
            ))),
        },
        _ => unreachable!(),
    }
}

/// `_get_action_name`: `-i/--interactive`.
fn action_name(spec: &OptSpec) -> String {
    let mut parts = Vec::new();
    if let Some(c) = spec.short {
        parts.push(format!("-{c}"));
    }
    if let Some(l) = spec.long {
        parts.push(format!("--{l}"));
    }
    parts.join("/")
}

fn resolve_short(c: char) -> Option<&'static OptSpec> {
    if c == 'h' {
        return Some(HELP_SPEC);
    }
    OPTIONS.iter().find(|o| o.short == Some(c))
}

pub static HELP_SPEC: &OptSpec = &OptSpec {
    short: Some('h'),
    long: Some("help"),
    dest: "help",
    kind: Kind::Help,
    metavar: "",
    choices: None,
    help: "show this help message and exit",
    visible: true,
};

enum ResolveErr {
    Unknown,
    Ambiguous(Vec<String>),
}

fn resolve_long(name: &str) -> Result<&'static OptSpec, ResolveErr> {
    if name == "help" {
        return Ok(HELP_SPEC);
    }
    let mut exact = None;
    let mut prefix: Vec<&'static OptSpec> = Vec::new();
    for o in OPTIONS {
        if let Some(l) = o.long {
            if l == name {
                exact = Some(o);
                break;
            }
            if l.starts_with(name) {
                prefix.push(o);
            }
        }
    }
    if let Some(o) = exact {
        return Ok(o);
    }
    match prefix.len() {
        0 => Err(ResolveErr::Unknown),
        1 => Ok(prefix[0]),
        _ => {
            // argparse lists the candidates in registration order, not sorted.
            let names: Vec<String> = prefix
                .iter()
                .filter_map(|o| o.long.map(|l| format!("--{l}")))
                .collect();
            Err(ResolveErr::Ambiguous(names))
        }
    }
}

fn is_negative_number(tok: &str) -> bool {
    let b = tok.as_bytes();
    if b.len() < 2 || b[0] != b'-' {
        return false;
    }
    // argparse's _negative_number_matcher: ^-\d+$|^-\d*\.\d+$
    let rest = &tok[1..];
    if rest.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    match rest.split_once('.') {
        Some((a, b)) => {
            a.chars().all(|c| c.is_ascii_digit())
                && b.chars().all(|c| c.is_ascii_digit())
                && !b.is_empty()
        }
        None => false,
    }
}

/// `fromfile_prefix_chars="@"`: replace each `@PATH` argument with the lines of
/// that file, shlex-split. argparse does **not** recurse, and a missing file is
/// an immediate error carrying the `OSError` text.
fn expand_at_files(argv: &[String]) -> Result<Vec<String>, ParseError> {
    let mut out = Vec::new();
    for tok in argv {
        match tok.strip_prefix('@') {
            Some(path) if !path.is_empty() => {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| ParseError(os_error_text(&e, path)))?;
                for line in text.lines() {
                    out.extend(shlex_split(line).map_err(ParseError)?);
                }
            }
            _ => out.push(tok.clone()),
        }
    }
    Ok(out)
}

/// Python's `str(OSError)` for the common cases: `[Errno 2] No such file or
/// directory: 'x'`.
fn os_error_text(e: &std::io::Error, path: &str) -> String {
    let (code, msg) = match e.kind() {
        std::io::ErrorKind::NotFound => (2, "No such file or directory"),
        std::io::ErrorKind::PermissionDenied => (13, "Permission denied"),
        std::io::ErrorKind::IsADirectory => (21, "Is a directory"),
        _ => return e.to_string(),
    };
    format!("[Errno {code}] {msg}: '{path}'")
}

/// Python `shlex.split` (POSIX mode).
pub fn shlex_split(line: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_word = false;
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(ch) => cur.push(ch),
                        None => return Err("No closing quotation".to_string()),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(n @ ('"' | '\\' | '$' | '`')) => cur.push(n),
                            Some(n) => {
                                cur.push('\\');
                                cur.push(n);
                            }
                            None => return Err("No escaped character".to_string()),
                        },
                        Some(ch) => cur.push(ch),
                        None => return Err("No closing quotation".to_string()),
                    }
                }
            }
            '\\' => match chars.next() {
                Some(n) => {
                    cur.push(n);
                    in_word = true;
                }
                None => return Err("No escaped character".to_string()),
            },
            '#' if !in_word => {
                // Comment: everything to end of line.
                for ch in chars.by_ref() {
                    if ch == '\n' {
                        break;
                    }
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        out.push(cur);
    }
    Ok(out)
}

/// The `usage:` block, wrapped exactly as argparse wraps it.
#[must_use]
pub fn format_usage(prog: &str, width: usize) -> String {
    let prefix = "usage: ";
    let mut opt_parts: Vec<String> = Vec::new();
    opt_parts.push("[-h]".to_string());
    for o in OPTIONS.iter().filter(|o| o.visible) {
        if matches!(o.kind, Kind::Flag(_) | Kind::Version | Kind::Help) {
            let flag = o
                .short
                .map_or_else(|| format!("--{}", o.long.unwrap()), |c| format!("-{c}"));
            opt_parts.push(format!("[{flag}]"));
        } else {
            let flag = o
                .short
                .map_or_else(|| format!("--{}", o.long.unwrap()), |c| format!("-{c}"));
            opt_parts.push(format!("[{flag} {}]", o.metavar));
        }
    }
    let pos_parts = vec!["[files ...]".to_string()];

    let lines: Vec<String> = if prefix.len() + prog.len() <= (width * 3) / 4 {
        let indent = " ".repeat(prefix.len() + prog.len() + 1);
        let mut parts = vec![prog.to_string()];
        parts.extend(opt_parts);
        let mut all = get_lines(&parts, &indent, Some(prefix), width);
        all.extend(get_lines(&pos_parts, &indent, None, width));
        all
    } else {
        let indent = " ".repeat(prefix.len());
        let mut parts = vec![prog.to_string()];
        parts.extend(opt_parts);
        parts.extend(pos_parts);
        get_lines(&parts, &indent, Some(prefix), width)
    };
    lines.join("\n")
}

/// argparse's `HelpFormatter._format_usage.get_lines`.
fn get_lines(parts: &[String], indent: &str, prefix: Option<&str>, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line: Vec<String> = Vec::new();
    // argparse starts the counter at `len(prefix) - 1` so the first part is
    // measured together with the prefix; both lengths are non-zero here.
    let mut line_len = prefix
        .map_or_else(|| indent.len(), str::len)
        .saturating_sub(1);
    for part in parts {
        if line_len + 1 + part.chars().count() > width && !line.is_empty() {
            lines.push(format!("{indent}{}", line.join(" ")));
            line.clear();
            line_len = indent.len().saturating_sub(1);
        }
        line.push(part.clone());
        line_len += 1 + part.chars().count();
    }
    if !line.is_empty() {
        lines.push(format!("{indent}{}", line.join(" ")));
    }
    if let Some(p) = prefix {
        if let Some(first) = lines.first_mut() {
            *first = format!("{p}{}", &first[indent.len()..]);
        }
    }
    lines
}

/// `COLUMNS`-aware text width, defaulting to 80 like `shutil.get_terminal_size`.
#[must_use]
pub fn text_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|w| *w >= 20)
        .unwrap_or(80)
        - 2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &str) -> Vec<String> {
        shlex_split(s).unwrap()
    }

    fn ok(s: &str) -> Args {
        match parse("codespell", &argv(s), "2.4.3").unwrap() {
            Parsed::Ok(a) => a,
            other => panic!("expected Ok, got {other:?}"),
        }
    }

    #[test]
    fn defaults_match_argparse() {
        let a = ok("");
        assert_eq!(a.builtin, "clear,rare");
        assert_eq!(a.quiet_level, 34);
        assert_eq!(a.interactive, 0);
        assert_eq!(a.files, [] as [std::string::String; 0]);
    }

    #[test]
    fn short_flags_cluster() {
        let a = ok("-wds");
        assert!(a.write_changes && !a.colors && a.summary);
    }

    #[test]
    fn short_option_takes_cluster_tail_as_value() {
        let a = ok("-Dfoo.txt");
        assert_eq!(a.dictionary.unwrap(), vec!["foo.txt"]);
    }

    #[test]
    fn long_options_abbreviate_when_unambiguous() {
        let a = ok("--write");
        assert!(a.write_changes);
    }

    #[test]
    fn ambiguous_abbreviation_is_an_error() {
        let e = parse("codespell", &argv("--i"), "2.4.3").unwrap_err();
        assert!(
            e.0.starts_with("ambiguous option: --i could match"),
            "{}",
            e.0
        );
    }

    #[test]
    fn unknown_option_is_reported_as_unrecognized() {
        let e = parse("codespell", &argv("--nonsense"), "2.4.3").unwrap_err();
        assert_eq!(e.0, "unrecognized arguments: --nonsense");
    }

    #[test]
    fn invalid_choice_lists_the_range() {
        let e = parse("codespell", &argv("-i 9"), "2.4.3").unwrap_err();
        assert_eq!(
            e.0,
            "argument -i/--interactive: invalid choice: '9' (choose from 0, 1, 2, 3)"
        );
    }

    #[test]
    fn invalid_int_names_the_option() {
        let e = parse("codespell", &argv("-q x"), "2.4.3").unwrap_err();
        assert_eq!(e.0, "argument -q/--quiet-level: invalid int value: 'x'");
    }

    #[test]
    fn negative_numbers_are_positional() {
        let a = ok("-1");
        assert_eq!(a.files, vec!["-1"]);
    }

    #[test]
    fn dash_is_a_positional() {
        let a = ok("-");
        assert_eq!(a.files, vec!["-"]);
    }

    #[test]
    fn double_dash_stops_option_parsing() {
        let a = ok("-- -w");
        assert!(!a.write_changes);
        assert_eq!(a.files, vec!["-w"]);
    }

    #[test]
    fn appends_accumulate() {
        let a = ok("-L foo -L bar -Lbaz");
        assert_eq!(a.ignore_words_list.unwrap(), vec!["foo", "bar", "baz"]);
    }

    #[test]
    fn usage_wraps_like_argparse() {
        let got = format_usage("codespell", 78);
        assert_eq!(
            got,
            "usage: codespell [-h] [--version] [-d] [-c] [-w] [-D DICTIONARY]\n\
             \x20                [--builtin BUILTIN-LIST] [--ignore-regex IGNORE_REGEX]\n\
             \x20                [--ignore-multiline-regex IGNORE_MULTILINE_REGEX] [-I FILES]\n\
             \x20                [-L WORDS] [--uri-ignore-words-list WORDS] [-r REGEX]\n\
             \x20                [--uri-regex URI_REGEX] [-s] [--count] [-S SKIP] [-x FILES]\n\
             \x20                [-i MODE] [-q LEVEL] [-e] [-f] [-H] [-A LINES] [-B LINES]\n\
             \x20                [-C LINES] [--ignore-sic] [--stdin-single-line]\n\
             \x20                [--config CONFIG] [--toml TOML]\n\
             \x20                [files ...]"
        );
    }
}
