#!/usr/bin/env bash
# Real-world corpus parity: the Rust port must produce byte-identical findings
# to codespell 2.4.3 on each pinned corpus.
#
#   scripts/corpus-diff.sh            # all corpora
#   scripts/corpus-diff.sh linux      # one corpus
#
# Linux is checked with upstream's own linux-kernel.exclude, exactly as
# codespell's own CI does.
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

ORACLE="${ORACLE_BIN:-$ROOT/.oracle-venv/bin/codespell}"
RUST="${RUST_BIN:-$ROOT/target/release/codespell-rs}"
OUT="$ROOT/corpus-results"
mkdir -p "$OUT"

[[ -x "$ORACLE" ]] || { echo "missing oracle: $ORACLE" >&2; exit 2; }
[[ -x "$RUST" ]] || { echo "missing rust binary: $RUST" >&2; exit 2; }

# Run the Rust binary under the oracle's name so `prog` and any usage text match.
BINDIR="$OUT/bin"
mkdir -p "$BINDIR"
cp "$RUST" "$BINDIR/codespell"

run_case() { # name, args...
    local name="$1"; shift
    local o="$OUT/$name.oracle" r="$OUT/$name.rust"
    echo "== $name"
    ( cd "$ROOT" && "$ORACLE" "$@" ) > "$o.out" 2> "$o.err"; echo $? > "$o.code"
    ( cd "$ROOT" && "$BINDIR/codespell" "$@" ) > "$r.out" 2> "$r.err"; echo $? > "$r.code"
    local bad=0
    for stream in out err code; do
        if ! cmp -s "$o.$stream" "$r.$stream"; then
            echo "   DIFF in $stream ($(wc -l < "$o.$stream") vs $(wc -l < "$r.$stream") lines)"
            diff "$o.$stream" "$r.$stream" | head -20
            bad=1
        fi
    done
    if [[ $bad -eq 0 ]]; then
        echo "   identical: $(wc -l < "$o.out") findings, exit $(cat "$o.code")"
    fi
    return $bad
}

WHICH="${1:-all}"
fail=0

if [[ "$WHICH" == "all" || "$WHICH" == "codespell" ]]; then
    run_case codespell-repo oracle-src || fail=1
fi
if [[ "$WHICH" == "all" || "$WHICH" == "cpython" ]]; then
    run_case cpython corpora/cpython || fail=1
fi
if [[ "$WHICH" == "all" || "$WHICH" == "linux" ]]; then
    run_case linux -x crates/codespell-core/dictionaries/linux-kernel.exclude corpora/linux || fail=1
fi

if [[ $fail -eq 0 ]]; then
    echo
    echo "CORPUS PARITY: zero diff on all requested corpora"
else
    echo
    echo "CORPUS PARITY: DIFFERENCES FOUND (see $OUT)" >&2
fi
exit $fail
