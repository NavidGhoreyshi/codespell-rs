//! Configuration files and `@PATH` argument files.
//!
//! codespell reads, in order: `pyproject.toml` (`[tool.codespell]`), `setup.cfg`,
//! `.codespellrc`, then any `--config` file, with later files overriding earlier
//! ones. The merged section is then turned into a synthetic argv that argparse
//! parses *before* the real command line, so the command line wins.
//!
//! The INI reader mirrors `configparser` closely enough to reproduce its
//! behaviour and its error text: lowercase option names, `=` or `:` separators,
//! indented continuation lines, `#`/`;` comment lines, and no inline comments.

use std::path::Path;

/// Why a config file could not be used. The message is already in
/// `configparser.Error.message` form so the CLI can print it verbatim.
#[derive(Debug)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// An ordered `[codespell]` section, preserving first-insertion order while
/// later files replace values in place (configparser semantics).
#[derive(Default, Debug, Clone)]
pub struct Section {
    entries: Vec<(String, String)>,
}

impl Section {
    /// `config[key] = value` for an existing key, or append.
    pub fn set(&mut self, key: String, value: String) {
        if let Some(slot) = self.entries.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = value;
        } else {
            self.entries.push((key, value));
        }
    }

    /// `key in section`, used for configparser's duplicate-option error.
    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.entries.iter().any(|(k, _)| k == key)
    }

    /// Append an indented continuation line to an existing value.
    pub fn push_continuation(&mut self, key: &str, line: &str) {
        if let Some(slot) = self.entries.iter_mut().find(|(k, _)| k == key) {
            slot.1.push('\n');
            slot.1.push_str(line);
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &(String, String)> {
        self.entries.iter()
    }

    /// The synthetic `cfg_args` list: `--key`, then the value when non-blank.
    #[must_use]
    pub fn to_args(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (k, v) in &self.entries {
            out.push(format!("--{k}"));
            if !v.is_empty() {
                out.push(v.clone());
            }
        }
        out
    }
}

/// Read one INI file and return its `[codespell]` section if present.
///
/// # Errors
/// Returns the `configparser`-formatted message for an ill-formed file; the CLI
/// prints it after `ERROR: ill-formed config file: ` and exits 78. A file that
/// cannot be read at all is treated as absent, like `configparser.read`.
pub fn read_ini(path: &Path) -> Result<Option<Section>, ConfigError> {
    let text = match std::fs::read(path) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(_) => return Ok(None),
    };
    parse_ini_str(&text, &path.display().to_string())
}

/// Parse INI text with `configparser` semantics. Split out from `read_ini` so
/// the fuzz target can drive it without touching the filesystem.
///
/// # Errors
/// Same as [`read_ini`]: a message in `configparser.Error.message` form.
pub fn parse_ini_str(text: &str, source: &str) -> Result<Option<Section>, ConfigError> {
    let source = source.to_string();
    let mut cur_section_name: Option<String> = None;
    let mut cur_opt: Option<String> = None;
    let mut indent_level: usize = usize::MAX;
    // configparser keeps options in insertion order, and that order is
    // observable: it decides the order append options are applied in.
    let mut values = Section::default();

    for (lineno, raw_line) in text.split_inclusive('\n').enumerate() {
        let lineno = lineno + 1;
        let line = raw_line.trim_end_matches('\n').trim_end_matches('\r');
        let value = line.trim();
        if value.is_empty() {
            indent_level = usize::MAX;
            continue;
        }
        if value.starts_with('#') || value.starts_with(';') {
            continue;
        }
        let first_nonspace = line.len() - line.trim_start().len();
        if cur_section_name.is_some() && first_nonspace > indent_level {
            // Continuation line of a multi-line value.
            if let Some(key) = cur_opt.clone() {
                values.push_continuation(&key, value);
                continue;
            }
        }
        indent_level = first_nonspace;
        if let Some(name) = parse_section_header(value) {
            if let Some(existing) = &cur_section_name {
                if *existing == name && name == "codespell" {
                    return Err(ConfigError(format!(
                        "Section {} already exists",
                        py_repr(&name)
                    )));
                }
            }
            cur_section_name = Some(name);
            cur_opt = None;
            continue;
        }
        if cur_section_name.is_none() {
            // configparser's MissingSectionHeaderError prints the *raw* line,
            // newline included, through `repr()`.
            return Err(ConfigError(format!(
                "File contains no section headers.\nfile: {}, line: {lineno}\n{}",
                py_repr(&source),
                py_repr(raw_line)
            )));
        }
        match parse_option(value) {
            Some((opt, val)) => {
                let opt = opt.to_lowercase();
                if values.contains(&opt) {
                    return Err(ConfigError(format!(
                        "While reading from {} [line 0]: option {} in section {} already exists",
                        py_repr(&source),
                        py_repr(&opt),
                        py_repr(&cur_section_name.clone().unwrap_or_default())
                    )));
                }
                values.set(opt.clone(), val);
                cur_opt = Some(opt);
            }
            None => {
                return Err(ConfigError(format!(
                    "Source contains parsing errors: {}\n\t[line {lineno:2}]: {}",
                    py_repr(&source),
                    py_repr(raw_line)
                )))
            }
        }
    }

    if cur_section_name.as_deref() == Some("codespell") {
        return Ok(Some(values));
    }
    Ok(None)
}

