//! End-to-end smoke suite for codespell-rs.
//!
//! Cases live in `tests/e2e/cases/<name>/` and are replayed against snapshots
//! generated from codespell 2.4.3 by `scripts/diff_oracle.py --emit`. Nothing
//! here is hand-written: the oracle is the source of truth.
