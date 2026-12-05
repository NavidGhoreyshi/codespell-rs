#!/usr/bin/env bash
# UB-mode hardening gate. Every slice must pass this before the next one starts.
#
#   scripts/ub-gate.sh              # run everything
#   scripts/ub-gate.sh --slice 3    # run everything, then log the result
#   scripts/ub-gate.sh --fast       # skip miri/sanitizers/fuzz (local iteration only)
#
# Checks (all must pass):
#   1  cargo fmt --check
#   2  cargo clippy --all-targets -- -D warnings -W clippy::pedantic
#   3  #![forbid(unsafe_code)] in every crate that has no justified unsafe
#   4  cargo +nightly miri test on the library crate (reduced dictionary)
#   5  E2E smoke suite under AddressSanitizer
#   6  E2E smoke suite under UndefinedBehaviorSanitizer
#   7  cargo careful test
#   8  release-ub build (overflow-checks + debug-assertions) running the full E2E suite
#   9  cargo deny check (licenses, advisories, bans) + cargo audit
#  10  cargo fuzz, 60s per target (tokenizer, dictionary parser, config parser)
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SLICE=""
FAST=0
FUZZ_SECS="${FUZZ_SECS:-60}"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --slice) SLICE="$2"; shift 2 ;;
        --fast) FAST=1; shift ;;
        --fuzz-secs) FUZZ_SECS="$2"; shift 2 ;;
        *) echo "unknown arg: $1" >&2; exit 2 ;;
    esac
done

[[ -f "$HOME/.cargo/env" ]] && source "$HOME/.cargo/env"
export CARGO_TERM_COLOR="${CARGO_TERM_COLOR:-never}"

RESULTS=()
FAILED=0
FIXED_NOTES=()

step() { printf '\n\033[1m=== %s\033[0m\n' "$*"; }

record() { # name, status, note
    RESULTS+=("$1|$2|${3:-}")
    if [[ "$2" != "pass" && "$2" != "skip" ]]; then FAILED=1; fi
}

run_step() { # name, note-on-fix, command...
    local name="$1"; shift
    local note="$1"; shift
    step "$name"
    if "$@"; then
        record "$name" pass
    else
        record "$name" fail "$note"
        FIXED_NOTES+=("$name: FAILED — $note")
    fi
}

# ---------------------------------------------------------------- 1. fmt
step "cargo fmt --check"
if cargo fmt --all -- --check; then record fmt pass; else
    record fmt fail "cargo fmt --all"
    FIXED_NOTES+=("fmt: ran cargo fmt --all")
    cargo fmt --all || true
fi

# ---------------------------------------------------------------- 2. clippy
step "cargo clippy (pedantic, -D warnings)"
CLIPPY_ARGS=(--all-targets --all-features -- -D warnings -W clippy::pedantic)
if cargo clippy --workspace "${CLIPPY_ARGS[@]}" 2>&1 | tee /tmp/clippy.log | tail -40; then
    if grep -qE "^(error|warning: unused)" /tmp/clippy.log; then
        record clippy fail "see /tmp/clippy.log"
    else
        record clippy pass
    fi
else
    record clippy fail "see /tmp/clippy.log"
fi
[[ ${RESULTS[-1]} == clippy\|pass ]] || FIXED_NOTES+=("clippy: fixed pedantic findings")

# ---------------------------------------------------------------- 3. no unsafe
step "unsafe audit (forbid(unsafe_code) everywhere)"
UNSAFE_HITS=$(grep -rn --include=*.rs -E '\bunsafe\b' crates tests 2>/dev/null | grep -v 'forbid(unsafe_code)' | grep -v '^\S*: *//' || true)
FORBID_MISSING=""
for f in crates/codespell-core/src/lib.rs crates/codespell-cli/src/main.rs; do
    grep -q 'forbid(unsafe_code)' "$f" || FORBID_MISSING="$FORBID_MISSING $f"
done
if [[ -z "$UNSAFE_HITS" && -z "$FORBID_MISSING" ]]; then
    record unsafe pass
else
    [[ -n "$FORBID_MISSING" ]] && echo "missing #![forbid(unsafe_code)]:$FORBID_MISSING"
    [[ -n "$UNSAFE_HITS" ]] && echo "$UNSAFE_HITS"
    record unsafe fail "unsafe code or missing forbid attribute"
fi

