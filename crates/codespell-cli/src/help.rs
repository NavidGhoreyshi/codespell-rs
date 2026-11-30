//! `--help` output: a port of argparse's `HelpFormatter` plus codespell's
//! `NewlineHelpFormatter`, which preserves newlines in help strings and
//! continues `- ` list items with a two-space indent.
//!
//! The layout is COLUMNS-sensitive exactly like the original, so this is
//! compared against the oracle at several widths in the E2E suite.

use std::fmt::Write as _;

use crate::args::{format_usage, text_width, Kind, OptSpec, HELP_SPEC, OPTIONS};

pub const HELP_INDENT: usize = 2;
pub const MAX_HELP_POSITION: usize = 24;

/// `--builtin`'s help text, which embeds the live dictionary list.
#[must_use]
pub fn builtin_help() -> String {
    let list: Vec<String> = codespell_core::dict::BUILTIN_DESCRIPTIONS
        .iter()
        .map(|(name, desc)| format!("- '{name}' {desc}"))
        .collect();
    format!(
        "comma-separated list of builtin dictionaries to include (when \"-D -\" or no \"-D\" is passed). Use 'all' to include every builtin dictionary. Current options are:\n{}\nThe default is 'clear,rare'.",
        list.join("\n")
    )
}

fn help_for(spec: &OptSpec) -> String {
    if spec.dest == "builtin" && spec.help.is_empty() {
        builtin_help()
    } else {
        spec.help.to_string()
    }
}

/// `_format_action_invocation` for optionals.
fn invocation(spec: &OptSpec) -> String {
    let mut parts = Vec::new();
    if matches!(spec.kind, Kind::Flag(_) | Kind::Version | Kind::Help) {
        if let Some(c) = spec.short {
            parts.push(format!("-{c}"));
        }
        if let Some(l) = spec.long {
            parts.push(format!("--{l}"));
        }
        return parts.join(", ");
    }
    if let Some(c) = spec.short {
        parts.push(format!("-{c} {}", spec.metavar));
    }
    if let Some(l) = spec.long {
        parts.push(format!("--{l} {}", spec.metavar));
    }
    parts.join(", ")
}

/// `NewlineHelpFormatter._split_lines`.
fn split_lines(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for part in text.split('\n') {
        let offset = usize::from(part.starts_with("- ")) * 2;
        let part = &part[offset..];
        let normalised = part.split_whitespace().collect::<Vec<_>>().join(" ");
        let wrapped = textwrap(&normalised, width.saturating_sub(offset).max(1));
        let mut wrapped: Vec<String> = wrapped
            .into_iter()
            .map(|l| format!("{}{l}", " ".repeat(offset)))
            .collect();
        if offset > 0 {
            if let Some(first) = wrapped.first_mut() {
                *first = format!("- {}", &first[offset..]);
            }
        }
        out.extend(wrapped);
    }
    out
}

