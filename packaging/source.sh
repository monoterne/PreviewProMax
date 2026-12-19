#!/usr/bin/env bash
# Produce the same checkout CI built, including the complete locked Rust sources.
set -euo pipefail
out="$PWD/target/release/bundle"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out" "$work/PreviewProMax"
git archive HEAD | tar -xf - -C "$work/PreviewProMax"
(
  cd "$work/PreviewProMax"
  # Keep the helper and its build products out of the source archive.
  CARGO_TARGET_DIR="$work/target" cargo xtask vendor-notices
  # GPUI Apple finds its shader definitions in the sibling gpui directory.
  cargo vendor --locked vendor >> .cargo/config.toml
  test -s vendor/gpui/src/gpui.rs
  cargo metadata --format-version 1 --offline --locked >/dev/null
)
tar -C "$work" -czf "$out/PreviewProMax-source.tar.gz" PreviewProMax
