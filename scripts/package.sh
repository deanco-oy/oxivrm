#!/bin/sh
# Makes the packages for crates.io and builds each of them the way its users would.
#
#   scripts/package.sh                      only tries it, and uploads nothing
#   scripts/package.sh publish              uploads them, which cannot be undone
#   scripts/package.sh publish --exclude oxivrm --exclude oxivrm-convert
#                                           goes on after an upload that stopped partway, without the crates that are
#                                           on crates.io already
#
# crates.io takes 5 new crates at once and then one more every 10 minutes, so the first upload of all 7 stops partway.
#
# Packages can only hold files from their own folder. So this works on a copy of the last commit, where each crate gets
# the licenses, and oxivrm-wgpu30 the source that it shares with oxivrm-wgpu. Cargo finds the right order by itself:
# oxivrm first, then oxivrm-convert, -lipsync, -wgpu, -wgpu30 and -doctor, and oxivrm-bevy last. oxivrm-web and
# oxivrm-unpack are not among them, because web pages need their JavaScript too.
set -eu
cd "$(dirname "$0")/.."
copy=$(mktemp -d)
# A new folder each time, or Cargo would take crates of the last run from its cache.
export CARGO_TARGET_DIR="$copy/target"
trap 'rm -rf "$copy"' EXIT
git archive HEAD | tar -x -C "$copy"
cd "$copy"

renderer=crates/oxivrm-bevy/renderer
cp -r crates/oxivrm-wgpu/src "$renderer/src"
sed -i.old 's|^path = "../../oxivrm-wgpu/src/lib.rs"|path = "src/lib.rs"|' "$renderer/Cargo.toml"
for crate in crates/* "$renderer"; do
  cp LICENSE-APACHE LICENSE-MIT "$crate"
done

# One workspace for all, so that crates find each other before they are on crates.io.
sed -i.old '/^exclude = /d; s|^members = .*|members = ["crates/*", "crates/oxivrm-bevy/renderer"]|' Cargo.toml
sed -i.old '/^\[workspace\]/,/^$/d; /^\[profile/,/^$/d' crates/oxivrm-bevy/Cargo.toml
find . -name '*.old' -delete

if [ "${1:-}" = publish ]; then
  shift
  cargo publish --workspace "$@"
else
  cargo package --workspace --exclude oxivrm-web --exclude oxivrm-unpack
fi
