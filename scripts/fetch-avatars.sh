#!/bin/sh
# Downloads the avatars that the tests use. Each has its own license: see its
# metadata. They are not part of oxivrm and must not be committed.
set -eu
cd "$(dirname "$0")/.."
mkdir -p avatars
# Saves the file at an address, under the name in the second argument if there is one.
get() {
  file="avatars/${2:-$(basename "$1")}"
  [ -s "$file" ] || curl -fsSL "https://raw.githubusercontent.com/$1" -o "$file"
}
# Always the same versions, so that the tests get what they were written for.
spec=vrm-c/vrm-specification/94e82dd346fa6cf0337c4421728640e5252dd38e/samples
get $spec/Seed-san/vrm/Seed-san.vrm sample-a.vrm
get $spec/VRM1_Constraint_Twist_Sample/vrm/VRM1_Constraint_Twist_Sample.vrm sample-b.vrm
for name in VRMC_materials_mtoon_UV_Animation_Test VRMC_vrm_expressions_isBinary_Overridden VRMC_vrm_expressions_isBinary_Overrides; do
  get $spec/$name/vrm/$name.vrm
done
get vrm-c/UniVRM/0c9d3359e661af860938ec250eec79a0ac92df46/Tests/Models/Alicia_vrm-0.51/AliciaSolid_vrm-0.51.vrm sample-c.vrm
get pixiv/three-vrm/d381848d37a6342b9e4b0c1dc94a91e0d0b95648/packages/three-vrm-animation/examples/models/test.vrma sample.vrma
