# Working on oxivrm

This page is for people who want to change oxivrm itself. Apps that use it never download the files below.

## Tests

```sh
scripts/fetch-avatars.sh   # downloads the sample files below into avatars/, which git ignores
cargo test
```

The sample files are not in this repository or in the packages. They have licenses of their own:

| Files | Made by | License |
| --- | --- | --- |
| [Seed-san] | VirtualCast, Inc. | [VRM Public License 1.0] |
| [VRM1_Constraint_Twist_Sample], and three [small test files] whose names start with `VRMC_` | pixiv Inc. | [VRM Public License 1.0] |
| [An animation][sample animation] | pixiv Inc. | [MIT][sample animation license] |

There is no download of an avatar in VRM 0.x, the older format. Instead, a small program
(`crates/oxivrm/tests/common/older.rs`) makes `sample-0x.vrm` out of VRM1_Constraint_Twist_Sample, whose license allows
changes. It lacks the oddities of files from real exporters of that time, so try some of your own too if you change how
VRM 0.x is read.

Without the avatars, or without a GPU or a software renderer such as Mesa's llvmpipe, the tests that need them fail
and say so. `SKIP_MISSING=1 cargo test` skips those instead. They then count as passed without checking anything, so
don't use it to find out whether oxivrm works. One test of compressed textures needs a GPU of a phone, and is always
skipped elsewhere.

`tests/parity.rs` compares oxivrm with recordings of another VRM implementation. In the recordings, four things are
corrected that oxivrm does differently on purpose:

- Spring bones keep their length while the avatar moves.
- Eyes aim from where the head is now, not from where it was in the frame before.
- Eyes that are bones use the limits for up and down the right way around.
- The gravity direction of VRM 0.x spring bones is converted from the left-handed axes of that format, as its
  official importer does.

The small packed files in `tests/packed` of oxivrm and oxivrm-wgpu, and what they must unpack to, come from the official
packers and decoders. `tools/packed-samples` makes them (`npm install`, then `node samples.mjs`). Its `avatars.mjs` packs
whole avatars, to try them out.

oxivrm-bevy is a workspace of its own, because Bevy takes minutes to build. `scripts/check-bevy.sh` tests it.

[Seed-san]: https://github.com/vrm-c/vrm-specification/tree/94e82dd346fa6cf0337c4421728640e5252dd38e/samples/Seed-san
[VRM1_Constraint_Twist_Sample]: https://github.com/vrm-c/vrm-specification/tree/94e82dd346fa6cf0337c4421728640e5252dd38e/samples/VRM1_Constraint_Twist_Sample
[small test files]: https://github.com/vrm-c/vrm-specification/tree/94e82dd346fa6cf0337c4421728640e5252dd38e/samples
[VRM Public License 1.0]: https://vrm.dev/licenses/1.0/
[sample animation]: https://github.com/pixiv/three-vrm/blob/d381848d37a6342b9e4b0c1dc94a91e0d0b95648/packages/three-vrm-animation/examples/models/test.vrma
[sample animation license]: https://github.com/pixiv/three-vrm/blob/d381848d37a6342b9e4b0c1dc94a91e0d0b95648/LICENSE
