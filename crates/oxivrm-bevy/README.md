# oxivrm-bevy

VRM avatars in the [Bevy](https://bevy.org) game engine, for any VRM 0.x or 1.0 file: toon shading, outlines,
expressions, gaze, swinging hair and clothes, and animations.

```rust
App::new().add_plugins((DefaultPlugins, AvatarPlugin::default()));

commands.spawn((
    Avatar(assets.load("avatar.vrm")),
    Motion(assets.load("dance.vrma")),              // repeats; also .fbx, .bvh and .vmd
    Transform::from_xyz(1.0, 0.0, 0.0),
));

fn smile(mut avatars: Query<&mut Vrm, Added<Vrm>>) {   // there as soon as the file is loaded
    for mut vrm in &mut avatars {
        vrm.expressions.set(Preset::Happy, 0.7);
        vrm.life = Some(Life::new(7));                 // breathing and small movements
    }
}
```

`Vrm` and `Animator` hold the types of [oxivrm], so everything in its guide works here too.

| oxivrm-bevy | Bevy | wgpu |
| --- | --- | --- |
| 0.1, 0.2, 0.3 | 0.20 | 30 |

```sh
cargo add oxivrm-bevy
```

## How it draws

Avatars are drawn by [oxivrm's own renderer], right after Bevy's solid objects, into the same
picture and the same depth:

- Objects and avatars hide each other at every pixel, with smooth edges. Glass in front of an avatar tints it.
- Avatars cast shadows from the sun, point lights and spot lights. Bevy's objects shade avatars from the sun.
- Bevy's lights light the avatars: the brightest directional light, the four strongest others, and the ambient light.
- Several cameras, split screens, render layers, `Visibility`, cameras without perspective, and every `Msaa` setting
  work.
- Bloom works on glowing parts and rim light.

## Colors

Avatars look best as their artists painted them, but tone curves make them greyer, and Bevy uses one by default. Switch
it off with `Tonemapping::Linear` on the camera. If your world needs the curve, raise `AvatarLook::brightness` and
`brightest` to make up for a part of it.

`AvatarLook` is a resource with everything about the look. You can change it at any time:

```rust
look.style.body_shadow = Some(BodyShadow::default());       // for avatars that look flat
look.light = LightSource::Fixed(Lighting::SUNSET);          // ignore the lights of the world
```

## Good to know

- **Tested** on one graphics card, an NVIDIA GeForce RTX 2080 with Windows 11, with Vulkan and DirectX 12, and on Linux
  with a software renderer. Versions 0.2 and 0.3 ran only on Linux so far. **Not tested:** AMD, Intel and all other
  graphics cards, macOS and phones.
- Avatars face +Z, while Bevy calls -Z forward.
- `Held { by: avatar, mount }` keeps an entity and its children in a hand, on the head or on another bone.
- `FirstPerson(avatar)` on a camera leaves out that avatar's head, but only there. With
  `Held { by: avatar, mount: FirstPerson::eyes(&vrm)? }`, the camera moves with the head.
- Metal and leather look flat without something to reflect. `AvatarLook::surroundings` gives them a photo studio or a
  panorama.
- After moving an avatar far in one jump, call `vrm.reset_springs()`, or its hair whips around.
- With `SelfDriven` your own system moves the avatar, for example with `vrm.update_on` for feet on stairs.
- `AvatarPlugin { crowds: true, .. }` makes many avatars cheaper: distant ones get simpler meshes and move less often.
- Avatars from the same file share meshes and textures, and memory is freed when the last handle to the file is gone.
- Each cascade of a sun takes time for shadows. For one avatar or a small group they are copied, which costs little.
  In small worlds, a `CascadeShadowConfig` with one or two cascades and a short distance is faster and sharper.
- A see-through window that is black with DirectX 12 needs the environment variable
  `WGPU_DX12_PRESENTATION_SYSTEM=Visual`, set before the app starts, because Bevy makes the instance of wgpu itself.
  Vulkan, which wgpu prefers on Windows, is not affected.
- If a Bevy 0.20 app on Windows sometimes stands still until the next input, with or without avatars, try
  `UpdateMode::reactive(Duration::from_millis(1))` as `focused_mode` in `WinitSettings`. Bevy's default there,
  `UpdateMode::Continuous`, draws a frame only after a message that the last frame asked for, so a lost one would stop
  it. The other mode also has a timer, and is as fast.
- A minimized window waits for no screen, so with either of these modes Bevy may run as fast as it can and keep several
  processor cores busy. The example shows how to update less often then.
- wgpu reserves GPU memory in large blocks. [The example] shows how to choose small ones, which
  saves a lot in small apps.
- With Bevy's `RenderDiagnosticsPlugin`, `oxivrm_avatars` and `oxivrm_pose_and_shadows` show what avatars cost.

Not supported yet: fog on avatars, shadows of objects from point and spot lights on avatars, motion vectors (so
`TemporalAntiAliasing` and motion blur smear moving avatars), ambient occlusion on avatars, light from environment maps,
and web pages. For web pages without Bevy there is [oxivrm-web].

## Take only what you need

Nothing else in this repository needs Bevy, and Bevy itself comes with only the parts that this crate uses. These
features are on by default, except for `draco`, `ktx2` and `meshopt`, and a part that is off is not compiled:

| Feature | Adds |
| --- | --- |
| `astc` | compressed textures on phones and tablets, which desktop GPUs do not need |
| `convert` | FBX, BVH and VMD animations, besides VRMA |
| `crowds` | simpler meshes and fewer updates for distant avatars |
| `limbs` | planted feet, reaching hands, and life without an animation |
| `jpeg`, `webp` | these image formats in avatars |
| `draco`, `meshopt` | meshes packed this way |
| `ktx2` | KTX2 images in avatars |

## Try it

```sh
cd crates/oxivrm-bevy
cargo run --release --example avatar -- avatar.vrm dance.vrma
cargo run --release --example avatar -- avatar.vrm times              # how long frames take
```

The options and keys are listed at the top of [avatar.rs].

`scripts/check-bevy.sh` runs the tests, which draw pictures with a real Bevy app without a window.

The `renderer` folder builds the source of oxivrm-wgpu for the wgpu version that Bevy uses. It can go once both use the
same one.

## License

Like all of oxivrm: [Apache 2.0] or [MIT], at your option. The notices of [oxivrm][oxivrm notices] and [the renderer]
apply here too. Ship both with your program.

[oxivrm]: https://github.com/deanco-oy/oxivrm/blob/main/README.md
[oxivrm's own renderer]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/README.md
[The example]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-bevy/examples/avatar.rs
[oxivrm-web]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-web/README.md
[avatar.rs]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-bevy/examples/avatar.rs
[Apache 2.0]: https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-APACHE
[MIT]: https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-MIT
[oxivrm notices]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm/THIRD-PARTY-NOTICES.md
[the renderer]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-bevy/renderer/THIRD-PARTY-NOTICES.md
