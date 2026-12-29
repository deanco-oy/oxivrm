# oxivrm-convert

Turns animations made for other characters into `.vrma`, which plays on every VRM avatar, whatever its size.

| Format | Where it comes from |
| --- | --- |
| FBX 7 (2011 and newer), binary and text | animation libraries, game engine packs, 3D modeling programs |
| BVH | motion capture libraries and suits |
| glTF and GLB | 3D modeling programs, free character packs |
| VMD | dances and lip sync |

From the command line:

```sh
cargo install --git https://github.com/deanco-oy/oxivrm --tag v0.1.0 oxivrm-convert    # not on crates.io yet

oxivrm-convert Walking.fbx dance.bvh     # writes Walking.vrma and dance.vrma
oxivrm-convert --in-place Walking.fbx    # keeps the walk on the spot
```

Or in an app:

```rust
let motions = oxivrm_convert::convert(&std::fs::read("Walking.fbx")?)?;
animator.play(0, Arc::new(motions[0].animation()?), Play::default());
```

The result is an ordinary VRM animation, so other programs that support VRM can play it too.

## How it fits every avatar

- Bones are found by name and by how they hang together. The common naming styles of animation libraries, game
  engines, modeling programs and motion capture are known, such as `LeftForeArm`, `lowerarm_l`, `Bip01 L Forearm` and
  `left_elbow`. Name others in `Converter::bones`.
- Characters rest in T-poses, A-poses or with hanging arms. Arms and legs are straightened first, so none of this
  shows in the result.
- Steps are measured against leg length, so small avatars take small steps and feet stay on the floor.
- The legs of VMD motions, which only say where the feet are, are bent to match.
- Units, facing and the up axis are worked out from the file.

## Limits

- Faces come only from VMD files: mouth shapes, blinks and simple moods. Eye movement is left to the app.
- VMD files do not say which model they were made for, so the proportions of an average person are assumed.
- Hands do not reach around bodies of another shape. A clap may miss a little on an avatar with short arms.
- Some BVH files store no usable rest pose. One is made up from the animation, with a warning, and the arms may be
  twisted a little differently.
- FBX files with several animation layers use the first one.

Animations have licenses of their own, also after converting them. Read the terms before you ship one or pass it
on.

## License

Like all of oxivrm: [Apache 2.0](https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-APACHE) or [MIT](https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-MIT), at your option.
