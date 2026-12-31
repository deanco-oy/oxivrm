#!/bin/sh
# Checks the combinations of features that people are likely to use. Run it after changes
# to anything behind a feature.
set -eu
cd "$(dirname "$0")/.."
check() { echo "== $*"; cargo clippy --quiet "$@" -- -D warnings; }
check -p oxivrm --no-default-features --all-targets
for feature in draco meshopt; do
  check -p oxivrm --no-default-features --features "$feature" --all-targets
done
check -p oxivrm --all-features --all-targets
check -p oxivrm-convert --no-default-features --all-targets
check -p oxivrm-wgpu --no-default-features --features vulkan --all-targets
for feature in astc crowds jpeg ktx2 pack shaders webp; do
  check -p oxivrm-wgpu --no-default-features --features "vulkan,$feature"
done
check -p oxivrm-wgpu --features webgl,shaders --all-targets
check -p oxivrm-wgpu --features ktx2 --all-targets
check --workspace --all-targets
if rustup target list --installed | grep -q wasm32-unknown-unknown; then
  check -p oxivrm-web --target wasm32-unknown-unknown --no-default-features --features webgpu
  for feature in convert layers limbs lines lipsync materials nodes props record shaders share swing touch unity unpack; do
    check -p oxivrm-web --target wasm32-unknown-unknown --no-default-features --features "webgpu,$feature"
  done
  check -p oxivrm-web --target wasm32-unknown-unknown --no-default-features --features webgl
  check -p oxivrm-web --target wasm32-unknown-unknown
  for feature in images meshes; do
    check -p oxivrm-unpack --target wasm32-unknown-unknown --no-default-features --features "$feature"
  done
  check -p oxivrm-wgpu --target wasm32-unknown-unknown --no-default-features --features webgl
fi
