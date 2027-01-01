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
cargo install oxivrm-convert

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

## Avatars in Unity packages

A `.unitypackage` with an avatar becomes a `.vrm` file, without Unity:

```sh
oxivrm-convert Somebody.unitypackage                      # writes Somebody.vrm, if there is none yet
oxivrm-convert --list Somebody.unitypackage               # shows which avatars are in it
oxivrm-convert --avatar 2 --author Me Somebody.unitypackage
```

An app can open one directly, as the result is the content of a VRM file:

```rust
let package = UnityPackage::open(&std::fs::read("Somebody.unitypackage")?)?;
let avatar = package.convert(0, &AvatarOptions::default())?;
let vrm = Vrm::from_gltf(&Gltf::from_slice(&avatar.vrm)?)?;
```

**Only convert avatars whose terms allow it.** Many shops allow changes for your own use and forbid passing the avatar
on, also as VRM. Notes in the result name the files that may have the terms. The VRM file itself says that only its
author may use it, until you write the real terms into it with a VRM editor.

| In the package | In the VRM |
| --- | --- |
| Skeleton set up as humanoid | bones, in a T-pose, facing the viewer |
| Meshes and face shapes | the same. Shapes that no expression uses are left out, unless `--all-shapes` is on |
| Mouth shapes and eyelids of the avatar's settings | `aa`, `ih`, `ou`, `ee`, `oh` and `blink` |
| Faces for hand gestures | expressions with the names of the animations, and moods such as `happy` if the name says so |
| Common toon shaders | MToon: colors, shade, outlines, rim light, glow, matcap, normal maps, transparency |
| The two common scripts for swinging hair and clothes | spring bones and colliders, with numbers that move alike |

What does not work, or only comes close:

- Files that games have built, such as `.vrca`, are not opened, and neither is anything encrypted.
- Models have to be FBX files, and scenes and prefabs saved as text, as they usually are.
- Special effects of shaders, menus, sounds, particles, clothes to switch and other scripts are left out. Hidden parts
  stay hidden.
- It was tried with three real avatars from two packages. Neither the most common toon shader nor the older of the two
  scripts for swinging hair was among them: their settings were only tested with made-up files. Reports are welcome.
- Packages that expect another one, such as an outfit without its avatar, or shaders with pictures of their own, lack what
  is there. A note says so.

Without the feature `avatars`, which is on by default, none of this is built.

## License

Like all of oxivrm: [Apache 2.0](https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-APACHE) or [MIT](https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-MIT), at your option.
