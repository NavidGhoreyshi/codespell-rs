#![forbid(unsafe_code)]
//! Core engine of `codespell-rs`.
//!
//! The port targets byte-exact compatibility with Python codespell 2.4.3: every
//! behavioural decision in here is traceable to a line of
//! `codespell_lib/_codespell.py`, `_spellchecker.py` or `_text_util.py`, and is
//! covered by the differential harness in `scripts/diff_oracle.py`.

pub mod case;
mod case_tables;
pub mod config;
pub mod dict;
mod dict_hash;
pub mod dict_parse;
pub mod engine;
pub mod ignore;
pub mod report;
pub mod text;
pub mod word;

pub use dict::{Dict, Entry, Found, Misspelling};
pub use report::{CheckOutcome, Colors, Options, Quiet};

/// Version of this crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The upstream codespell release this port tracks. Bumping it is a deliberate
/// act: the dictionaries under `crates/codespell-core/dictionaries/` and the behaviour in this crate
/// are pinned to that release.
pub const UPSTREAM_VERSION: &str = "2.4.3";

/// Exit codes, matching `_codespell.py`'s EX_* constants.
pub const EX_OK: i32 = 0;
pub const EX_USAGE: i32 = 64;
pub const EX_DATAERR: i32 = 65;
pub const EX_CONFIG: i32 = 78;
