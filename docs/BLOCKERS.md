# Blockers

A step that failed more than twice in a loop stops here, with what was tried and
exactly what was seen, before continuing.

## Open

None.

## Closed

### B3. `cp -al` hardlinks made the `-w` benchmark rewrite its own source tree

**Seen:** after the first BEFORE run, `codespell` over the Linux tree reported
17,993 findings instead of 58,239, and ran in 209 s instead of ~460 s.

**Cause:** the `-w` scenario prepared each run with
`cp -al corpora/linux corpora/linux-w`. Hardlinks share inodes, and codespell
writes with `open(path, "w")`, which truncates the existing inode. Every fix
therefore rewrote the shared inode, so the "disposable copy" and the pristine
tree were the same bytes. By the second -w run there was little left to fix,
and scenario 5 then measured a partially corrected tree.

**Worked around by:** the -w scenario now extracts a private copy from the
pinned tarball for each run (`tar -xf linux-6.12.tar.xz -C $W_DIR`), prepared
outside hyperfine's timing window. The corpus was re-fetched and verified
byte-clean (58,239 findings again) and scenarios 4 and 5 were re-measured from
scratch.

**Lesson:** a hardlink farm is only disposable if nothing writes in place. The
port now writes in place too, matching `open(path, "w")`, so the same warning
applies to both binaries; the `-w` scenario extracts a private copy from the
pinned tarball for every run.

### B1. `git clone` of torvalds/linux stalls on the ref advertisement

**Seen:** `git clone --depth 1 --branch v6.12 https://github.com/torvalds/linux.git`
sat for 7+ minutes with 112 KB on disk and no pack transfer.

**Cause:** the repository advertises on the order of a million refs; the
negotiation completes long before any objects move, and a shallow single-branch
clone does not avoid it.

**Worked around by:** downloading the tagged release tarball from
`cdn.kernel.org` (147,906,904 bytes, sha256
`b1a2562be56e42afb3f8489d4c2a7ac472ac23098f1ef1c1e40da601f54625eb`, verified
against kernel.org's published `sha256sums`). Same tree, pinned by checksum.
Recorded in `docs/CORPORA.md`.

### B2. GitHub codeload rate limit

**Seen:** `https://codeload.github.com/torvalds/linux/tar.gz/refs/tags/v6.12`
returned a 313-byte body: `429: This request was rate-limited`.

**Worked around by:** using the upstream project's own download host (kernel.org
for Linux, python.org for CPython) instead of GitHub tarballs.
