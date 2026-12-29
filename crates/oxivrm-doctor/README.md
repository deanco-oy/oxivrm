# oxivrm-doctor

Checks, repairs and shrinks VRM avatar files, of VRM 0.x and 1.0, for any app.

```sh
cargo install --git https://github.com/deanco-oy/oxivrm --tag v0.1.0 oxivrm-doctor    # not on crates.io yet

oxivrm-doctor avatar.vrm            # says what is wrong, and changes nothing
oxivrm-doctor repair avatar.vrm     # writes avatar.repaired.vrm
oxivrm-doctor shrink avatar.vrm     # repairs, and writes avatar.small.vrm
```

Your own file is never changed or replaced. Title, authors, license and the portrait stay as they are.

Or in an app or a script:

```rust
let report = oxivrm_doctor::check(&file)?;                    // report.findings, report.facts
let (fixed, report) = oxivrm_doctor::repair(&file)?;
let small = oxivrm_doctor::shrink(&file, &Default::default())?;
```

## Shrinking without loss

By default the avatar looks and moves exactly as before. The doctor

- stores PNG images better, and images of a single color in 4 by 4 pixels,
- stores equal images and equal mesh data once, and removes images that nothing uses,
- stores face and body shapes as the few vertices that they move, and indices in as few bits as they need.

It then reads the new file and compares every mesh, image and setting with the original. If anything differed, it would
refuse to write the file. The results are plain glTF, without extensions that programs would have to support.

These choices do change the picture, and are off until you ask for them:

| Choice | What it costs | What it saves |
| --- | --- | --- |
| `--max-image-size 2048` | fine detail gets softer | file size and video memory |
| `--jpeg-quality 90` | slight noise in color images without transparency | file size only |

## What it finds

| Part | Problems that it repairs |
| --- | --- |
| File | wrong length, byte order mark, text that is not UTF-8, NaN, empty values, `3.0` for `3`, unlisted extensions |
| References | bones, meshes, textures, shapes, materials, obstacles and constraints that do not exist |
| Bones | listed twice, thumbs named as in the VRM 1.0 beta, a missing required bone if only one node can be meant |
| Images | unreadable ones, wrong file types |
| Meshes | NaN, vertices that do not exist, bone weights that do not add up to 1, wrong sizes |
| Springs | without bones, doubled, numbers written as text |

Some things it only reports, because they take a person: a file that is cut off, a missing license, a pose with hanging
arms, missing bones, or faces that cannot blink or talk.

Exit codes: 0 if no errors are left, 1 if some are, 2 for a wrong command.

## Limits

- Meshes packed with Draco or meshopt, and images in KTX2, are not supported.
- A file with an extension that the doctor does not know shrinks less, as nothing in it may move.
- JPEG images stay as they are, unless they are made smaller with `--max-image-size`.
- Images behind an extension, such as WebP, always stay as they are, as their format must not change.

## License

Like all of oxivrm: [Apache 2.0](https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-APACHE) or [MIT](https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-MIT), at your option. It never changes the license, authors or title of an avatar.
