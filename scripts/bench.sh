#!/usr/bin/env bash
# Reproducible BEFORE/AFTER benchmark harness.
#
#   scripts/bench.sh before      # measure the Python oracle (codespell 2.4.3)
#   scripts/bench.sh after       # measure the Rust binary
#
# Every number in BENCHMARKS.md comes from this script; the run count actually
# used is recorded next to each result. The kernel scenarios are expensive (one
# oracle pass over 86k files takes minutes on the reference machine), so they
# use fewer runs than the small scenarios -- RUNS_LARGE / RUNS_WRITE override.
#
# Requirements: hyperfine, /usr/bin/time (GNU), python3, corpora/ (see
# scripts/fetch-corpora.sh).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${ROOT}/bench-results"
WHO="${1:-before}"
PYBIN="${ORACLE_BIN:-${ROOT}/.oracle-venv/bin/codespell}"
RUSTBIN="${RUST_BIN:-${ROOT}/target/release/codespell-rs}"
TIME_BIN="/usr/bin/time"

WARMUP="${WARMUP:-3}"
RUNS="${RUNS:-10}"
RUNS_LARGE="${RUNS_LARGE:-10}"
WARMUP_LARGE="${WARMUP_LARGE:-3}"
RUNS_WRITE="${RUNS_WRITE:-3}"
WARMUP_WRITE="${WARMUP_WRITE:-1}"

mkdir -p "$OUT"

if [[ "$WHO" == "before" ]]; then
    BIN="$PYBIN"
    [[ -x "$BIN" ]] || { echo "missing oracle: $BIN (run scripts/sync-oracle.sh)" >&2; exit 1; }
    label="codespell 2.4.3 (python)"
else
    BIN="$RUSTBIN"
    [[ -x "$BIN" ]] || { echo "missing rust binary: $BIN; run cargo build --release" >&2; exit 1; }
    label="codespell-rs $(cat "${ROOT}/VERSION" 2>/dev/null || echo 0.1.0) (rust)"
fi

# ---------------------------------------------------------------- fixtures
CORPUS="${ROOT}/corpora"
SMALL="${CORPUS}/small/one.txt"
mkdir -p "${CORPUS}/small"
printf 'This is a small file with a cuople of typos in it.\nNothing more to say.\n' > "$SMALL"

EXCLUDE="${ROOT}/crates/codespell-core/dictionaries/linux-kernel.exclude"
[[ -d "${ROOT}/oracle-src/codespell_lib" ]] || { echo "missing oracle-src checkout" >&2; exit 1; }
LINUX="${CORPUS}/linux"
[[ -d "$LINUX" ]] || { echo "missing ${LINUX} (run scripts/fetch-corpora.sh)" >&2; exit 1; }

STDIN_FILE="${CORPUS}/stdin-50mb.txt"
if [[ ! -f "$STDIN_FILE" ]]; then
    python3 - "$STDIN_FILE" <<'PY'
import sys, random
random.seed(1234)
words = ("the quick brown fox jumps over lazy dog teh recieve seperate "
         "occured defintion adress begining calender").split()
size, target = 0, 50 * 1024 * 1024
with open(sys.argv[1], "w", encoding="utf-8", newline="\n") as f:
    while size < target:
        line = " ".join(random.choice(words) for _ in range(12)) + "\n"
        f.write(line)
        size += len(line)
PY
fi

# 50 -L words taken from the dictionary so they are real misspellings.
IGN_ARGS_FILE="${CORPUS}/ignore-args.txt"
if [[ ! -f "$IGN_ARGS_FILE" ]]; then
    python3 - "${ROOT}/crates/codespell-core/dictionaries/dictionary.txt" "$IGN_ARGS_FILE" <<'PY'
import sys
keys = []
with open(sys.argv[1], encoding="utf-8") as f:
    for line in f:
        k = line.split("->")[0].strip()
        if k and k.isalpha() and k.islower():
            keys.append(k)