/// `textwrap.wrap` with argparse's defaults: `break_long_words=True`,
/// `break_on_hyphens=True`, whitespace collapsed and dropped at line ends.
///
/// Hyphen breaking is what makes the oracle wrap `--write-changes` as
/// `--write-` + `changes` instead of moving the whole token to the next line, so
/// it has to be reproduced for `-h` to match byte for byte. A token is split
/// after each hyphen that follows a word character (`wordsep_re`'s `\w+-` and
/// `(?<=\w)-(?=\w)` rules).
fn textwrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut chunks: Vec<(String, bool)> = Vec::new(); // (text, is_space)
    for (i, word) in text.split_whitespace().enumerate() {
        if i > 0 {
            chunks.push((" ".to_string(), true));
        }
        let chars: Vec<char> = word.chars().collect();
        let mut start = 0;
        for j in 0..chars.len() {
            if chars[j] == '-' && j > 0 && (chars[j - 1].is_alphanumeric() || chars[j - 1] == '_') {
                chunks.push((chars[start..=j].iter().collect(), false));
                start = j + 1;
            }
        }
        if start < chars.len() {
            chunks.push((chars[start..].iter().collect(), false));
        }
    }

    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut pending_space = false;
    for (piece, is_space) in chunks {
        if is_space {
            pending_space = !cur.is_empty();
            continue;
        }
        let mut piece: Vec<char> = piece.chars().collect();
        loop {
            let cur_w = cur.chars().count();
            let want = piece.len() + usize::from(pending_space && cur_w > 0);
            if !cur.is_empty() && cur_w + want > width {
                lines.push(std::mem::take(&mut cur));
                pending_space = false;
                continue;
            }
            if pending_space && !cur.is_empty() {
                cur.push(' ');
            }
            pending_space = false;
            // break_long_words: a chunk wider than the whole line is cut.
            let space_left = width.saturating_sub(cur.chars().count());
            if piece.len() > space_left && cur.is_empty() {
                cur.extend(piece.drain(..space_left));
                lines.push(std::mem::take(&mut cur));
                continue;
            }
            let take = piece.len().min(space_left);
            cur.extend(piece.drain(..take));
            if piece.is_empty() {
                break;
            }
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Render the full `-h` output for `prog`.
#[must_use]
pub fn render(prog: &str) -> String {
    let width = text_width();
    let mut out = String::new();
    out.push_str(&format_usage(prog, width));
    out.push_str("\n\n");

    let actions: Vec<(&str, &OptSpec)> = std::iter::once(("options", HELP_SPEC))
        .chain(OPTIONS.iter().filter(|o| o.visible).map(|o| ("options", o)))
        .collect();

    let action_max_length = actions
        .iter()
        .map(|(_, a)| invocation(a).chars().count() + HELP_INDENT)
        .max()
        .unwrap_or(0);
    let help_position = (action_max_length + 2).min(MAX_HELP_POSITION);
    let help_width = width.saturating_sub(help_position).max(11);
    let action_width = help_position.saturating_sub(HELP_INDENT + 2);

    // positional arguments
    out.push_str("positional arguments:\n");
    {
        let header = "files";
        let help = "files or directories to check";
        let _ = writeln!(
            out,
            "{}{}{}",
            " ".repeat(HELP_INDENT),
            pad(header, action_width + 2),
            help
        );
    }
    out.push('\n');
    out.push_str("options:\n");

    for (_, spec) in &actions {
        let header = invocation(spec);
        let help = help_for(spec);
        if header.chars().count() <= action_width {
            let _ = write!(
                out,
                "{}{}",
                " ".repeat(HELP_INDENT),
                pad(&header, action_width + 2)
            );
            let lines = split_lines(&help, help_width);
            out.push_str(&lines[0]);
            out.push('\n');
            for line in &lines[1..] {
                let _ = writeln!(out, "{}{line}", " ".repeat(help_position));
            }
        } else {
            let _ = writeln!(out, "{}{}", " ".repeat(HELP_INDENT), header);
            let lines = split_lines(&help, help_width);
            for line in lines {
                let _ = writeln!(out, "{}{line}", " ".repeat(help_position));
            }
        }
    }

    out.push('\n');
    out.push_str("Use @PATH to read additional arguments from file PATH.\n");
    out
}

fn pad(s: &str, width: usize) -> String {
    let len = s.chars().count();
    if len >= width {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(width - len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_help_lists_every_dictionary() {
        let h = builtin_help();
        for (name, _) in codespell_core::dict::BUILTIN_DESCRIPTIONS {
            assert!(h.contains(&format!("- '{name}'")), "missing {name}");
        }
        assert!(h.contains("The default is 'clear,rare'."));
    }

    #[test]
    fn help_lists_every_option() {
        let h = render("codespell");
        for o in OPTIONS.iter().filter(|o| o.visible) {
            let flag = o
                .short
                .map_or_else(|| format!("--{}", o.long.unwrap()), |c| format!("-{c}"));
            assert!(h.contains(&flag), "help is missing {flag}");
        }
        assert!(h.contains("positional arguments:"));
        assert!(h.contains("options:"));
        assert!(h.contains("Use @PATH to read additional arguments from file PATH."));
    }
}
