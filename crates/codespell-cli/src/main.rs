#![forbid(unsafe_code)]
//! `codespell-rs`: a drop-in Rust replacement for Python codespell 2.4.3.
//!
//! Flow, in the same order as `_codespell.main`:
//!   1. parse argv (argparse-compatible), then config files, then argv again
//!   2. report the config files used
//!   3. validate mutually exclusive options
//!   4. compile the regexes
//!   5. load ignore lists and dictionaries
//!   6. walk the file arguments and check each one
//!   7. print the summary / count and pick the exit code

mod args;
mod discover;
mod help;
mod run;

use std::io::Write;

use codespell_core::{EX_CONFIG, EX_USAGE, VERSION};

fn main() {
    std::process::exit(real_main());
}

fn real_main() -> i32 {
    let argv: Vec<String> = std::env::args().collect();
    let prog = argv.first().map_or_else(
        || "codespell".to_string(),
        |a| {
            std::path::Path::new(a)
                .file_name()
                .map_or_else(|| a.clone(), |f| f.to_string_lossy().into_owned())
        },
    );
    let rest: Vec<String> = argv.iter().skip(1).cloned().collect();
    let version_text = format!(
        "codespell-rs {VERSION} (codespell {})",
        codespell_core::UPSTREAM_VERSION
    );

    match run::main(&prog, &rest, &version_text) {
        Ok(code) => code,
        // argparse prints the usage line, then "prog: error: ...", and exits 2.
        Err(run::Failure::Argparse(msg)) => {
            let mut err = std::io::stderr().lock();
            let _ = writeln!(err, "{}", args::format_usage(&prog, args::text_width()));
            let _ = writeln!(err, "{prog}: error: {msg}");
            2
        }
        // _usage_error calls parser.print_usage(), which writes to *stdout*,
        // then prints the message to stderr and exits 64.
        Err(run::Failure::Usage(msg)) => {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{}", args::format_usage(&prog, args::text_width()));
            let _ = out.flush();
            let mut err = std::io::stderr().lock();
            let _ = writeln!(err, "{msg}");
            EX_USAGE
        }
        Err(run::Failure::Config(msg)) => {
            let _ = writeln!(
                std::io::stderr(),
                "ERROR: ill-formed config file: {msg}"
            );
            EX_CONFIG
        }
        Err(run::Failure::Io(msg)) => {
            let _ = writeln!(std::io::stderr(), "ERROR: {msg}");
            1
        }
    }
}
