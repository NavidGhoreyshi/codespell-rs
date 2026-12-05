//! Output formatting: colours, quiet levels, summaries and the per-file result
//! record that the CLI prints in discovery order.

/// `QuietLevels` from the oracle.
pub struct Quiet;

impl Quiet {
    pub const NONE: u32 = 0;
    pub const ENCODING: u32 = 1;
    pub const BINARY_FILE: u32 = 2;
    pub const DISABLED_FIXES: u32 = 4;
    pub const NON_AUTOMATIC_FIXES: u32 = 8;
    pub const FIXES: u32 = 16;
    pub const CONFIG_FILES: u32 = 32;
    /// `-q`'s default value.
    pub const DEFAULT: u32 = 34;

    /// Bit names, used by the quiet-level unit test and `--help`.
    pub const ALL: &'static [(u32, &'static str)] = &[
        (Self::ENCODING, "wrong encoding warnings"),
        (Self::BINARY_FILE, "binary file warnings"),
        (
            Self::DISABLED_FIXES,
            "warnings about disabled automatic fixes",
        ),
        (Self::NON_AUTOMATIC_FIXES, "reports of non-automatic fixes"),
        (Self::FIXES, "the list of fixed files"),
        (Self::CONFIG_FILES, "the list of configuration files"),
    ];

    #[must_use]
    pub fn describe(level: u32) -> String {
        let mut names = Vec::new();
        let mut names2 = Vec::new();
        for (bit, name) in Self::ALL {
            if level & bit != 0 {
                names.push(*name);
            } else {
                names2.push(*name);
            }
        }
        format!("off: {} | on: {}", names.join(", "), names2.join(", "))
    }
}

/// `TermColors`.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub file: &'static str,
    pub wword: &'static str,
    pub fword: &'static str,
    pub disable: &'static str,
}

impl Colors {
    pub const ON: Self = Self {
        file: "\u{1b}[33m",
        wword: "\u{1b}[31m",
        fword: "\u{1b}[32m",
        disable: "\u{1b}[0m",
    };
    pub const OFF: Self = Self {
        file: "",
        wword: "",
        fword: "",
        disable: "",
    };

    #[must_use]
    pub fn new(enabled: bool) -> Self {
        if enabled {
            Self::ON
        } else {
            Self::OFF
        }
    }
}

/// Everything about a single file check that the CLI needs to print in order.
#[derive(Debug, Default)]
pub struct CheckOutcome {
    pub stdout: String,
    pub stderr: String,
    pub bad_count: i64,
    pub changed: bool,
    /// A `-w` rewrite was attempted but the file could not be written.
    pub write_failed: bool,
    /// Full replacement content, present only when `changed`.
    pub lines: Option<String>,
    /// Per-file summary increments, merged by the CLI in file order.
    pub summary: Vec<(String, u32)>,
}

/// The options that shape matching and output (as opposed to file discovery).
///
/// One bool per CLI flag, deliberately: this mirrors the option set rather than
/// modelling it as an enum, so that "which flags are on" stays greppable against
/// `_codespell.py`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug)]
pub struct Options {
    pub colors: bool,
    pub write_changes: bool,
    pub summary: bool,
    pub count: bool,
    pub quiet_level: u32,
    pub interactive: u8,
    pub check_filenames: bool,
    pub check_hidden: bool,
    pub hard_encoding_detection: bool,
    pub stdin_single_line: bool,
    pub ignore_sic: bool,
    pub context: Option<(usize, usize)>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            colors: false,
            write_changes: false,
            summary: false,
            count: false,
            quiet_level: Quiet::DEFAULT,
            interactive: 0,
            check_filenames: false,
            check_hidden: false,
            hard_encoding_detection: false,
            stdin_single_line: false,
            ignore_sic: false,
            context: None,
        }
    }
}

impl Options {
    /// Modes that need the whole file in memory (or must not write while a
    /// streamed reader still holds it). Keep this in one place so new flags do
    /// not silently miss the streaming exclusion list.
    #[must_use]
    pub fn needs_whole_file(&self) -> bool {
        self.write_changes
            || self.context.is_some()
            || self.interactive > 0
            || self.hard_encoding_detection
    }
}

/// `Summary.__str__`:
///
/// ```python
/// return "\n".join([f"{key}{self.summary.get(key):{15 - len(key)}}" for key in keys])
/// ```
///
/// A negative field width is parsed by Python as the `-` sign flag plus a
/// width, so it right-aligns to `|15 - len(key)|` rather than erroring. That is
/// observable for keys longer than 15 characters (`-s` on
/// `supercalifragilisticexpialidoceous`).
#[must_use]
pub fn format_summary(counts: &[(String, u32)]) -> String {
    let mut lines = Vec::with_capacity(counts.len());
    for (key, count) in counts {
        let chars = i64::try_from(key.chars().count()).unwrap_or(i64::MAX);
        let width = usize::try_from((15i64 - chars).abs()).unwrap_or(0);
        let num = count.to_string();
        let pad = width.saturating_sub(num.len());
        lines.push(format!("{key}{}{num}", " ".repeat(pad)));
    }
    lines.join("\n")
}

/// Merge per-file summary increments into the sorted, deduplicated form the
/// oracle prints.
#[must_use]
pub fn merge_summary(items: impl IntoIterator<Item = (String, u32)>) -> Vec<(String, u32)> {
    let mut map: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
    for (k, v) in items {
        *map.entry(k).or_insert(0) += v;
    }
    map.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_bitmask_covers_every_documented_bit() {
        // Default 34 == 2 + 32, i.e. binary warnings and config-file reports off.
        assert_eq!(Quiet::DEFAULT, Quiet::BINARY_FILE | Quiet::CONFIG_FILES);
        // Every bit is distinct and within the accepted -q range.
        let mut seen = 0u32;
        for (bit, _) in Quiet::ALL {
            assert_eq!(seen & bit, 0, "duplicate bit {bit}");
            seen |= bit;
            assert!(*bit < 64);
        }
        assert_eq!(seen, 63, "all six bits are used");
    }

    #[test]
    fn summary_columns_match_python_formatting() {
        let rows = vec![("teh".to_string(), 1)];
        assert_eq!(format_summary(&rows), "teh           1");

        // len 15 -> width 0 -> no padding.
        let k = "a".repeat(15);
        assert_eq!(format_summary(&[(k.clone(), 7)]), format!("{k}7"));

        // len 20 -> Python's "-5" spec is sign '-' plus width 5 -> right align.
        let k = "b".repeat(20);
        assert_eq!(format_summary(&[(k.clone(), 3)]), format!("{k}    3"));

        // len 34 -> "-19" -> right align in 19.
        let k = "supercalifragilisticexpialidoceous".to_string();
        assert_eq!(
            format_summary(&[(k.clone(), 1)]),
            format!("{k}{}1", " ".repeat(18))
        );
    }

    #[test]
    fn summary_merge_sorts_keys() {
        let merged = merge_summary(vec![
            ("zebra".to_string(), 1),
            ("apple".to_string(), 2),
            ("apple".to_string(), 3),
        ]);
        assert_eq!(
            merged,
            vec![("apple".to_string(), 5), ("zebra".to_string(), 1)]
        );
    }
}