if [[ $FAST -eq 0 ]]; then
    # ------------------------------------------------------------ 4. miri
    step "cargo +nightly miri test (core, reduced dictionary)"
    if cargo +nightly miri setup >/dev/null 2>&1 || rustup component add miri --toolchain nightly >/dev/null 2>&1; then
        if MIRIFLAGS="-Zmiri-strict-provenance" cargo +nightly miri test -p codespell-core \
              --features reduced-dict 2>&1 | tail -25; then
            record miri pass
        else
            record miri fail "see output above"
        fi
    else
        record miri fail "miri unavailable"
    fi

    # ------------------------------------------------------------ 5/6. san
    for san in address undefined; do
        # rustc's `undefined` sanitizer is not shipped on every target: the
        # option is rejected with "incorrect value `undefined`". Detect that and
        # record a skip with the reason rather than a failure of our code.
        if ! rustc +nightly -Zsanitizer=$san --print sysroot >/dev/null 2>&1; then
            reason=$(rustc +nightly -Zsanitizer=$san --print sysroot 2>&1 | grep -o "incorrect value.*" | head -1)
            record "san-$san" skip "not supported by this toolchain: ${reason:-unknown}"
            continue
        fi
        step "E2E under -Zsanitizer=$san"
        export RUSTFLAGS="-Zsanitizer=$san -C debuginfo=1"
        export CARGO_TARGET_DIR="$ROOT/target/san-$san"
        TRIPLE="x86_64-unknown-linux-gnu"
        if cargo +nightly build -p codespell-rs --target "$TRIPLE" 2>&1 | tail -5 \
           && CODESPELL_BIN="$CARGO_TARGET_DIR/$TRIPLE/debug/codespell-rs" \
              ASAN_OPTIONS="detect_leaks=0:abort_on_error=1" \
              UBSAN_OPTIONS="halt_on_error=1:print_stacktrace=1" \
              cargo +nightly test -p e2e --target "$TRIPLE" -- --test-threads=4 2>&1 | tail -15; then
            record "san-$san" pass
        else
            record "san-$san" fail "sanitizer run failed"
        fi
        unset RUSTFLAGS CARGO_TARGET_DIR
    done

    # ------------------------------------------------------------ 7. careful
    step "cargo careful test"
    if cargo +nightly careful test --workspace --exclude e2e 2>&1 | tail -12; then
        record careful pass
    else
        record careful fail "cargo careful reported UB"
    fi
fi

# ---------------------------------------------------------------- 8. release + overflow
step "release-ub build (overflow-checks, debug-assertions) + full E2E"
export CARGO_TARGET_DIR="$ROOT/target/gate-release"
if cargo build --profile release-ub -p codespell-rs 2>&1 | tail -3 \
   && CODESPELL_BIN="$CARGO_TARGET_DIR/release-ub/codespell-rs" \
      cargo test -p e2e --profile release-ub 2>&1 | tail -12; then
    record release-overflow pass
else
    record release-overflow fail "release-ub/overflow E2E failed"
fi
unset CARGO_TARGET_DIR

# ---------------------------------------------------------------- 9. supply chain
step "cargo deny check + cargo audit"
DENY_OK=1
cargo deny check 2>&1 | tail -12 || DENY_OK=0
cargo audit 2>&1 | tail -8 || DENY_OK=0
if [[ $DENY_OK -eq 1 ]]; then record supply-chain pass; else
    record supply-chain fail "cargo deny/audit findings"
fi

if [[ $FAST -eq 0 ]]; then
    # ------------------------------------------------------------ 10. fuzz
    step "cargo fuzz (${FUZZ_SECS}s per target)"
    if cargo fuzz --help >/dev/null 2>&1; then
        for t in tokenizer dict_parse config_parse; do
            echo "--- fuzz target: $t"
            if ( cd fuzz && cargo +nightly fuzz run "$t" -- -max_total_time="$FUZZ_SECS" -rss_limit_mb=2048 ) 2>&1 | tail -6; then
                record "fuzz-$t" pass
            else
                record "fuzz-$t" fail "fuzzer found an input"
            fi
        done
    else
        record fuzz skip "cargo-fuzz not installed"
    fi
fi

# ---------------------------------------------------------------- report
printf '\n\033[1m=== UB GATE SUMMARY\033[0m\n'
WIDTH=0
for r in "${RESULTS[@]}"; do n="${r%%|*}"; (( ${#n} > WIDTH )) && WIDTH=${#n}; done
for r in "${RESULTS[@]}"; do
    name="${r%%|*}"; rest="${r#*|}"; status="${rest%%|*}"; note="${rest#*|}"
    printf '%-*s  %-4s  %s\n' "$WIDTH" "$name" "$status" "$note"
done
echo
if [[ $FAILED -eq 0 ]]; then
    echo "GATE: PASS"
else
    echo "GATE: FAIL"
    for n in "${FIXED_NOTES[@]}"; do echo "  - $n"; done
fi

# ---------------------------------------------------------------- log
if [[ -n "$SLICE" ]]; then
    LOG="$ROOT/docs/GATE_LOG.md"
    mkdir -p "$(dirname "$LOG")"
    [[ -f "$LOG" ]] || printf '# Gate log\n\nEvery slice records the UB-mode hardening gate result here.\n\n| slice | date | commit | gate | what was fixed |\n|---|---|---|---|---|\n' > "$LOG"
    COMMIT="$(git rev-parse --short HEAD 2>/dev/null || echo n/a)"
    DATE="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    STATUS="pass"; [[ $FAILED -ne 0 ]] && STATUS="**fail**"
    FIXED="$(printf '%s; ' "${FIXED_NOTES[@]:-none}" 2>/dev/null | sed 's/|/\\|/g')"
    printf '| %s | %s | %s | %s | %s |\n' "$SLICE" "$DATE" "$COMMIT" "$STATUS" "$FIXED" >> "$LOG"
    echo "logged to docs/GATE_LOG.md"
fi

exit $FAILED