/// Python's `repr(str)`: single quotes unless the value contains a single quote
/// and no double quote, with backslash escapes.
#[must_use]
pub fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn parse_section_header(line: &str) -> Option<String> {
    if line.len() >= 2 && line.starts_with('[') && line.ends_with(']') {
        line.get(1..line.len() - 1).map(str::to_string)
    } else {
        None
    }
}

fn parse_option(line: &str) -> Option<(String, String)> {
    let idx = line.find(['=', ':'])?;
    let (opt, rest) = line.split_at(idx);
    let opt = opt.trim();
    // configparser's option regex is permissive, but `_read` rejects the line
    // when the name comes out empty (`:value`, `=value`, `:::::::`), which
    // surfaces as a ParsingError rather than an option with an empty name.
    if opt.is_empty() {
        return None;
    }
    let val = rest[1..].trim();
    Some((opt.to_string(), val.to_string()))
}

/// Read `[tool.codespell]` from a TOML file, converting values the way
/// `_toml_to_parseconfig` does: `true` -> empty string, `false` -> omitted,
/// arrays -> comma joined.
///
/// # Errors
/// Returns a message for unparsable TOML, and for a `[tool.codespell]` entry
/// that is not a table.
///
/// # Panics
/// Panics only if the current directory cannot be represented, which cannot
/// happen for a path built from a caller-supplied string.
pub fn read_toml(path: &Path, required: bool) -> Result<Option<Section>, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            if required {
                return Err(ConfigError(format!("{}: {e}", path.display())));
            }
            return Ok(None);
        }
    };
    let doc: toml::Value = text
        .parse()
        .map_err(|e| ConfigError(format!("{}: {e}", path.display())))?;
    let Some(table) = doc.get("tool").and_then(|t| t.get("codespell")) else {
        return Ok(None);
    };
    let Some(map) = table.as_table() else {
        return Err(ConfigError(format!(
            "{}: [tool.codespell] must be a table",
            path.display()
        )));
    };
    let mut sec = Section::default();
    for (k, v) in map {
        let converted = match v {
            toml::Value::Boolean(true) => Some(String::new()),
            toml::Value::Boolean(false) => None,
            toml::Value::Array(items) => {
                Some(items.iter().map(toml_scalar).collect::<Vec<_>>().join(","))
            }
            other => Some(toml_scalar(other)),
        };
        if let Some(val) = converted {
            sec.set(k.to_lowercase(), val);
        }
    }
    Ok(Some(sec))
}

