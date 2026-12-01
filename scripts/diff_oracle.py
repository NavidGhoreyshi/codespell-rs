#!/usr/bin/env python3
"""Differential harness: run Python codespell 2.4.3 and codespell-rs on the same
input with the same flags, then diff stdout, stderr, exit code and the resulting
file tree.

Every E2E case must pass through here. Snapshots in tests/e2e/cases/*/expected
are produced by --emit rather than written by hand, so the oracle is always the
source of truth.

Usage
-----
  scripts/diff_oracle.py --case tests/e2e/cases/foo
  scripts/diff_oracle.py --dir some/fixture -- -d -w sub/dir
  scripts/diff_oracle.py --all                       # every case under tests/e2e
  scripts/diff_oracle.py --case X --emit             # (re)write expected/ from oracle
"""

from __future__ import annotations

import argparse
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ORACLE = Path(os.environ.get("ORACLE_BIN", ROOT / ".oracle-venv" / "bin" / "codespell"))
RUST = Path(os.environ.get("RUST_BIN", ROOT / "target" / "release" / "codespell-rs"))
CASES = ROOT / "tests" / "e2e" / "cases"

# Exit code of the oracle when it is asked for its version; the Rust port prints
# its own version string, which is a documented divergence (see docs/DIVERGENCES.md).
KNOWN_DIVERGENCE_FILE = "known-divergence"


def norm(data: bytes, cwd: Path) -> bytes:
    """Replace the run directory with a stable token so absolute paths compare."""
    return data.replace(str(cwd).encode(), b"@CWD@")


def build_tree(src: Path, dst: Path) -> None:
    """Copy a fixture tree, preserving modes and symlinks."""
    if not src.exists():
        dst.mkdir(parents=True, exist_ok=True)
        return
    shutil.copytree(src, dst, symlinks=True, dirs_exist_ok=True)


def snapshot_tree(root: Path) -> dict[str, str]:
    """Map relative path -> content digest-ish description for files under root."""
    out: dict[str, str] = {}
    if not root.exists():
        return out
    for p in sorted(root.rglob("*")):
        rel = str(p.relative_to(root))
        if p.is_symlink():
            out[rel] = "symlink:" + os.readlink(p)
        elif p.is_file():
            out[rel] = "file:" + p.read_bytes().hex()
        elif p.is_dir():
            out[rel] = "dir"
    return out


def read_spec(case: Path) -> dict:
    spec: dict = {"args": [], "stdin": b"", "env": {}, "skip": False}
    cmd = case / "cmd"
    if cmd.exists():
        spec["args"] = shlex.split(cmd.read_text(encoding="utf-8").strip())
    stdin = case / "stdin"
    if stdin.exists():
        spec["stdin"] = stdin.read_bytes()
    envf = case / "env"
    if envf.exists():
        for line in envf.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if line and not line.startswith("#"):
                k, _, v = line.partition("=")
                spec["env"][k] = v
    if (case / "skip").exists():
        spec["skip"] = (case / "skip").read_text(encoding="utf-8").strip()
    if sys.platform == "win32" and (case / "skip-windows").exists():
        spec["skip"] = (
            case / "skip-windows"
        ).read_text(encoding="utf-8").strip()
    # Cases that exercise a port extension the oracle does not have. Their
    # expectations are hand-written and derived from the nearest oracle case.
    if (case / "no-oracle").exists():
        spec["skip"] = "oracle cannot run: " + (
            case / "no-oracle"
        ).read_text(encoding="utf-8").strip().splitlines()[0]
    return spec


def run_once(binary: Path, spec: dict, fixture: Path | None, want_tree: bool) -> dict:
    """Run `binary` in a fresh copy of `fixture`; capture everything.

    The binary is always invoked through a copy named ``codespell``: argparse
    derives ``prog`` from argv[0], so the name is part of the observed output
    (usage lines and ``codespell: error:`` prefixes).
    """
    tmp = Path(tempfile.mkdtemp(prefix="csdiff-", dir=os.environ.get("TMPDIR") or None))
    try:
        cwd = tmp / "work"
        bindir = tmp / "bin"
        bindir.mkdir()
        invoked = bindir / "codespell"
        shutil.copy2(binary, invoked)
        if fixture is not None:
            build_tree(fixture, cwd)
        else:
            cwd.mkdir(parents=True)
        env = dict(os.environ)
        env.pop("CODESPELL_RS_FORCE_COLOR", None)
        env.update(spec.get("env") or {})
        env["PYTHONIOENCODING"] = "utf-8"
        # Keep both binaries away from a tty so color auto-detection agrees.
        env["TERM"] = "dumb"
        try:
            proc = subprocess.run(
                [str(invoked), *spec["args"]],
                cwd=str(cwd),
                input=spec["stdin"],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                env=env,
                timeout=int(os.environ.get("DIFF_TIMEOUT", "300")),
            )
            code, out, err = proc.returncode, proc.stdout, proc.stderr
        except subprocess.TimeoutExpired:
            code, out, err = -999, b"<timeout>", b"<timeout>"
        return {
            "exit": code,
            "stdout": norm(out, cwd),
            "stderr": norm(err, cwd),
            "files": snapshot_tree(cwd) if want_tree else {},
        }
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def compare(got: dict, want: dict) -> list[str]:
    diffs = []
    if got["exit"] != want["exit"]:
        diffs.append(f"exit: got {got['exit']} want {want['exit']}")
    if got["stdout"] != want["stdout"]:
        diffs.append("stdout:\n" + unified(got["stdout"], want["stdout"]))
    if got["stderr"] != want["stderr"]:
        diffs.append("stderr:\n" + unified(got["stderr"], want["stderr"]))
    if got["files"] != want["files"]:
        names = sorted(set(got["files"]) | set(want["files"]))
        for n in names:
            g, w = got["files"].get(n, "<absent>"), want["files"].get(n, "<absent>")
            if g != w:
                diffs.append(f"file {n}:\n" + unified(hexbytes(g), hexbytes(w)))
    return diffs


