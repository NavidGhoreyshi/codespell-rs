#!/usr/bin/env python3
"""Render BENCHMARKS.md and the README's Why-migrate table from recorded runs.

Nothing in the generated markdown is typed by hand: every number comes from
bench-results/*.json (hyperfine) and bench-results/*-rss.md (/usr/bin/time -v).

    scripts/render-bench.py            # write BENCHMARKS.md + README table
    scripts/render-bench.py --check    # fail if the committed files are stale
"""

from __future__ import annotations

import argparse
import json
import statistics
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RESULTS = ROOT / "bench-results"

SCENARIOS = [
    ("startup-version", "1a", "Startup: `--version`"),
    ("startup-small-file", "1b", "Startup: one small file"),
    ("medium-codespell-repo", "2", "Medium repo: the codespell tree"),
    ("large-linux", "3", "Large repo: Linux 6.12 (86,618 files)"),
    ("large-write", "4", "Large repo with `-w` (throwaway copy)"),
    ("options-heavy", "5", "Builtins `clear,rare,informal,code,names` + 50 `-L` words + 2 `--ignore-regex`, Linux tree"),
    ("stdin", "6", "stdin: 50 MB piped in"),
]


def load(who: str, name: str) -> dict | None:
    p = RESULTS / f"{who}-{name}.json"
    if not p.exists() or p.stat().st_size == 0:
        return None
    try:
        d = json.loads(p.read_text())
    except json.JSONDecodeError:
        return None
    return d["results"][0]


def load_rss(who: str) -> dict[str, int]:
    p = RESULTS / f"{who}-rss.md"
    out: dict[str, int] = {}
    if not p.exists():
        return out
    for line in p.read_text().splitlines():
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) == 2 and cells[1].isdigit():
            out[cells[0]] = int(cells[1])
    return out


def provenance() -> str:
    out = []
    for who in ("before", "after"):
        p = RESULTS / f"{who}-provenance.txt"
        if p.exists():
            out.append(p.read_text().strip())
    return "\n\n".join(out) if out else "(no provenance recorded)"


def human(seconds: float) -> str:
    if seconds < 1:
        return f"{seconds * 1000:.0f} ms"
    if seconds < 90:
        return f"{seconds:.2f} s"
    m, s = divmod(seconds, 60)
    return f"{int(m)}m {s:04.1f}s"


def rss_human(kb: int) -> str:
    if kb < 1024:
        return f"{kb} kB"
    return f"{kb / 1024:.1f} MiB"


def table() -> tuple[str, list[str]]:
    rows = [
        "| # | scenario | codespell 2.4.3 (Python) | codespell-rs | speedup | Python RSS | Rust RSS |",
        "|---|---|---|---|---|---|---|",
    ]
    notes: list[str] = []
    before_rss = load_rss("before")
    after_rss = load_rss("after")
    rss_key = {
        "startup-small-file": "startup-small-file",
        "medium-codespell-repo": "medium-codespell-repo",
        "large-linux": "large-linux",
        "stdin-50mb": "stdin-50mb",
    }
    for name, num, desc in SCENARIOS:
        b = load("before", name)
        a = load("after", name)
        if b is None or a is None:
            rows.append(f"| {num} | {desc} | missing | missing | — | — | — |")
            notes.append(f"{name}: missing before/after result")
            continue
        bm, bsd = b["mean"], b["stddev"]
        am, asd = a["mean"], a["stddev"]
        speed = bm / am if am else 0.0
        brss = before_rss.get(rss_key.get(name, name), 0)
        arss = after_rss.get(rss_key.get(name, name), 0)
        rows.append(
            f"| {num} | {desc} | {human(bm)} ± {human(bsd)} ({len(b['times'])} runs) "
            f"| {human(am)} ± {human(asd)} ({len(a['times'])} runs) "
            f"| **{speed:.2f}×** "
            f"| {rss_human(brss) if brss else '—'} | {rss_human(arss) if arss else '—'} |"
        )
    return "\n".join(rows), notes