step = len(keys) // 50
with open(sys.argv[2], "w", encoding="utf-8") as f:
    f.write("\0".join(keys[::step][:50]))
PY
fi
mapfile -d '' LWORDS < "$IGN_ARGS_FILE"
LJOINED="$(IFS=,; echo "${LWORDS[*]}")"

bench_hf() { # name, workdir, warmup, runs, command...
    local name="$1"; shift
    local dir="$1"; shift
    local warm="$1"; shift
    local runs="$1"; shift
    ( cd "$dir" && hyperfine --ignore-failure --warmup "$warm" --runs "$runs" \
        --export-json "${OUT}/${WHO}-${name}.json" \
        --export-markdown "${OUT}/${WHO}-${name}.md" \
        --command-name "$name" "$*" ) 2>&1 | grep -vE "^(Warning|  )" | tail -14
}

peak_rss() { # label, command...
    local label="$1"; shift
    local rss
    # codespell exits 65 when it finds typos; that is not a harness failure.
    rss=$( { cd "$ROOT" && $TIME_BIN -v "$@" 2>&1 >/dev/null; } | grep "Maximum resident set" | grep -oE '[0-9]+' || true )
    printf '| %s | %s |\n' "$label" "${rss:-n/a}"
}

ONLY="${ONLY:-}"
should_run() { [[ -z "$ONLY" || " ${ONLY//,/ } " == *" $1 "* ]]; }
if [[ "${RSS_ONLY:-0}" == "1" ]]; then
    SKIP_HYPERFINE=1
else
    SKIP_HYPERFINE=0
fi

echo "### ${label}"
echo "### host: $(uname -srm) | $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | xargs) | $(nproc) cpus | $(free -g | awk '/Mem:/{print $2}') GiB"
echo

if [[ $SKIP_HYPERFINE -eq 0 ]]; then

if should_run startup-version; then
echo "== 1a. startup: --version  (warmup $WARMUP, runs $RUNS)"
bench_hf "startup-version" "$ROOT" "$WARMUP" "$RUNS" "$BIN --version"
fi

if should_run startup-small-file; then
echo "== 1b. startup: single small file  (warmup $WARMUP, runs $RUNS)"
bench_hf "startup-small-file" "$ROOT" "$WARMUP" "$RUNS" "$BIN $SMALL"
fi

if should_run medium-codespell-repo; then
echo "== 2. medium repo: codespell itself  (warmup $WARMUP, runs $RUNS)"
bench_hf "medium-codespell-repo" "$ROOT" "$WARMUP" "$RUNS" "$BIN oracle-src"
fi

if should_run large-linux; then
echo "== 3. large repo: linux 6.12  (warmup $WARMUP_LARGE, runs $RUNS_LARGE)"
bench_hf "large-linux" "$ROOT" "$WARMUP_LARGE" "$RUNS_LARGE" \
    "$BIN -x crates/codespell-core/dictionaries/linux-kernel.exclude corpora/linux"
fi

if should_run large-write; then
echo "== 4. large repo with -w on a throwaway copy  (warmup $WARMUP_WRITE, runs $RUNS_WRITE)"
W_DIR="${CORPUS}/linux-w"
TARBALL="${CORPUS}/linux-6.12.tar.xz"
# NOT `cp -al`: hardlinks share inodes, and codespell's -w truncates the file in
# place, so every link - including the source tree - would be rewritten. A
# private extraction from the pinned tarball is the only safe disposable copy.
( cd "$ROOT" && hyperfine --ignore-failure --warmup "$WARMUP_WRITE" --runs "$RUNS_WRITE" \
    --prepare "rm -rf '$W_DIR' && mkdir -p '$W_DIR' && tar -xf '$TARBALL' -C '$W_DIR' --strip-components=1" \
    --export-json "${OUT}/${WHO}-large-write.json" \
    --export-markdown "${OUT}/${WHO}-large-write.md" \
    --command-name "large-write-inplace" \
    "$BIN -w -x crates/codespell-core/dictionaries/linux-kernel.exclude '$W_DIR'" ) 2>&1 \
    | grep -vE "^(Warning|  )" | tail -14