def hexbytes(v: str) -> bytes:
    if v.startswith("file:"):
        try:
            return bytes.fromhex(v[5:])
        except ValueError:
            return v.encode()
    return v.encode()


def unified(got: bytes, want: bytes) -> str:
    import difflib

    gl = got.decode("utf-8", "backslashreplace").splitlines(keepends=True)
    wl = want.decode("utf-8", "backslashreplace").splitlines(keepends=True)
    return "".join(difflib.unified_diff(gl, wl, fromfile="rust", tofile="oracle", n=3))


def emit(case: Path, spec: dict, result: dict) -> None:
    exp = case / "expected"
    if exp.exists():
        shutil.rmtree(exp)
    exp.mkdir(parents=True)
    (exp / "stdout").write_bytes(result["stdout"])
    (exp / "stderr").write_bytes(result["stderr"])
    (exp / "exit").write_text(str(result["exit"]) + "\n", encoding="utf-8")
    files = exp / "files"
    if files.exists():
        shutil.rmtree(files)
    fixture = case / "files"
    before = snapshot_tree(fixture) if fixture.exists() else {}
    if result["files"] != before:
        files.mkdir()
        for rel, desc in result["files"].items():
            if not desc.startswith("file:"):
                continue
            if before.get(rel) == desc:
                continue
            dst = files / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            dst.write_bytes(bytes.fromhex(desc[5:]))


def check_case(case: Path, do_emit: bool, verbose: bool) -> tuple[str, list[str]]:
    spec = read_spec(case)
    if spec["skip"]:
        return "skip", [spec["skip"]]
    fixture = case / "files" if (case / "files").exists() else None
    want = run_once(ORACLE, spec, fixture, want_tree=True)
    if do_emit:
        emit(case, spec, want)
        return "emit", []
    got = run_once(RUST, spec, fixture, want_tree=True)
    diffs = compare(got, want)
    if diffs and (case / KNOWN_DIVERGENCE_FILE).exists():
        return "known", []
    if diffs and verbose:
        for d in diffs:
            print(f"  {d}", file=sys.stderr)
    return ("pass" if not diffs else "fail"), diffs


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--case", type=Path)
    ap.add_argument("--all", action="store_true")
    ap.add_argument("--dir", type=Path, help="ad-hoc fixture directory")
    ap.add_argument("--emit", action="store_true")
    ap.add_argument("-v", "--verbose", action="store_true")
    ap.add_argument("rest", nargs=argparse.REMAINDER)
    a = ap.parse_args()

    if not ORACLE.exists():
        print(f"differential harness: missing oracle at {ORACLE}", file=sys.stderr)
        return 2
    if not a.emit and not RUST.exists():
        print(f"differential harness: missing rust binary at {RUST}", file=sys.stderr)
        return 2

    if a.dir is not None:
        args = list(a.rest)
        if args and args[0] == "--":
            args = args[1:]
        spec = {"args": args, "stdin": b"", "env": {}}
        fixture = a.dir if a.dir.exists() else None
        want = run_once(ORACLE, spec, fixture, want_tree=True)
        if a.emit:
            print(json.dumps({k: (v if k != "files" else "…") for k, v in want.items()}))
            return 0
        got = run_once(RUST, spec, fixture, want_tree=True)
        diffs = compare(got, want)
        if diffs:
            for d in diffs:
                print(d, file=sys.stderr)
            return 1
        return 0

    cases: list[Path] = []
    if a.all:
        cases = sorted(p for p in CASES.iterdir() if p.is_dir())
    elif a.case:
        cases = [a.case]
    else:
        ap.error("need --case, --all or --dir")

    counts = {"pass": 0, "fail": 0, "skip": 0, "known": 0, "emit": 0}
    failed = []
    for c in cases:
        verdict, info = check_case(c, a.emit, a.verbose or len(cases) <= 3)
        counts[verdict] += 1
        tag = {"pass": "ok  ", "fail": "FAIL", "skip": "skip", "known": "known", "emit": "emit"}[verdict]
        print(f"{tag} {c.name}")
        if verdict == "fail":
            failed.append(c.name)
    print(
        f"\n{counts['pass']} passed, {counts['fail']} failed, "
        f"{counts['known']} known-divergence, {counts['skip']} skipped"
        + (f", {counts['emit']} emitted" if counts["emit"] else "")
    )
    if failed:
        print("failed: " + ", ".join(failed), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
