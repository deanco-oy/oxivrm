#!/bin/sh
# Checks the combinations of features that people are likely to use. Run it after changes
# to anything behind a feature.
set -eu
cd "$(dirname "$0")/.."
check() { echo "== $*"; cargo clippy --quiet "$@" -- -D warnings; }
check -p oxivrm --no-default-features --all-targets
check -p oxivrm-wgpu --no-default-features --features vulkan --all-targets
for feature in astc crowds jpeg pack webp; do
  check -p oxivrm-wgpu --no-default-features --features "vulkan,$feature"
done
check -p oxivrm-wgpu --features webgl --all-targets
check --workspace --all-targets
if rustup target list --installed | grep -q wasm32-unknown-unknown; then
  check -p oxivrm-web --target wasm32-unknown-unknown --no-default-features --features webgpu
  for feature in layers limbs lines lipsync materials nodes props record share swing touch; do
    check -p oxivrm-web --target wasm32-unknown-unknown --no-default-features --features "webgpu,$feature"
  done
  check -p oxivrm-web --target wasm32-unknown-unknown --no-default-features --features webgl
  check -p oxivrm-web --target wasm32-unknown-unknown
  check -p oxivrm-wgpu --target wasm32-unknown-unknown --no-default-features --features webgl
fi
