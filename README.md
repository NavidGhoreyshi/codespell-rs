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

* **145 end-to-end cases**, every expected stdout/stderr/exit code/rewritten
  file generated from codespell 2.4.3 itself (`scripts/diff_oracle.py --emit`),
  never hand-written.
* **Differential harness** (`scripts/diff-oracle.sh`) replays every case against
  the live oracle: zero unexpected differences.
* **Real corpora**: the Linux 6.12 tree (86,618 files), CPython 3.13.0 and
  codespell's own source produce byte-identical findings on stdout *and*
  stderr, with identical exit codes.
* **UB-mode gate**: miri, AddressSanitizer, UndefinedBehaviorSanitizer, cargo
  careful, a release build with overflow checks, cargo-deny + cargo-audit and
  three fuzz targets. Results per slice in `docs/GATE_LOG.md`.

Anything that knowingly differs is listed in [`docs/DIVERGENCES.md`](docs/DIVERGENCES.md).

## Install

```sh
cargo install codespell-rs          # from crates.io (see the TODO below)
# or a prebuilt static binary:
curl -L https://github.com/example/codespell-rs/releases/latest/download/codespell-rs-x86_64-unknown-linux-musl -o codespell-rs
chmod +x codespell-rs
```

Release artifacts are built for `x86_64-unknown-linux-musl`,
`aarch64-apple-darwin`, `x86_64-apple-darwin` and
`x86_64-pc-windows-msvc`.

> **TODO:** `codespell-rs` is a placeholder name. Confirm the crate and binary
> name before publishing; the CLI takes its `prog` name from `argv[0]`, so
> installing the binary as `codespell` makes every usage message byte-identical
> to upstream.

## Why migrate

| scenario | codespell 2.4.3 | codespell-rs | speedup |
|---|---|---|---|
| Startup: `--version` | 136 ms ± 25 ms (10 runs) | 4 ms ± 1 ms (10 runs) | **32.57×** |
| Startup: one small file | 380 ms ± 54 ms (10 runs) | 9 ms ± 4 ms (10 runs) | **40.07×** |
| Medium repo: the codespell tree | 1.02 s ± 107 ms (10 runs) | 163 ms ± 81 ms (10 runs) | **6.30×** |
| Large repo: Linux 6.12 (86,618 files) | 7m 40.4s ± 80.18 s (3 runs) | 56.07 s ± 569 ms (3 runs) | **8.21×** |
| Large repo with `-w` (throwaway copy) | 7m 17.8s ± 1m 39.5s (2 runs) | 72.29 s ± 5.29 s (2 runs) | **6.06×** |
| Builtins `clear,rare,informal,code,names` + 50 `-L` words + 2 `--ignore-regex`, Linux tree | 3m 50.4s ± 1.61 s (3 runs) | 83.35 s ± 1.16 s (3 runs) | **2.76×** |
| stdin: 50 MB piped in | 25.07 s ± 4.11 s (10 runs) | 10.49 s ± 272 ms (10 runs) | **2.39×** |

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
option-heavy and stdin runs gain the least (2.4-2.8x), because they are
dominated by per-line Python work the port has already eliminated elsewhere,
and the `-w` scenario includes writing tens of thousands of files. Peak RSS is
lower than Python's everywhere except the largest tree (93.7 MiB vs 66.6 MiB),
where the port buffers each file's findings so that parallel checking can still
emit output in the oracle's order; Python streams them. All of it is reported
in the table rather than buried.

**Why a single binary matters.** Python codespell needs an interpreter, a
`pip install` per environment, and `chardet` for `-e`. The port is one static
executable with the dictionaries compiled in: no data files to locate, no
`PYTHONPATH`, nothing to keep in sync between a CI image and a developer's
laptop. Startup drops from ~136 ms to a few milliseconds because nothing is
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
- repo: https://github.com/example/codespell-rs
  rev: v0.1.0
  hooks:
  - id: codespell-rs
```

**GitHub Actions.**

```yaml
- name: codespell-rs
  run: |
    curl -L https://github.com/example/codespell-rs/releases/latest/download/codespell-rs-x86_64-unknown-linux-musl -o /usr/local/bin/codespell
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

GPL-2.0, matching upstream codespell. The dictionaries under `dictionaries/`
are CC-BY-SA 3.0 from the codespell project; see [`NOTICE`](NOTICE) for the
attribution required when redistributing binaries.
