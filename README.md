<p align="center">
  <img src="https://raw.githubusercontent.com/deanco-oy/oxivrm/main/media/banner.webp" width="100%" alt="oxivrm: VRM avatars in Rust, for any engine. One avatar in four kinds of light: night, neon, sunset and day.">
</p>

<p align="center">
  <a href="https://github.com/deanco-oy/oxivrm/actions/workflows/tests.yml"><img src="https://github.com/deanco-oy/oxivrm/actions/workflows/tests.yml/badge.svg?branch=main" alt="Tests"></a>
  <a href="https://crates.io/crates/oxivrm"><img src="https://img.shields.io/crates/v/oxivrm?color=ff7a45" alt="Version on crates.io"></a>
  <a href="https://www.npmjs.com/package/oxivrm"><img src="https://img.shields.io/npm/v/oxivrm?color=ff7a45" alt="Version on npm"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-4a5a9a" alt="License: MIT or Apache 2.0"></a>
</p>

<p align="center">
  <a href="#start">Start</a> ·
  <a href="https://github.com/deanco-oy/oxivrm/blob/main/guides/rust.md">Rust guide</a> ·
  <a href="https://github.com/deanco-oy/oxivrm/blob/main/guides/getting-started.md">Web pages</a> ·
  <a href="https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-bevy/README.md">Bevy</a> ·
  <a href="#where-it-was-tried">Where it was tried</a> ·
  <a href="https://github.com/deanco-oy/oxivrm/blob/main/CHANGELOG.md">Changelog</a>
</p>

oxivrm loads VRM 0.x and 1.0 avatars and `.vrma` animations, and brings them to life: pose, expressions, eyes, hair and
clothes. Draw them with your own renderer, or with the one that comes along. It runs in desktop apps, in [Bevy] games
and on web pages.

<table>
  <tr>
    <td width="33%" valign="top">
      <img src="https://raw.githubusercontent.com/deanco-oy/oxivrm/main/media/moods.webp" width="100%" alt="An avatar with long purple hair smiles and blinks while the light changes from day to sunset, neon and night">
      <b>Light that sets a mood</b><br>Toon shading, soft faces, rim light and glow. Day, sunset, neon and night fade into each other.
    </td>
    <td width="33%" valign="top">
      <img src="https://raw.githubusercontent.com/deanco-oy/oxivrm/main/media/physics.webp" width="100%" alt="The same avatar turns. Lines show the springs in her hair and the shapes they bump into, which light up red when touched">
      <b>Hair and clothes that swing</b><br>Wind, pokes and grabs. Draw the springs as lines to see why they move the way they do.
    </td>
    <td width="33%" valign="top">
      <img src="https://raw.githubusercontent.com/deanco-oy/oxivrm/main/media/reach.webp" width="100%" alt="She stands with one foot on a step and follows a moving ball with her hand, eyes and head">
      <b>Hands and feet that reach</b><br>Hands follow a target, feet stay planted on stairs and slopes, and eyes lead the head.
    </td>
  </tr>
  <tr>
    <td width="33%" valign="top">
      <img src="https://raw.githubusercontent.com/deanco-oy/oxivrm/main/media/room.webp" width="100%" alt="She stands in a bedroom in front of a desk and holds a mug">
      <b>Rooms and things to hold</b><br>Any glTF model can be a room, a hat or a mug. Lamps cast shadows.
    </td>
    <td width="33%" valign="top">
      <img src="https://raw.githubusercontent.com/deanco-oy/oxivrm/main/media/crowd.webp" width="100%" alt="A hundred of her in rows at sunset">
      <b>Crowds</b><br>A hundred avatars in one picture. Those far away can use simpler meshes.
    </td>
    <td width="33%" valign="top">
      <b>And also</b><br>
      Animations that blend<br>
      Faces, blinking and gaze<br>
      Lip sync from sound<br>
      Breathing and glances<br>
      Clicks and touches<br>
      FBX, BVH and VMD import<br>
      A file checker<br><br>
      <a href="https://github.com/deanco-oy/oxivrm/blob/main/guides/rust.md">See how each one works</a>
    </td>
  </tr>
</table>

