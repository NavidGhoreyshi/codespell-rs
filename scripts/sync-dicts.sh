#!/usr/bin/env bash
# Resync crates/codespell-core/dictionaries/ from the pinned upstream checkout, and verify that the
# baked-in tables still parse. Run this when bumping codespell-core's
# UPSTREAM_VERSION.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="${ROOT}/oracle-src/codespell_lib/data"
DST="${ROOT}/crates/codespell-core/dictionaries"

[[ -d "$SRC" ]] || { echo "missing $SRC (run scripts/sync-oracle.sh)" >&2; exit 1; }

mismatch=0
for f in "$SRC"/dictionary*.txt "$SRC"/linux-kernel.exclude; do
    base="$(basename "$f")"
    if ! cmp -s "$f" "$DST/$base"; then
        echo "updating $base"
        cp "$f" "$DST/$base"
        mismatch=1
    fi
done
[[ $mismatch -eq 1 ]] && echo "dictionaries updated" || echo "dictionaries already in sync"

python3 - "$DST" <<'PY'
import glob, sys
bad = 0
for f in glob.glob(sys.argv[1] + "/*.txt"):
    with open(f, encoding="utf-8") as fh:
        for i, line in enumerate(fh, 1):
            if line.count("->") != 1:
                print(f"{f}:{i}: not exactly one '->'")
                bad += 1
sys.exit(1 if bad else 0)
PY
echo "dictionary syntax ok"
