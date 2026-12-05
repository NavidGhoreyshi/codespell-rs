# Releasing

The version lives in two places and must agree:

- `VERSION` (used by the release workflow's tag check and the README),
- `[workspace.package].version` in `Cargo.toml`.

The release workflow refuses to build when the pushed tag is not `v$(cat VERSION)`.

## 1. Verify the tree

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings -W clippy::pedantic
cargo test --workspace
cargo publish --dry-run -p codespell-core
scripts/ub-gate.sh --slice N
```

`cargo publish --dry-run -p codespell-rs` only succeeds after `codespell-core`
exists on crates.io; until then, `cargo package -p codespell-rs --list` is the
local check.

## 2. Publish the GitHub release

```sh
git tag -a "v$(cat VERSION)" -m "codespell-rs $(cat VERSION)"
git push origin "v$(cat VERSION)"
```

The tag starts `.github/workflows/release.yml`. It builds five targets, uploads
both a `.tar.gz` and the raw binary (the raw names are what the README's `curl`
command uses), and publishes the GitHub release with generated notes.

Check the result:

```sh
gh run list --workflow release.yml --limit 3
gh release view "v$(cat VERSION)"
curl -fL -o /tmp/codespell-rs \
  "https://github.com/NavidGhoreyshi/codespell-rs/releases/latest/download/codespell-rs-x86_64-unknown-linux-musl"
file /tmp/codespell-rs
```

## 3. Publish to crates.io

This is irreversible for a given version: crates.io never lets `0.2.0` be
reused, even after `cargo yank`. Confirm the version first, then publish core
before the CLI (the CLI's path dependency carries `version = "0.2.0"`).

```sh
cargo login              # once per machine; stores a token in ~/.cargo/credentials.toml
cargo publish -p codespell-core
cargo publish -p codespell-rs
```

Alternatively set `CARGO_REGISTRY_TOKEN` in the environment for CI. Never put
the token in a tracked file.

## 4. After publishing

- Confirm both crates are visible: `cargo search codespell-rs`.
- Install from the registry in a clean directory: `cargo install codespell-rs`.
- Update `README.md` only if the install instructions or artifact names changed.
