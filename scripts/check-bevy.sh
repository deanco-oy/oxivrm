#!/bin/sh
# Checks and tests oxivrm-bevy, which is a workspace of its own. The first run builds Bevy.
set -eu
cd "$(dirname "$0")/../crates/oxivrm-bevy"
# The renderer for Bevy's wgpu must offer the same features as the original.
features() { sed -n '/^\[features\]/,/^\[dependencies\]/p' "$1"; }
[ "$(features Cargo.toml)" ] && [ "$(features renderer/Cargo.toml)" = "$(features ../oxivrm-wgpu/Cargo.toml)" ] || {
  echo "renderer/Cargo.toml and ../oxivrm-wgpu/Cargo.toml have different features"; exit 1
}
cmp ../oxivrm-wgpu/THIRD-PARTY-NOTICES.md renderer/THIRD-PARTY-NOTICES.md || {
  echo "copy ../oxivrm-wgpu/THIRD-PARTY-NOTICES.md to renderer"; exit 1
}
check() { echo "== $*"; cargo clippy --quiet "$@" -- -D warnings; }
check --lib --no-default-features
check --workspace --all-targets
cargo test --workspace
