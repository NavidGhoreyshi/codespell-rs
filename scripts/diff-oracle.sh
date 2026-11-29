#!/usr/bin/env bash
# Differential harness entry point: python codespell 2.4.3 vs codespell-rs.
#
#   scripts/diff-oracle.sh --all
#   scripts/diff-oracle.sh --case tests/e2e/cases/basic
#   scripts/diff-oracle.sh --dir tests/fixtures/basic -- -d -w file.txt
#
# Requires .oracle-venv (see scripts/sync-oracle.sh) and a release build.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
exec python3 "${ROOT}/scripts/diff_oracle.py" "$@"
