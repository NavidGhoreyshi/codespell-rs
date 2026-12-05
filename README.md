# codespell-rs

A drop-in Rust replacement for [codespell](https://github.com/codespell-project/codespell)
2.4.3: same flags, same config files, same output, same exit codes, same
findings — as a single static binary with no Python, no virtualenv and no
`chardet`.

```console
$ codespell-rs src/
src/main.rs:12: recieve ==> receive
src/lib.rs:40: teh ==> the
```

## Status

Parity is measured, not asserted:

* **154 end-to-end cases**, every expected stdout/stderr/exit code/rewritten
  file generated from codespell 2.4.3 itself (`scripts/diff_oracle.py --emit`),
  never hand-written.
* **Differential harness** (`scripts/diff-oracle.sh`) replays every case against
  the live oracle: zero unexpected differences.
* **Real corpora**: the Linux 6.12 tree (86,618 files), CPython 3.13.0 and
  codespell's own source produce byte-identical findings on stdout *and*
  stderr, with identical exit codes.
* **UB-mode gate**: miri, AddressSanitizer, UndefinedBehaviorSanitizer, cargo
  careful, a `release-ub` build with overflow checks, cargo-deny + cargo-audit and
  three fuzz targets. Results per slice in `docs/GATE_LOG.md`.

Anything that knowingly differs is listed in [`docs/DIVERGENCES.md`](docs/DIVERGENCES.md).

## Install

```sh
cargo install codespell-rs          # from crates.io
# or a prebuilt static binary:
curl -L https://github.com/NavidGhoreyshi/codespell-rs/releases/latest/download/codespell-rs-x86_64-unknown-linux-musl -o codespell-rs
chmod +x codespell-rs
```

Release artifacts are built for `x86_64-unknown-linux-musl`,
`aarch64-unknown-linux-musl`, `aarch64-apple-darwin`, `x86_64-apple-darwin`
and `x86_64-pc-windows-msvc`.

> The crate and binary are both `codespell-rs`. The CLI takes its `prog` name
> from `argv[0]`, so installing or symlinking the binary as `codespell` makes
> every usage message byte-identical to upstream.

## Why migrate

| scenario | codespell 2.4.3 | codespell-rs | speedup |
|---|---|---|---|
| Startup: `--version` | 55 ms ± 9 ms (10 runs) | 6 ms ± 2 ms (10 runs) | **9.18×** |
| Startup: one small file | 155 ms ± 9 ms (10 runs) | 8 ms ± 1 ms (10 runs) | **19.86×** |
| Medium repo: the codespell tree | 409 ms ± 18 ms (10 runs) | 58 ms ± 4 ms (10 runs) | **7.04×** |
| Large repo: Linux 6.12 (86,618 files) | 3m 08.9s ± 2.86 s (3 runs) | 20.44 s ± 361 ms (3 runs) | **9.24×** |
| Large repo with `-w` (throwaway copy) | 4m 03.2s ± 64.79 s (2 runs) | 27.65 s ± 641 ms (2 runs) | **8.80×** |
| Builtins `clear,rare,informal,code,names` + 50 `-L` words + 2 `--ignore-regex`, Linux tree | 3m 21.3s ± 1.92 s (3 runs) | 29.57 s ± 1.04 s (3 runs) | **6.81×** |
| stdin: 50 MB piped in | 24.93 s ± 925 ms (10 runs) | 4.45 s ± 182 ms (10 runs) | **5.61×** |

Every number above is generated from the recorded `bench-results/*.json` by
`scripts/render-bench.py`; nothing is typed by hand. Full method, hardware,
run counts, variance and the peak-RSS figures are in
[`BENCHMARKS.md`](BENCHMARKS.md).

To reproduce:

```sh
scripts/sync-oracle.sh        # pip install codespell==2.4.3 chardet
scripts/fetch-corpora.sh      # pinned Linux 6.12 + CPython 3.13.0
cargo build --release
scripts/bench.sh before && scripts/bench.sh after
scripts/render-bench.py       # regenerate BENCHMARKS.md from the JSON
```

**The zero-diff guarantee.** Snapshots are produced by the oracle, and CI fails
if re-emitting them changes anything, so a passing suite means "byte-identical
to codespell 2.4.3 on this corpus", not "looks about right". The same harness
runs against the live oracle on every push.

**Honest caveats.** The port is *not* faster in every scenario: the
option-heavy and stdin runs gain the least (5.6-6.8x), because they are
dominated by per-line Python work the port has already eliminated elsewhere,
and the `-w` scenario includes writing tens of thousands of files. Peak RSS on
the read-path scenarios is now lower than Python's, including the largest tree
(**~57 MiB quiet / ~62 MiB default vs 66.3 MiB**; observed 51–62 MiB across
runs) after files over 4 MiB switched to a bounded streaming reader. Two
qualifications matter: `-w` memory scales with the number of fixes, and a dense
25 MiB file can exceed the oracle; the exact peak is fixture-shaped (an
independent run measured **232.1 MiB vs the oracle's 187.3 MiB** on one fixture,
and 423.8 vs 360.2 MiB on another). The 50 MB stdin figure is **~73 MiB** with
default output or `-q 9` after findings stream instead of being buffered.
The 99.2 MiB table entry predates the streaming change. The absolute timings in
the table also predate the release-profile split, so they are conservative;
see the notes at the top of `BENCHMARKS.md`.

**Why a single binary matters.** Python codespell needs an interpreter, a
`pip install` per environment, and `chardet` for `-e`. The port is one static
executable with the dictionaries compiled in: no data files to locate, no
`PYTHONPATH`, nothing to keep in sync between a CI image and a developer's
laptop. Startup drops from ~55 ms to a few milliseconds because nothing is
imported.

## Compatibility

Dictionaries — all eight builtins (`clear`, `rare`, `informal`, `usage`,
`code`, `names`, `en-GB_to_en-US`, `en_to_en-OX`), `-D` custom files,
`--builtin=all`, and the oracle's override order (later dictionaries win).

Configuration — `setup.cfg`, `.codespellrc`, `pyproject.toml`
(`[tool.codespell]`), `--config`, `--toml`, and `@PATH` argument files, with
the same precedence: `pyproject.toml`, then `setup.cfg`, then `.codespellrc`,
then `--config`, with the command line overriding all of them.

Output — the same `path:line: typo ==> fix` lines, the `  | reason` variant,
`FIXED:` lists on stderr, summary and count blocks, colour codes, context
lines, and the quiet-level bitmask, including its quirks: bit 8 suppresses
every finding without a reason, not just non-automatic fixes.

Exit codes — `0` clean, `64` usage error, `65` typos found, `78` ill-formed
config; argparse failures exit `2` exactly as before.

## Migration

`codespell` and `codespell-rs` are interchangeable on the command line. The
usual switch is a rename and nothing else:

```sh
alias codespell=codespell-rs
```

Config files do not change at all — `.codespellrc`, `setup.cfg` and
`pyproject.toml` are read with upstream's semantics, so a repository migrating
to the port keeps its skip globs, ignore lists and quiet level.

**pre-commit.** The hook ids are `codespell-rs` and `codespell-rs-write`:

```yaml
- repo: https://github.com/NavidGhoreyshi/codespell-rs
  rev: v0.2.0
  hooks:
  - id: codespell-rs
```

**GitHub Actions.**

```yaml
- name: codespell-rs
  run: |
    curl -L https://github.com/NavidGhoreyshi/codespell-rs/releases/latest/download/codespell-rs-x86_64-unknown-linux-musl -o /usr/local/bin/codespell
    chmod +x /usr/local/bin/codespell
    codespell --check-filenames --skip '*.po,*.ts'
```

## Extensions

`--exit-non-zero-on-fix` — upstream exits `0` after `-w` successfully fixes
everything, which is unhelpful in CI where "the tree was dirty" should fail.
With this flag the port exits `65` when it rewrote anything. It is registered
as a hidden option so that `usage:` and `-h` stay byte-identical to upstream.

## How it is built

Two crates: `codespell-core` (dictionaries, tokeniser, matching, fixing,
config) and `codespell-rs` (argument parsing, discovery, orchestration). The
builtin dictionaries are compiled into static tables by `build.rs`, so startup
parses nothing. No `unsafe` code anywhere, enforced by `#![forbid(unsafe_code)]`
and checked by the gate.

```sh
cargo test --workspace          # unit tests for the tricky pure logic
CODESPELL_BIN=$PWD/target/release/codespell-rs cargo test -p e2e
scripts/ub-gate.sh --slice N    # the hardening gate
scripts/corpus-diff.sh          # real-world corpora vs the oracle
```

## Prior art

[crate-ci/typos](https://github.com/crate-ci/typos) is the nearest existing
tool and already embeds codespell's dictionary, but its CLI and configuration
are its own. This port exists for exact compatibility instead. Upstream
discussion of sharing dictionaries: [codespell#3225](https://github.com/codespell-project/codespell/issues/3225).

## License

GPL-2.0, matching upstream codespell. The dictionaries under `crates/codespell-core/dictionaries/`
are CC-BY-SA 3.0 from the codespell project; see [`NOTICE`](NOTICE) for the
attribution required when redistributing binaries.
