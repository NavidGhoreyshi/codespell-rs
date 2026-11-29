# Corpora

Three pinned real-world trees are checked for finding-for-finding parity with
codespell 2.4.3. They are inputs, not sources: `corpora/` is git-ignored and
`scripts/fetch-corpora.sh` recreates it.

| corpus | pin | how to fetch | notes |
|---|---|---|---|
| Linux kernel | `6.12`, sha256 `b1a2562be56e42afb3f8489d4c2a7ac472ac23098f1ef1c1e40da601f54625eb` | https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.12.tar.xz | 86,618 files / 1.6 GB; checked with upstream's own `dictionaries/linux-kernel.exclude` passed via `-x` |
| CPython | `3.13.0` | https://www.python.org/ftp/python/3.13.0/Python-3.13.0.tgz | mixed Python/C, includes `Lib/` and generated files |
| codespell itself | `v2.4.3`, git `57b21406f092110c18776e39b0bda50d37c945c8` | `git clone --depth 1 --branch v2.4.3` | the oracle's own source tree |

## Why the tarball and not a git clone

`git clone` of `torvalds/linux` spends minutes exchanging the ref
advertisement (the repository has on the order of a million refs) before it
transfers anything. The kernel.org release tarball is the same tagged tree,
pinned by checksum, and downloads in a fraction of the time. The tag and the
checksum are both recorded above.

## Running the comparison

```sh
scripts/fetch-corpora.sh      # fetch and pin
cargo build --release
scripts/corpus-diff.sh        # oracle vs port: stdout, stderr, exit code
```

`scripts/corpus-diff.sh` copies the Rust binary to `corpus-results/bin/codespell`
before running it, because argparse derives `prog` from `argv[0]` — invoking it
as `codespell-rs` would change the program name in usage errors.

The corpus job is separate from the main test suite (and from the UB-mode gate)
because it takes minutes per corpus. It runs on every push in CI.
