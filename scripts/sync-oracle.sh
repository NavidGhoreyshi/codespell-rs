#!/usr/bin/env bash
# Recreate the oracle environment and the pinned upstream checkout.
#
#   scripts/sync-oracle.sh
#
# The oracle is the reference implementation: every snapshot in tests/e2e is
# generated from it and every E2E case is replayed against it by
# scripts/diff-oracle.sh.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${CODESPELL_VERSION:-2.4.3}"

cd "$ROOT"

if [[ ! -d .oracle-venv ]]; then
    python3 -m venv .oracle-venv
fi
./.oracle-venv/bin/pip install -q --upgrade pip
./.oracle-venv/bin/pip install -q "codespell==${VERSION}" chardet
echo "oracle: $(./.oracle-venv/bin/codespell --version)"

TAG="v${VERSION}"
if [[ ! -d oracle-src ]]; then
    git clone -q --depth 1 --branch "$TAG" \
        https://github.com/codespell-project/codespell.git oracle-src
fi
echo "upstream: $(git -C oracle-src log -1 --format='%H %d')"

scripts/sync-dicts.sh