Everything above was drawn by oxivrm itself. The avatar is ours, and [the code's license doesn't cover her](#license).

> Version 0.3. It works, but names and functions can still change between versions. The [changelog] lists what changed.
> It was tested on a single graphics card so far, see [Where it was tried](#where-it-was-tried).

## Light on memory

The same page with the same large avatar, once with another VRM engine and once with oxivrm:

| | Another VRM engine | oxivrm |
| --- | --- | --- |
| Graphics memory, no room | 612 MB | **279 MB** (54% less) |
| Graphics memory, with a room | 874 MB | **541 MB** (38% less) |
| RAM, no room | 1,591 MB | **656 MB** (59% less) |
| RAM, with a room | 2,173 MB | **1,344 MB** (38% less) |

The avatar plays an animation in all of them. Talking hardly changes these numbers.

<details>
<summary>All results, also where oxivrm is not better</summary>

Each pair shows the other engine first, then oxivrm:

| | No room | No room, talking | With a room | With a room, talking |
| --- | --- | --- | --- | --- |
| Graphics memory, MB | 612 / **279** | 612 / **279** | 874 / **541** | 874 / **541** |
| RAM, MB | 1,591 / **656** | 1,590 / **664** | 2,173 / **1,344** | 2,170 / **1,341** |
| Processor, % of one core | **20** / 24 | **20** / 25 | **22** / 26 | **22** / 27 |
| Seconds until the avatar shows | **1.1** / 1.3 | **1.1** / 1.3 | **1.9** / 2.2 | **1.9** / 2.2 |
| Frames per second | 60 / 60 | 60 / 60 | 60 / 60 | 60 / 60 |

How this was measured:

- On one PC with Windows 11 and an NVIDIA GeForce RTX 2080, in Edge with WebGL 2, on 28 December 2026, a day before
  version 0.1.0. The numbers are for the whole browser with that one page open, as the middle of three runs. In an
  earlier test, the browser with the empty page took 118 MB of graphics memory and 333 MB of RAM.
- The avatar has 370,000 vertices. Both drew it at the same size with shadows and the same animation. The other engine ran
  in its newest version, with its own helpers for saving memory. Smaller avatars save fewer megabytes.
- The room takes the same memory in both, so the saving in megabytes stays, and the percentage gets smaller.
- oxivrm used its normal settings, medium quality. That compresses the avatar's textures, which slightly changes colors
  in tiny details.
- A second test counted only what the avatar itself takes, on a computer without a graphics card. 80 avatars with files
  over 8 MB took 25 MB each with oxivrm and 94 MB with the other engine (medians). At high quality oxivrm doesn't
  compress, and took 92 MB, about the same.

The power of the graphics card was measured with version 0.1.0 in a desktop app on the same PC:

| | No room | No room, talking | With a room | With a room, talking |
| --- | --- | --- | --- | --- |
| Watts | 26.3 / 26.1 | 26.6 / 26.5 | 28.6 / 26.9 | 33.2 / 27.4 |

Don't expect the same elsewhere: on the test page, both took the same power while the avatar stood still, and in some runs
oxivrm took a few watts more while it talked.

Only one other engine was measured, so all this says nothing about the rest.

</details>

## Start

See an avatar move. All you need is [Rust](https://rustup.rs) and a `.vrm` file:

```sh
git clone https://github.com/deanco-oy/oxivrm
cd oxivrm
cargo run --release -p oxivrm-wgpu --example viewer -- avatar.vrm dance.vrma    # the animation is optional
```

For web pages, follow the [beginner guide], or copy one of the [examples for pages]. The rest of this page is
about apps in Rust.

In an app of your own, add what you need:

```sh
cargo add oxivrm
cargo add oxivrm-wgpu      # only if it should draw the avatars too
```

For code that is not released yet, write `{ git = "https://github.com/deanco-oy/oxivrm", branch = "next" }` in
`Cargo.toml` in place of the version. [Take only what you need](#take-only-what-you-need) shows how to build less.

Then load an avatar and move it:

```rust
use std::sync::Arc;
use oxivrm::{Animation, Animator, Mask, Play, Preset, Repeat, Vrm, glam::Vec3};

let mut avatar = Vrm::from_slice(&std::fs::read("avatar.vrm")?)?;
let idle = Arc::new(Animation::from_slice(&std::fs::read("idle.vrma")?)?);
let wave = Arc::new(Animation::from_slice(&std::fs::read("wave.vrma")?)?);

let mut animator = Animator::new();
animator.play(0, idle, Play::default());
animator.play(1, wave, Play { repeat: Repeat::Once, mask: Mask::RIGHT_ARM, ..Play::default() });

avatar.expressions.set(Preset::Happy, 0.7);
avatar.look_at_point(Vec3::new(0.0, 1.5, 2.0));
avatar.springs.wind = Vec3::X * 0.2;

// Every frame:
animator.update(dt, &mut avatar);
avatar.update(dt);
for node in avatar.nodes.iter().filter(|n| n.mesh.is_some()) {
    draw(node.mesh, node.world());
}
```

The [Rust guide] goes on from here: hair and clothes, animations, hands and feet, faces, rooms, and clicks.

## Which part do I need?

Each crate does one job, so leave out the ones you do not use. All of them build on the first.

| Crate | What it is for |
| --- | --- |
| `oxivrm` | loads and moves avatars, and draws nothing itself: after each `update` you read matrices, morph weights and material values |
| [oxivrm-wgpu] | draws them |
| [oxivrm-lipsync] | mouth shapes from sound |
| [oxivrm-convert] | animations in FBX, BVH, glTF and VMD, and avatars in Unity packages |
| [oxivrm-web] | web pages |
| [oxivrm-bevy] | avatars in Bevy games; nothing else here needs Bevy |
| [oxivrm-doctor] | a tool that checks, repairs and shrinks files |

## Take only what you need

Within a crate, Cargo features are parts that you can switch off. A part that is off is not compiled at all. All but
`draco`, `meshopt`, `ktx2`, `shaders` and `webgl` are on by default, so that nearly everything works at first and you can
remove parts once you know what your app needs. This is the smallest app that shows and animates avatars, on Vulkan:

```toml
[dependencies]
oxivrm = { version = "0.3", default-features = false }
oxivrm-wgpu = { version = "0.3", default-features = false, features = ["vulkan"] }
```

<details>
<summary><b>All features and what they add to the size</b></summary>

| Feature | Crate | Adds | Program | Web page |
| --- | --- | --- | --- | --- |
| `limbs` | oxivrm | planted feet, reaching hands, and life without an animation | 60 KB | 15 KB |
| `astc` | oxivrm-wgpu | compressed textures on phones and tablets, which take a quarter of the memory there | 38 KB | 3 KB |
| `crowds` | oxivrm-wgpu | simpler meshes for distant avatars (`Loader::for_crowds`) | 65 KB | 15 KB |
| `pack` | oxivrm-wgpu | cutting unused parts out of textures (`Loader::pack_textures`) | 77 KB | 15 KB |
| `shaders` | oxivrm-wgpu | [shaders of your own](crates/oxivrm-web/SHADERS.md) for materials. Off by default in Rust | 49 KB | 20 KB |
| `jpeg` | oxivrm-wgpu | JPEG images in avatars | 485 KB | not needed |
| `webp` | oxivrm-wgpu | WebP images in avatars, which are rare | 235 KB | not needed |
| `draco`, `meshopt` | oxivrm | meshes packed with Draco or meshopt, which are rare in avatars; off by default | 312 KB, 43 KB | a file of its own |
| `ktx2` | oxivrm-wgpu | KTX2 images in avatars, which are rare; off by default | 1.3 MB | a file of its own |
| `vulkan`, `dx12`, `metal`, `gles` | oxivrm-wgpu | the graphics systems of Linux, Windows, macOS and older computers | `gles`: 538 KB | |
| `webgpu` | oxivrm-wgpu | web pages | | |
| `webgl` | oxivrm-wgpu | browsers without WebGPU, see [oxivrm-wgpu] | | a file of its own |

The sizes are for a small test app on Linux, which takes 5.4 MB with only `vulkan` and 6.8 MB with everything, and for
the compressed download of a page, which takes 430 KB with nothing switched on. Browsers read JPEG and
WebP images themselves. More than half of the desktop size is wgpu.

- Keep at least one graphics system for each platform you build for. On Windows, `dx12` alone is enough for
  Windows 10 and newer.
- Without `jpeg`, `webp` or `ktx2`, such images are left out of the picture, and `Avatar::warnings` says so. Switch these off
  only if you know which avatars your app shows. Leaving out anything else never changes how the rest looks.
- Packing images as KTX2 loses quality, before oxivrm gets them. With low settings (ETC1S), faces can get blotches.
  Higher ones (UASTC) kept a test avatar clean, in a larger file.
- Without `draco` or `meshopt`, files packed that way do not load, and the error names the missing feature. `draco`
  needs Rust 1.88. Web pages need no switch: they download what unpacks these files, and KTX2 images, only when they
  meet one.
- Cargo switches a feature on if any crate in your program asks for it, so check your other dependencies too.
- Everything else has no switch because it would save next to nothing. Rust leaves out functions that you never call,
  such as `Body`, `Prop` and `Recorder`, and the renderer prepares for rooms and props only once you draw the first one.

</details>

## Where it was tried

| | Tested | Not tested |
| --- | --- | --- |
| Graphics cards | NVIDIA GeForce RTX 2080, and that of one iPhone in a short test | **AMD, Intel**, Qualcomm, Arm, Apple in Macs and all others |
| Systems | Windows 11, but versions 0.2 and 0.3 there only in Edge; Linux only with a software renderer; iOS on one iPhone, only in web pages | Linux with a graphics card, macOS, Android |
| Graphics systems | DirectX 12, Vulkan | Metal, except through the browser of that iPhone |
| Browsers | Chrome and Edge, with WebGPU and with WebGL 2; Firefox only on Linux, with a software renderer; Safari 27 on that iPhone, with WebGPU | Safari on Macs and with WebGL 2, everything on Android and tablets |

oxivrm is written to work in the untested places too, but nobody has checked. Reports are welcome, also when all is
well: name the graphics card, the system and its version.

## Tests

Want to change oxivrm itself? [CONTRIBUTING.md] shows how to run the tests. Apps that use oxivrm don't need them.

The behavior follows the [VRM specification](https://github.com/vrm-c/vrm-specification).

## License

**The code** is under the [MIT license] or the [Apache License, Version 2.0], whichever you prefer. You can use it in free
and in paid apps. Ship the notices of [oxivrm] and [oxivrm-wgpu][oxivrm-wgpu notices] with your program, as some parts
are adapted from other projects.

**The avatar in the pictures** is not under these licenses. She is an original character, her
maker keeps the rights to her, and her file is not in this repository. You may show the pictures unchanged when you
write about oxivrm. Please don't use her for anything else.

**Your own avatars** have licenses of their own too. Check them before you show or share one. Free ones to start with are
in the [samples of the VRM specification].

**The logo** can be used to refer to oxivrm. Its letters are set in Outfit, under the SIL Open Font License 1.1.

oxivrm is an independent project. It is not official, and not connected to the VRM Consortium.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in oxivrm by you, as
defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

[changelog]: https://github.com/deanco-oy/oxivrm/blob/main/CHANGELOG.md
[oxivrm-convert]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-convert/README.md
[oxivrm-doctor]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-doctor/README.md
[oxivrm-wgpu]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/README.md
[oxivrm-bevy]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-bevy/README.md
[oxivrm-web]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-web/README.md
[oxivrm-lipsync]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-lipsync/README.md
[Apache License, Version 2.0]: https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-APACHE
[MIT license]: https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-MIT
[oxivrm]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm/THIRD-PARTY-NOTICES.md
[oxivrm-wgpu notices]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/THIRD-PARTY-NOTICES.md
[beginner guide]: https://github.com/deanco-oy/oxivrm/blob/main/guides/getting-started.md
[examples for pages]: https://github.com/deanco-oy/oxivrm/tree/main/crates/oxivrm-web/examples
[Bevy]: https://bevy.org
[Rust guide]: https://github.com/deanco-oy/oxivrm/blob/main/guides/rust.md
[samples of the VRM specification]: https://github.com/vrm-c/vrm-specification/tree/master/samples
[CONTRIBUTING.md]: https://github.com/deanco-oy/oxivrm/blob/main/CONTRIBUTING.md