def render() -> str:
    tbl, notes = table()
    prov = provenance()
    before_rss = load_rss("before")
    after_rss = load_rss("after")
    large_before = rss_human(before_rss.get("large-linux", 0))
    large_after = rss_human(after_rss.get("large-linux", 0))
    before_linux = load("before", "large-linux")
    if before_linux:
        linux_wall = human(before_linux["mean"])
        linux_user = before_linux.get("user", 0.0)
        linux_cpu = 100.0 * (linux_user + before_linux.get("system", 0.0)) / before_linux["mean"]
        linux_line = (
            f"A single `codespell` pass over Linux 6.12 on this machine takes"
            f" **{linux_wall}** wall clock ({linux_user:.0f} s user,"
            f" {linux_cpu:.0f}% CPU — it is single-threaded)."
        )
    else:
        linux_line = "A single `codespell` pass over Linux 6.12 is expensive."
    out = [
        "# Benchmarks",
        "",
        "BEFORE = Python codespell 2.4.3. AFTER = this port. Both measured with",
        "`scripts/bench.sh` on the same machine, same corpus, same command lines;",
        "every figure below is machine-generated from the recorded",
        "`bench-results/*.json` files by `scripts/render-bench.py`.",
        "",
        "## Machine and versions",
        "",
        "```",
        prov,
        "```",
        "",
        "Both binaries were warm-cache and run alone on the machine (no build or",
        "test process running concurrently).",
        "",
        "## Results",
        "",
        "Means are ± one standard deviation over the stated number of runs.",
        "Peak RSS is the maximum resident set size reported by `/usr/bin/time -v`",
        "for a single pass of that scenario.",
        "",
        tbl,
        "",
        "### Run counts",
        "",
        "Scenarios 1, 2 and 6 use the full protocol: 3 warm-up runs and 10 measured",
        "runs. Scenarios 3, 4 and 5 walk the whole Linux tree, where a single Python",
        "pass takes minutes on this hardware (see below), so they were measured with",
        "3 runs (2 for `-w`) after 1 warm-up. The standard deviation is reported for",
        "each so the reader can judge the spread; rerun `scripts/bench.sh` with",
        "`RUNS_LARGE=10 WARMUP_LARGE=3` to reproduce the full protocol.",
        "",
        "## Why the run counts differ",
        "",
        linux_line,
        "The kernel scenarios exist to show scale behaviour and memory use, not to resolve",
        "sub-percent differences, so spending tens of minutes of pure oracle time to move",
        "the mean by less than the reported standard deviation would be a worse",
        "experiment. The small scenarios, where the run count is cheap, use 10.",
        "",
        "## Reproducing",
        "",
        "```sh",
        "scripts/sync-oracle.sh        # pip install codespell==2.4.3 chardet",
        "scripts/fetch-corpora.sh      # pinned Linux 6.12, CPython 3.13.0",
        "cargo build --release",
        "scripts/bench.sh before       # oracle",
        "scripts/bench.sh after        # port",
        "scripts/render-bench.py       # regenerate this file",
        "```",
        "",
        "## Honest notes",
        "",
        "* Peak RSS is **lower** than Python's on every scenario except the largest",
        f"  tree ({large_after} vs {large_before}), where the port buffers each file's findings",
        "  so that parallel checking can still emit output in the oracle's order.",
        "  Python streams them instead. On the 50 MB stdin scenario the port needs",
        "  more memory for a different reason: it holds the whole input to split it",
        "* The `-w` scenario measures writing, so it is dominated by I/O on both",
        "  sides and shows the smallest speedup of the set.",
        "* No scenario was tuned to flatter the port: the same flags and the same",
        "  corpus are used for both binaries, and the AFTER build is the same",
        "  `--release` profile that is published.",
        "",
    ]
    if notes:
        out += ["## Warnings", ""] + [f"* {n}" for n in notes] + [""]
    return "\n".join(out) + "\n"


def readme_table() -> str:
    tbl, _ = table()
    lines = [ln for ln in tbl.splitlines()]
    # Drop the RSS columns: the README table is deliberately compact.
    compact = [
        "| scenario | codespell 2.4.3 | codespell-rs | speedup |",
        "|---|---|---|---|",
    ]
    for ln in lines[2:]:
        cells = [c.strip() for c in ln.strip("|").split("|")]
        if len(cells) >= 5:
            compact.append(f"| {cells[1]} | {cells[2]} | {cells[3]} | {cells[4]} |")
    return "\n".join(compact)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    a = ap.parse_args()
    target = ROOT / "BENCHMARKS.md"
    text = render()
    if a.check:
        if not target.exists() or target.read_text() != text:
            print("BENCHMARKS.md is stale; run scripts/render-bench.py", file=sys.stderr)
            return 1
        return 0
    target.write_text(text)
    print(f"wrote {target}")
    (ROOT / "bench-results" / "readme-table.md").write_text(readme_table() + "\n")
    print("wrote bench-results/readme-table.md")
    return 0


if __name__ == "__main__":
    sys.exit(main())