fn toml_scalar(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => s.clone(),
        toml::Value::Integer(i) => i.to_string(),
        toml::Value::Float(f) => f.to_string(),
        toml::Value::Boolean(b) => b.to_string(),
        toml::Value::Datetime(d) => d.to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    #[cfg_attr(miri, ignore = "writes temp files; Miri runs with isolation on")]
    fn ini_sections_and_dash_keys() {
        let dir = std::env::temp_dir().join("cs-cfg-test-1");
        let _ = std::fs::create_dir_all(&dir);
        let p = write(
            &dir,
            "setup.cfg",
            "[codespell]\nskip = *.po,*.ts\nquiet-level = 3\ncount =\n",
        );
        let sec = read_ini(&p).unwrap().unwrap();
        assert_eq!(
            sec.to_args(),
            vec![
                "--skip".to_string(),
                "*.po,*.ts".to_string(),
                "--quiet-level".to_string(),
                "3".to_string(),
                "--count".to_string(),
            ]
        );
    }

    #[test]
    #[cfg_attr(miri, ignore = "writes temp files; Miri runs with isolation on")]
    fn option_names_are_lowercased() {
        let dir = std::env::temp_dir().join("cs-cfg-test-2");
        let _ = std::fs::create_dir_all(&dir);
        let p = write(&dir, "setup.cfg", "[codespell]\nQuiet-Level = 3\n");
        let sec = read_ini(&p).unwrap().unwrap();
        assert_eq!(sec.to_args(), vec!["--quiet-level", "3"]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "writes temp files; Miri runs with isolation on")]
    fn continuation_lines_join_with_newlines() {
        let dir = std::env::temp_dir().join("cs-cfg-test-3");
        let _ = std::fs::create_dir_all(&dir);
        let p = write(&dir, "setup.cfg", "[codespell]\nskip = *.po,\n    *.ts\n");
        let sec = read_ini(&p).unwrap().unwrap();
        assert_eq!(sec.to_args(), vec!["--skip", "*.po,\n*.ts"]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "writes temp files; Miri runs with isolation on")]
    fn missing_section_header_is_an_error() {
        let dir = std::env::temp_dir().join("cs-cfg-test-4");
        let _ = std::fs::create_dir_all(&dir);
        let p = write(&dir, "setup.cfg", "skip = x\n");
        let err = read_ini(&p).unwrap_err();
        assert!(err.0.starts_with("File contains no section headers."));
    }

    #[test]
    #[cfg_attr(miri, ignore = "writes temp files; Miri runs with isolation on")]
    fn absent_files_are_ignored() {
        let p = Path::new("/nonexistent/definitely/not/here.cfg");
        assert!(read_ini(p).unwrap().is_none());
    }

    #[test]
    #[cfg_attr(miri, ignore = "writes temp files; Miri runs with isolation on")]
    fn toml_booleans_arrays_and_false() {
        let dir = std::env::temp_dir().join("cs-cfg-test-5");
        let _ = std::fs::create_dir_all(&dir);
        let p = write(
            &dir,
            "pyproject.toml",
            "[tool.codespell]\nskip = '*.po,*.ts'\ncount = true\ncount2 = false\nquiet-level = 3\n",
        );
        let sec = read_toml(&p, false).unwrap().unwrap();
        assert_eq!(
            sec.to_args(),
            vec![
                "--skip".to_string(),
                "*.po,*.ts".to_string(),
                "--count".to_string(),
                "--quiet-level".to_string(),
                "3".to_string(),
            ]
        );
    }

    #[test]
    #[cfg_attr(miri, ignore = "writes temp files; Miri runs with isolation on")]
    fn toml_must_be_a_table() {
        let dir = std::env::temp_dir().join("cs-cfg-test-6");
        let _ = std::fs::create_dir_all(&dir);
        let p = write(&dir, "pyproject.toml", "[tool]\ncodespell = 3\n");
        let err = read_toml(&p, false).unwrap_err();
        assert!(err.0.contains("must be a table"));
    }
}
