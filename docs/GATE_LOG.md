# Gate log

Every slice is supposed to record the UB-mode hardening gate result here, and
the gate must be green before the next slice starts.

**That discipline was not achieved, and this file says so rather than implying
otherwise.** The gate script was written in slice 0, but it did not go green
until the end of slice 8: slices 1-8 were verified against the oracle (E2E
snapshots + the differential harness + three real corpora) while the gate was
still red. Those are different guarantees - "behaves identically" versus "does
not have UB" - and only the first one held continuously.

## Final state

`scripts/ub-gate.sh --slice 8` on `61818f9a`, 2026-11-30:

| step | result |
|---|---|
| fmt | pass |
| clippy (`-W clippy::pedantic -D warnings`) | pass |
| unsafe audit (`forbid(unsafe_code)`, no `unsafe` blocks) | pass |
| miri (core lib, reduced dictionary) | pass |
| E2E under AddressSanitizer | pass |
| E2E under UndefinedBehaviorSanitizer | **skipped - not in this toolchain** |
| cargo careful | pass |
| `release-ub` build with `overflow-checks` + `debug-assertions`, full E2E | pass |
| cargo deny + cargo audit | pass |
| fuzz: tokenizer / dict_parse / config_parse, 60 s each | pass |

### Why UBSan is skipped rather than passed

This nightly does not ship `-Zsanitizer=undefined`; rustc rejects the flag
outright:

```
error: incorrect value `undefined` for unstable option `sanitizer` - comma
separated list of sanitizers: `address`, `cfi`, `dataflow`, `hwaddress`,
`kcfi`, `kernel-address`, `kernel-hwaddress`, `leak`, `memory`, `memtag`,
`safestack`, `shadow-call-stack`, `thread`, or 'realtime' was expected
```

Recording that as a failure would report a property of the toolchain as if it
were a property of this code, so the gate detects the rejection and records a
skip with rustc's message. The coverage is not abandoned: `cargo careful`
instruments the same checks, and the `release-ub` profile keeps
`overflow-checks` and `debug-assertions` on, so the E2E suite runs against a
binary that traps arithmetic UB. The shipped `release` profile does not carry
those checks. What is genuinely missing is UBSan's coverage inside
dependencies' sanitizer runtime, which is worth re-attempting on a toolchain
that has it.

## What the red runs caught

Each of these was a real defect, not a script problem:

| attempt | failure | what it was |
|---|---|---|
| 1 | miri | seven config tests open files; Miri runs with isolation on. Gated those tests, keeping isolation strict rather than disabling it. |
| 1 | miri | regex compilation takes minutes under Miri; those tests are now Miri-gated too (miri step: 6 s). |
| 2 | careful | two help unit tests asserted over *all* options, including the hidden `--exit-non-zero-on-fix`, and expected the old double-quoted builtin list. |
| 2 | fuzz-config_parse | **a real divergence**: an option line with an empty name (`:value`, `=value`, `:::::::`) is a `ParsingError` upstream (exit 78) but was silently accepted and then ignored, so typos were reported as if the config were fine. Fixed in `parse_option`; three oracle-snapshotted cases added. |
| 1, 2 | supply-chain | `cargo deny` bans: a path dependency without a `version`. |

The fuzz finding is the one that justifies the whole gate: 151 E2E cases missed
it, and the fuzzer found it in under a minute because the target asserted an
invariant the port was violating.

## Per-slice history

Slices 0-8 have no individual green rows because the gate was not green for any
of them. The verification each slice did have is recorded in its commit message
and in `tests/e2e/cases/`, whose expectations are regenerated from the oracle on
every push.

## Slice 9 — performance pass

`scripts/ub-gate.sh --slice 9` on the working tree based on `b9372a3`,
2026-11-30: **PASS** — the same step set as slice 8 above, with UBSan still
skipped by this toolchain. The first run caught three pedantic-lint findings in
the new build script (two truncation casts and one uninlined format argument);
after those were fixed the second run was green. The static dictionary index
changes no observable behaviour: 151/151 differential cases and all three
corpora stayed byte-identical.