rm -rf "$W_DIR"
fi

if should_run options-heavy; then
echo "== 5. option-heavy: builtins clear,rare,informal,code,names + 50 -L words + 2 --ignore-regex  (warmup $WARMUP_LARGE, runs $RUNS_LARGE)"
bench_hf "options-heavy" "$ROOT" "$WARMUP_LARGE" "$RUNS_LARGE" \
    "$BIN --builtin=clear,rare,informal,code,names -L '$LJOINED' --ignore-regex '\\\\bfoo\\\\w*\\\\b' --ignore-regex '\\\\bXX[0-9]+\\\\b' corpora/linux"

fi

if should_run stdin; then
echo "== 6. stdin: 50 MB piped in  (warmup $WARMUP, runs $RUNS)"
( cd "$ROOT" && hyperfine --ignore-failure --warmup "$WARMUP" --runs "$RUNS" \
    --export-json "${OUT}/${WHO}-stdin.json" \
    --export-markdown "${OUT}/${WHO}-stdin.md" \
    --command-name "stdin-50mb" \
    "cat '$STDIN_FILE' | $BIN -" ) 2>&1 | grep -vE "^(Warning|  )" | tail -14
fi
fi

echo

echo "== peak RSS (kB, /usr/bin/time -v)"
{
printf '| scenario | peak RSS kB |\n|---|---|\n'
peak_rss "startup-small-file" "$BIN" "$SMALL"
peak_rss "medium-codespell-repo" "$BIN" oracle-src
peak_rss "large-linux" "$BIN" -x crates/codespell-core/dictionaries/linux-kernel.exclude corpora/linux
} | tee "${OUT}/${WHO}-rss.md"
rss_stdin=$( { cd "$ROOT" && cat "$STDIN_FILE" | $TIME_BIN -v $BIN - 2>&1 >/dev/null; } | grep "Maximum resident set" | grep -oE '[0-9]+' || true )
printf '| stdin-50mb | %s |\n' "${rss_stdin:-n/a}" | tee -a "${OUT}/${WHO}-rss.md"

# ---------------------------------------------------------------- provenance
python3 - "$OUT/${WHO}-provenance.txt" "$WHO" "$BIN" <<'PY'
import sys, subprocess, platform, os
dst, who, binp = sys.argv[1], sys.argv[2], sys.argv[3]
def sh(c):
    try: return subprocess.run(c, shell=True, capture_output=True, text=True).stdout.strip()
    except Exception as e: return str(e)
with open(dst, "w") as f:
    f.write(f"who: {who}\n")
    f.write(f"binary: {binp}\n")
    f.write(f"python: {platform.python_version()}\n")
    f.write(f"kernel: {sh('uname -srm')}\n")
    f.write(f"cpu: {sh(chr(103)+'rep -m1 '+chr(34)+'model name'+chr(34)+' /proc/cpuinfo')}\n")
    f.write(f"cpus: {os.cpu_count()}\n")
    f.write(f"mem: {sh(chr(102)+'ree -g | awk '+chr(39)+'/Mem:/{print $2}'+chr(39))} GiB\n")
    f.write(f"hyperfine: {sh('hyperfine --version')}\n")
    f.write(f"rustc: {sh('rustc --version')}\n")
    f.write(f"codespell-version: {sh(binp + ' --version')}\n")
    f.write("corpora: linux 6.12 sha256 b1a2562be56e42afb3f8489d4c2a7ac472ac23098f1ef1c1e40da601f54625eb\n")
    f.write("corpora: codespell v2.4.3 git 57b21406f092110c18776e39b0bda50d37c945c8\n")
print(open(dst).read())
PY

echo "wrote ${OUT}/${WHO}-*.json / .md"
