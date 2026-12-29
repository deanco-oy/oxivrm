# oxivrm in Rust

What you can do once an avatar moves. The [first steps](../README.md#start) are in the readme, and the snippets go on from
the code there.

## Hair and clothes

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

## Animation

- Each layer plays one animation. Playing another there moves over smoothly from whatever is shown, even in the
  middle of an earlier transition. Loops that do not meet themselves are smoothed too.
- `Mask` limits an animation to parts of the body, and `Blend::Add` puts small movements such as breathing on top of
  any pose. `animator.events()` tells you when an animation loops or ends.
- `Animation::extras` holds what an app stored in the file, such as the times of events.
- Bones that the avatar lacks pass their movement on to the bones below them.

## Making animations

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

## Feet and hands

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

## Life without an animation

```rust
avatar.life = Some(Life::new(7));                        // breathing, weight shifts and small glances
avatar.expressions.blinking = Some(Blinking::new(7));    // give each avatar its own seed
```

It goes on top of any pose or animation, and the feet stay where they are. `Life` has a knob for each part, for how fast
the avatar breathes, and a `strength` that fades it all in and out.

## Face and gaze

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

## Rooms, and things to hold or wear

`Prop` loads any glTF model without an avatar. `prop.follow(&avatar, &mount)` keeps it in a hand, on the head or on any
other bone: `Mount::grip` and `Mount::on_head` fit themselves to each avatar, and `Mount::keep` picks something up from
where it is. `prop.animate(dt)` plays the animations in the file, such as an opening door.
[oxivrm-wgpu][oxivrm-wgpu rooms and props] draws props together with avatars.

## Clicks and touches

```rust
let body = Body::new(&gltf, &avatar);                            // once, before dropping the file
if let Some(hit) = body.hit(&avatar.nodes, eye, direction) {     // the ray through the mouse
    println!("{:?} at {}", hit.bone, hit.position);              // Some(Head) at [0.02, 1.41, 0.09]
}
```

`Body` follows the real meshes in the current pose, down to single strands of hair (`hit.node`), and takes 1 to 2 MB for
a typical avatar. In oxivrm-wgpu, `camera.ray(mouse, size)` gives the ray.

[oxivrm-lipsync]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-lipsync/README.md
[oxivrm-wgpu rooms and props]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/README.md#rooms-and-props
