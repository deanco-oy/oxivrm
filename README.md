# oxivrm

VRM avatars in Rust, for any engine. Loads VRM 0.x and 1.0 models and `.vrma` animations, and moves them:
humanoid pose, expressions, eye direction, constraints and spring bones.

Animations in other formats, such as FBX, become `.vrma` with [oxivrm-convert].
[oxivrm-doctor] checks, repairs and losslessly shrinks avatar files.

oxivrm does not draw anything itself. After each `update` you read the world matrices, morph weights and
material values and give them to your renderer. [oxivrm-wgpu] is a ready-made one.
In the [Bevy](https://bevy.org) game engine, use [oxivrm-bevy].
For web pages, [oxivrm-web] has a JavaScript interface to both.

> Version 0.1. It works, but names and functions can still change between versions. The [changelog] lists what changed.
>
> It was tested on a single graphics card so far, see [Where it was tried](#where-it-was-tried).

oxivrm is an independent project. It is not official, and not connected to the VRM Consortium.

## Start

See an avatar move. All you need is [Rust](https://rustup.rs) and a `.vrm` file:

```sh
git clone https://github.com/deanco-oy/oxivrm
cd oxivrm
cargo run --release -p oxivrm-wgpu --example viewer -- avatar.vrm dance.vrma    # the animation is optional
```

For web pages, follow the [beginner guide], or copy one of the [examples for pages]. The rest of this page is
about apps in Rust.

In an app of your own, add what you need to `Cargo.toml`:

```toml
oxivrm = { git = "https://github.com/deanco-oy/oxivrm", tag = "v0.1.0" }
oxivrm-wgpu = { git = "https://github.com/deanco-oy/oxivrm", tag = "v0.1.0" }   # only if it should draw them too
```

oxivrm is not on crates.io or npm yet. Whatever has its name there is not from this project. Leave `tag` out for the
newest code. [Take only what you need](#take-only-what-you-need) shows how to build less.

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

### Hair and clothes

```rust
let springs = &mut avatar.springs;
springs.gusts = 0.8;                             // the wind comes and goes
springs.stiffness_scale = 1.3;                   // a little stiffer, on every joint
springs.max_speed = 1.5;                         // stay calm while the avatar is dragged around
springs.max_fade_speed = 0.8;                    // swing more during quick fades (0.5 by default)
springs.push(hand, 0.15, Vec3::Z * 2.0);         // poke whatever is near
springs.obstacles = vec![Shape::Sphere { offset: hand, radius: 0.04, inside: false }];
if let Some((joint, _)) = springs.nearest_joint(&avatar.nodes, mouse) {
    springs.grab(joint, mouse);                  // until springs.release(joint)
}
```

Motion is nearly the same at every frame rate and avatar size. `avatar.settle_springs()` lets a new avatar appear
with its hair already hanging, and `JointSettings::pose` and `weight` mix in an animation.

To see why hair or clothes move the way they do, draw the springs, colliders and limits as lines. Whatever touches turns
red:

```rust
lines.clear();
PhysicsView::default().lines(&avatar.springs, &avatar.nodes, &mut lines); // from, to and color, in the world
```

### Animation

- Each layer plays one animation. Playing another there moves over smoothly from whatever is shown, even in the
  middle of an earlier transition. Loops that do not meet themselves are smoothed too.
- `Mask` limits an animation to parts of the body, and `Blend::Add` puts small movements such as breathing on top of
  any pose. `animator.events()` tells you when an animation loops or ends.
- `Animation::extras` holds what an app stored in the file, such as the times of events.
- Bones that the avatar lacks pass their movement on to the bones below them.

### Making animations

```rust
let mut nod = Animation::default();
nod.set_bone(Bone::Head, Curve::Smooth, [(0.0, Quat::IDENTITY), (0.3, down), (0.8, Quat::IDENTITY)]);
nod.set_expression(Preset::Happy, Curve::Smooth, [(0.0, 0.0), (0.4, 1.0), (0.8, 0.0)]);
std::fs::write("nod.vrma", nod.to_vrma())?;

let mut recorder = Recorder::default();
recorder.record(dt, &avatar);                            // after every avatar.update(dt)
let recording = recorder.finish();                       // an Animation like any other
```

A few smooth keys are enough for a gesture. `Recorder` takes what the avatar shows, whatever moved it, and the result
plays on every other avatar too. `set_hips` and `set_gaze` move the body and the eyes. Hair, clothes and walking through
the world with `Placement` are not recorded. Other programs that read `.vrma` can play the saved files.

### Feet and hands

```rust
avatar.limbs.feet = Some(Feet::default());              // no sliding, and a step when left behind
avatar.limbs.reach(Limb::RightHand, Goal::at(cup), 0.5);
avatar.limbs.reach(Limb::LeftHand, Goal::on(Limb::LeftHand, table, Vec3::Y, forward), 0.5);
avatar.limbs.follow(Limb::RightHand, Goal::at(cup));    // while the cup moves
avatar.limbs.release(Limb::RightHand, 0.5);
avatar.update_on(dt, |foot| Some(Ground { point: floor_under(foot), normal: Vec3::Y })); // stairs and slopes
```

These work on top of any animation, and fit themselves to the avatar's proportions and size. The back bends for what the
arms alone do not reach. For a chair, play a sitting animation, move the hips to the seat with `limbs.shift`, and set
`Feet::sink` to 0.

### Life without an animation

```rust
avatar.life = Some(Life::new(7));                        // breathing, weight shifts and small glances
avatar.expressions.blinking = Some(Blinking::new(7));    // give each avatar its own seed
```

It goes on top of any pose or animation, and the feet stay where they are. `Life` has a knob for each part, for how fast
the avatar breathes, and a `strength` that fades it all in and out.

### Face and gaze

```rust
avatar.expressions.fade(Preset::Happy, 1.0, 0.3);       // replaces what animations say ...
avatar.expressions.release(Preset::Happy, 0.3);         // ... until you hand it back
avatar.expressions.blinking = Some(Blinking::default());
avatar.expressions.mouth.follow(&cues, audio_position); // lip sync from timed mouth shapes
if let Some(look_at) = &mut avatar.look_at {
    look_at.follow = Some(Follow::default());           // eyes first, then the head
}
```

For face tracking, or for shapes that no expression uses, move the morphs yourself. You can also add expressions, which
work like those from the file:

```rust
for morph in avatar.expressions.morphs() { println!("{:?}", morph.name) }
avatar.expressions.set_morph("jawOpen", 0.4);           // replaces what expressions say, until you set `None`
avatar.expressions.add(Expression { name: "pout".into(), morphs, ..Expression::default() });
```

Many faces switch blinking off while they show. `expression.override_blink = Override::Partly(0.3)`, on what
`expressions.get_mut("angry")` returns, takes away only 30% of a blink instead.

For lip sync from sound, live or recorded, add [oxivrm-lipsync]. Blinking and head
turning are off until you switch them on.

If you draw the avatar, read the file once with `Gltf::from_vec`, give that to `Vrm::from_gltf` and to your renderer,
and drop it after uploading the meshes and images to the GPU.

Every avatar faces +Z, whatever its version. Problems in a file that can be worked around are listed in
`avatar.warnings` instead of failing the load.

### Rooms, and things to hold or wear

`Prop` loads any glTF model without an avatar. `prop.follow(&avatar, &mount)` keeps it in a hand, on the head or on any
other bone: `Mount::grip` and `Mount::on_head` fit themselves to each avatar, and `Mount::keep` picks something up from
where it is. `prop.animate(dt)` plays the animations in the file, such as an opening door.
[oxivrm-wgpu][oxivrm-wgpu rooms and props] draws props together with avatars.

### Clicks and touches

```rust
let body = Body::new(&gltf, &avatar);                            // once, before dropping the file
if let Some(hit) = body.hit(&avatar.nodes, eye, direction) {     // the ray through the mouse
    println!("{:?} at {}", hit.bone, hit.position);              // Some(Head) at [0.02, 1.41, 0.09]
}
```

`Body` follows the real meshes in the current pose, down to single strands of hair (`hit.node`), and takes 1 to 2 MB for
a typical avatar. In oxivrm-wgpu, `camera.ray(mouse, size)` gives the ray.

## Take only what you need

Each crate does one job, so leave out the ones you do not use:

| Crate | What it is for |
| --- | --- |
| `oxivrm` | loads and moves avatars; the others build on it |
| [oxivrm-wgpu] | draws them |
| [oxivrm-lipsync] | mouth shapes from sound |
| [oxivrm-convert] | animations in FBX, BVH, glTF and VMD |
| [oxivrm-web] | web pages |
| [oxivrm-bevy] | avatars in Bevy games; nothing else here needs Bevy |
| [oxivrm-doctor] | a tool that checks, repairs and shrinks files |

Within a crate, Cargo features are parts that you can switch off. A part that is off is not compiled at all. All but
`webgl` are on by default, so that everything works at first and you can remove parts once you know what your app
needs. This is the smallest app that shows and animates avatars, on Vulkan:

```toml
[dependencies.oxivrm]
git = "https://github.com/deanco-oy/oxivrm"
tag = "v0.1.0"
default-features = false

[dependencies.oxivrm-wgpu]
git = "https://github.com/deanco-oy/oxivrm"
tag = "v0.1.0"
default-features = false
features = ["vulkan"]
```

| Feature | Crate | Adds | Program | Web page |
| --- | --- | --- | --- | --- |
| `limbs` | oxivrm | planted feet, reaching hands, and life without an animation | 60 KB | 15 KB |
| `astc` | oxivrm-wgpu | compressed textures on phones and tablets, which take a quarter of the memory there | 38 KB | 3 KB |
| `crowds` | oxivrm-wgpu | simpler meshes for distant avatars (`Loader::for_crowds`) | 65 KB | 15 KB |
| `pack` | oxivrm-wgpu | cutting unused parts out of textures (`Loader::pack_textures`) | 77 KB | 15 KB |
| `jpeg` | oxivrm-wgpu | JPEG images in avatars | 485 KB | not needed |
| `webp` | oxivrm-wgpu | WebP images in avatars, which are rare | 235 KB | not needed |
| `vulkan`, `dx12`, `metal`, `gles` | oxivrm-wgpu | the graphics systems of Linux, Windows, macOS and older computers | `gles`: 538 KB | |
| `webgpu` | oxivrm-wgpu | web pages | | |
| `webgl` | oxivrm-wgpu | browsers without WebGPU, see [oxivrm-wgpu] | | a file of its own |

The sizes are for a small test app on Linux, which takes 5.4 MB with only `vulkan` and 6.8 MB with everything, and for
the compressed download of a page, which takes 400 KB with nothing switched on. Browsers read JPEG and
WebP images themselves. More than half of the desktop size is wgpu.

- Keep at least one graphics system for each platform you build for. On Windows, `dx12` alone is enough for
  Windows 10 and newer.
- Without `jpeg` or `webp`, such images are left out of the picture, and `Avatar::warnings` says so. Switch these off
  only if you know which avatars your app shows. Leaving out anything else never changes how the rest looks.
- Cargo switches a feature on if any crate in your program asks for it, so check your other dependencies too.
- Everything else has no switch because it would save next to nothing. Rust leaves out functions that you never call,
  such as `Body`, `Prop` and `Recorder`, and the renderer prepares for rooms and props only once you draw the first one.

## Where it was tried

| | Tested | Not tested |
| --- | --- | --- |
| Graphics cards | one: NVIDIA GeForce RTX 2080 | **AMD, Intel**, Apple, Qualcomm, Arm and all others |
| Systems | Windows 11; Linux only with a software renderer | Linux with a graphics card, macOS, Android, iOS |
| Graphics systems | DirectX 12, Vulkan | Metal |
| Browsers | Chrome and Edge, with WebGPU and with WebGL 2; Firefox only on Linux, with a software renderer | Safari, everything on phones and tablets |

oxivrm is written to work in the untested places too, but nobody has checked. Reports are welcome, also when all is
well: name the graphics card, the system and its version.

## Tests

```sh
scripts/fetch-avatars.sh   # sample avatars, which have licenses of their own and are not in this repository
cargo test
```

Without the avatars, or without a GPU or a software renderer such as Mesa's llvmpipe, the tests that need them fail
and say so. `SKIP_MISSING=1 cargo test` skips those instead. They then count as passed without checking anything, so
don't use it to find out whether oxivrm works. One test of compressed textures needs a GPU of a phone, and is always
skipped elsewhere.

`tests/parity.rs` compares oxivrm with
recordings of another VRM implementation. In the recordings, four things are corrected that oxivrm does differently on
purpose:

- Spring bones keep their length while the avatar moves.
- Eyes aim from where the head is now, not from where it was in the frame before.
- Eyes that are bones use the limits for up and down the right way around.
- The gravity direction of VRM 0.x spring bones is converted from the left-handed axes of that format, as its
  official importer does.

oxivrm-bevy is a workspace of its own, because Bevy takes minutes to build. `scripts/check-bevy.sh` tests it.

The behavior follows the [VRM specification](https://github.com/vrm-c/vrm-specification).

## License

Licensed under either of [Apache License, Version 2.0] or [MIT license], at your option.
Some parts are adapted from other projects, whose licenses are in the notices of
[oxivrm] and [oxivrm-wgpu][oxivrm-wgpu notices].

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in oxivrm by you, as
defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

[changelog]: https://github.com/deanco-oy/oxivrm/blob/main/CHANGELOG.md
[oxivrm-convert]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-convert/README.md
[oxivrm-doctor]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-doctor/README.md
[oxivrm-wgpu]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/README.md
[oxivrm-bevy]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-bevy/README.md
[oxivrm-web]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-web/README.md
[oxivrm-lipsync]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-lipsync/README.md
[oxivrm-wgpu rooms and props]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/README.md#rooms-and-props
[Apache License, Version 2.0]: https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-APACHE
[MIT license]: https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-MIT
[oxivrm]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm/THIRD-PARTY-NOTICES.md
[oxivrm-wgpu notices]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/THIRD-PARTY-NOTICES.md
[beginner guide]: https://github.com/deanco-oy/oxivrm/blob/main/guides/getting-started.md
[examples for pages]: https://github.com/deanco-oy/oxivrm/tree/main/crates/oxivrm-web/examples
