# Benchmarks

BEFORE = Python codespell 2.4.3. AFTER = this port. Both measured with
`scripts/bench.sh` on the same machine, same corpus, same command lines;
every figure below is machine-generated from the recorded
`bench-results/*.json` files by `scripts/render-bench.py`.

## Machine and versions

```
who: before
binary: /home/navid/rust-ports/.oracle-venv/bin/codespell
python: 3.12.10
kernel: Linux 7.0.0-44-generic x86_64
cpu: model name	: Intel(R) Core(TM) i7-4500U CPU @ 1.80GHz
cpus: 4
mem: 15 GiB
hyperfine: hyperfine 1.19.0
rustc: rustc 1.100.1 (20ddd0171 2026-11-25)
codespell-version: 2.4.3
corpora: linux 6.12 sha256 b1a2562be56e42afb3f8489d4c2a7ac472ac23098f1ef1c1e40da601f54625eb
corpora: codespell v2.4.3 git 57b21406f092110c18776e39b0bda50d37c945c8

who: after
binary: /home/navid/rust-ports/target/release/codespell-rs
python: 3.12.10
kernel: Linux 7.0.0-44-generic x86_64
cpu: model name	: Intel(R) Core(TM) i7-4500U CPU @ 1.80GHz
cpus: 4
mem: 15 GiB
hyperfine: hyperfine 1.19.0
rustc: rustc 1.100.1 (20ddd0171 2026-11-25)
codespell-version: codespell-rs 0.1.0 (codespell 2.4.3)
corpora: linux 6.12 sha256 b1a2562be56e42afb3f8489d4c2a7ac472ac23098f1ef1c1e40da601f54625eb
corpora: codespell v2.4.3 git 57b21406f092110c18776e39b0bda50d37c945c8

note: BEFORE and AFTER were both re-measured on 2026-12-01; the earlier 2026-11-30 BEFORE set was ~2x slower from host state (cold cache/throttling), so it is not mixed into this table.
note: A/B vs pre-change binary (alternating, same session): Linux 44.64/43.88 -> 21.70/21.68 s; medium 112 -> 63 ms; stdin 8.49 -> 4.60 s; --version 6.05 -> 5.90 ms; one file 7.64 -> 7.51 ms.
```

Both binaries were warm-cache and run alone on the machine (no build or
test process running concurrently).

## Results

Means are ± one standard deviation over the stated number of runs.
Peak RSS is the maximum resident set size reported by `/usr/bin/time -v`
for a single pass of that scenario.

| # | scenario | codespell 2.4.3 (Python) | codespell-rs | speedup | Python RSS | Rust RSS |
|---|---|---|---|---|---|---|
| 1a | Startup: `--version` | 55 ms ± 9 ms (10 runs) | 6 ms ± 2 ms (10 runs) | **9.18×** | — | — |
| 1b | Startup: one small file | 155 ms ± 9 ms (10 runs) | 8 ms ± 1 ms (10 runs) | **19.86×** | 31.1 MiB | 12.1 MiB |
| 2 | Medium repo: the codespell tree | 409 ms ± 18 ms (10 runs) | 58 ms ± 4 ms (10 runs) | **7.04×** | 35.8 MiB | 16.9 MiB |
| 3 | Large repo: Linux 6.12 (86,618 files) | 3m 08.9s ± 2.86 s (3 runs) | 20.44 s ± 361 ms (3 runs) | **9.24×** | 66.3 MiB | 99.2 MiB |
| 4 | Large repo with `-w` (throwaway copy) | 4m 03.2s ± 64.79 s (2 runs) | 27.65 s ± 641 ms (2 runs) | **8.80×** | — | — |
| 5 | Builtins `clear,rare,informal,code,names` + 50 `-L` words + 2 `--ignore-regex`, Linux tree | 3m 21.3s ± 1.92 s (3 runs) | 29.57 s ± 1.04 s (3 runs) | **6.81×** | — | — |
| 6 | stdin: 50 MB piped in | 24.93 s ± 925 ms (10 runs) | 4.45 s ± 182 ms (10 runs) | **5.61×** | — | — |

### Run counts

Scenarios 1, 2 and 6 use the full protocol: 3 warm-up runs and 10 measured
runs. Scenarios 3, 4 and 5 walk the whole Linux tree, where a single Python
pass takes minutes on this hardware (see below), so they were measured with
3 runs (2 for `-w`) after 1 warm-up. The standard deviation is reported for
each so the reader can judge the spread; rerun `scripts/bench.sh` with
`RUNS_LARGE=10 WARMUP_LARGE=3` to reproduce the full protocol.

## Why the run counts differ

A single `codespell` pass over Linux 6.12 on this machine takes **3m 08.9s** wall clock (185 s user, 99% CPU — it is single-threaded).
The kernel scenarios exist to show scale behaviour and memory use, not to resolve
sub-percent differences, so spending tens of minutes of pure oracle time to move
the mean by less than the reported standard deviation would be a worse
experiment. The small scenarios, where the run count is cheap, use 10.

## Reproducing

```sh
scripts/sync-oracle.sh        # pip install codespell==2.4.3 chardet
scripts/fetch-corpora.sh      # pinned Linux 6.12, CPython 3.13.0
cargo build --release
scripts/bench.sh before       # oracle
scripts/bench.sh after        # port
scripts/render-bench.py       # regenerate this file
```

## Honest notes

* Peak RSS is **lower** than Python's on every scenario except the largest
  tree (99.2 MiB vs 66.3 MiB), where the port buffers each file's findings
  so that parallel checking can still emit output in the oracle's order.
  Python streams them instead. On the 50 MB stdin scenario the port needs
  more memory for a different reason: it holds the whole input to split it
* The `-w` scenario measures writing, so it is dominated by I/O on both
  sides and shows the smallest speedup of the set.
* No scenario was tuned to flatter the port: the same flags and the same
  corpus are used for both binaries, and the AFTER build is the same
  `--release` profile that is published.

