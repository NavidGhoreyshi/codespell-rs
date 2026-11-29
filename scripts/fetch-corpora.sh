#!/usr/bin/env bash
# Fetch and pin the real-world corpora used by the corpus parity job.
#
# Pins (recorded in BENCHMARKS.md and docs/CORPORA.md):
#   linux   6.12   https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.12.tar.xz
#   cpython 3.13.0 https://www.python.org/ftp/python/3.13.0/Python-3.13.0.tgz
#   codespell 2.4.3 https://github.com/codespell-project/codespell v2.4.3
#
# Everything lands in corpora/, which is git-ignored: the corpora are inputs,
# not sources.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CORPUS="${ROOT}/corpora"
mkdir -p "$CORPUS"
cd "$CORPUS"

fetch() { # url, expected sha256 (empty to skip), output
    local url="$1" want="$2" out="$3"
    if [[ -f "$out" ]]; then
        echo "have $(basename "$out")"
    else
        echo "fetching $url"
        curl -sSL --retry 3 -o "$out.part" "$url"
        mv "$out.part" "$out"
    fi
    if [[ -n "$want" ]]; then
        local got
        got="$(sha256sum "$out" | cut -d' ' -f1)"
        if [[ "$got" != "$want" ]]; then
            echo "checksum mismatch for $out: got $got want $want" >&2
            return 1
        fi
        echo "sha256 ok: $(basename "$out") $got"
    fi
}

if [[ ! -d linux ]]; then
    fetch "https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.12.tar.xz" \
          "b1a2562be56e42afb3f8489d4c2a7ac472ac23098f1ef1c1e40da601f54625eb" \
          linux-6.12.tar.xz
    tar -xf linux-6.12.tar.xz
    mv linux-6.12 linux
fi

if [[ ! -d cpython ]]; then
    fetch "https://www.python.org/ftp/python/3.13.0/Python-3.13.0.tgz" "" Python-3.13.0.tgz
    tar -xzf Python-3.13.0.tgz
    mv Python-3.13.0 cpython
fi

if [[ ! -d codespell ]]; then
    git clone -q --depth 1 --branch v2.4.3 \
        https://github.com/codespell-project/codespell.git codespell
fi

echo
echo "corpora ready:"
du -sh linux cpython codespell 2>/dev/null || true
