# oxivrm-wgpu

Draws [oxivrm] avatars with [wgpu](https://wgpu.rs): MToon toon shading, outlines, expressions, soft
faces, shadows, rim light, glow, and lighting moods that fade into each other. Works for any VRM 0.x or 1.0 avatar,
in a window of your own or on a transparent background.

```rust
let (device, queue) = adapter.request_device(&oxivrm_wgpu::device_descriptor(&adapter)).await?;
let mut renderer = Renderer::new(&device, &queue, surface_format, Quality::Medium);
let gltf = Gltf::from_vec(std::fs::read("avatar.vrm")?)?;
let mut vrm = Vrm::from_gltf(&gltf)?;
let mut avatar = Avatar::new(&device, &queue, &renderer, &gltf, &vrm)?;
drop(gltf); // everything is on the GPU now

let mut scene = Scene { lighting: Lighting::SUNSET, ..Scene::default() };

// Every frame:
vrm.update(dt);
avatar.update(&queue, &vrm, dt);
renderer.render(&device, &queue, &view, (width, height), &scene, &[&avatar]);
```

`Style::PLAIN` draws MToon the way other VRM viewers do. The default style adds to it, and every addition can be
switched off.

- `style.body_shadow = Some(BodyShadow::default())` adds wide, soft, tinted shadows to neck, skin and clothes, for
  avatars that look flat because their own shade colors are close to the lit ones. Head and hair stay clean.
  Switching it on also cleans up the soft edges of cut-out fur, hair and clothes, so fur can look a little fuller.
- `style.head_shadows = false` keeps the shadows of hair and hats off the face. Hair still shades the neck, and a roof
  or somebody else still shades the face.
- `loader.neck_shadow(0.0)` keeps the shadows of an avatar's own head off its neck, for avatars that look better with
  a bright one. 0.5 halves them. It holds for all that this loader loads, and includes `body_shadow`.
- `style.film = Some(1.0)` replaces the default color curve with the ACES film curve, as fitted by Stephen Hill
  ([licenses]).

If your avatars already look right in an app that uses the usual web libraries, start from `Style::WEB` with a glow of
0. It draws them as those do, and takes the numbers of that app's lights as they are. An ACES curve there goes into
`film`, with its exposure, and `shadows` turns shadows on.

`Vrm::materials` can be changed at any time, for example to dye hair. The next `vrm.update` and `avatar.update` show it.
Expressions that change colors still work on top.

```rust
for material in vrm.materials.iter_mut().filter(|material| material.name.contains("Hair")) {
    material.color = [1.0, 0.4, 0.6, 1.0];
}
```

To look through an avatar's eyes, use this as the scene of that one camera:

```rust
let own = Scene { camera: Camera::from_eyes(&vrm).unwrap(), first_person: Some(0), ..scene.clone() };
```

`first_person` is the avatar's place in the list of avatars. Its head and hair are left out of that picture, but not of
its shadow, and mirrors and other cameras still show them. This follows what the file says in `Vrm::first_person`. It
works for avatars whose head and body are one mesh too, and takes no extra memory apart from a few see-through parts.

To see springs and colliders, which explains why hair or clothes move the way they do:

```rust
lines.clear();
PhysicsView::default().lines(&vrm.springs, &vrm.nodes, &mut lines);
renderer.set_lines(&device, &queue, &lines, 0.3); // 0.3: faint where the body hides them
```

`Camera { orthographic: Some(2.0), ..camera }` shows 2 meters from top to bottom without perspective.

Metal and leather look flat without something to reflect. This gives them a photo studio:

```rust
renderer.set_surroundings(Some(Surroundings::studio(&device, &queue)));
```

`Surroundings::from_panorama` takes a photo of all directions instead, such as an HDR one, and `from_fn` any colors.
Avatars without MToon and props reflect them, sharp or blurred as their roughness says. MToon parts have painted
reflections and stay as they are. The brightness does not follow `Scene::lighting`, so lower it for a night scene.
It takes 0.5 MB, and nothing if you don't use it.

Crowds, texture packing, JPEG and WebP images and each graphics system can be left out of your program.
[Take only what you need] lists what each one costs.

## Your own shaders

With the feature `shaders`, which is off by default, a material of an avatar can get a shader of yours. You write only the
function that returns a color. The avatar still moves, casts shadows and has outlines:

```rust
let shader = pollster::block_on(renderer.shader(&device, &queue, &ShaderDescriptor {
    code: "fn paint(here: Here) -> vec4f { return usual() + vec4f(settings.tint * here.uv.y, 0.0); }",
    settings: &[("tint", [0.1, 0.3, 1.0].into())],
    ..Default::default()
}))?;
avatar.set_shader(&device, material, Some(&shader));   // its place in vrm.materials
shader.set(&queue, "tint", [1.0, 0.3, 0.1]);
```

Two more functions can leave out pixels or move the surface. The docs of `Shader` list everything that the code can use.
Colors and settings of the usual shader change through `Vrm::materials`, without this feature.

## Your own drawing in the same picture

`Renderer::render_with_layers` calls your program once before the avatars and once after them, so that rain, curtains,
steam or a screen can be behind them, in front, or partly both:

```rust
renderer.render_with_layers(&device, &queue, &view, size, &scene, &[&avatar], &[], &mut |layer| {
    let pipeline = match layer.place { Place::Behind => &wall, Place::Front => &steam };
    let mut pass = layer.begin();
    pass.set_pipeline(pipeline);
    pass.draw(0..3, 0..1);
});
```

Your pipelines need the formats `Layer::COLOR` and `Layer::DEPTH` and `renderer.samples()` samples per pixel. Colors are
linear and premultiplied. Depth is 1 near the camera and 0 far away, so compare with `GreaterEqual`.
`layer.view_projection` places things in the same world. Glow, film colors and smooth edges come afterwards and include
what you draw. On phones it costs a little extra, because the picture is written to memory between the steps.

## See-through windows

With `Background::Transparent` the picture has premultiplied alpha. The window has to support it too:

- Make the window see-through, with winit by `with_transparent(true)`.
- Set `alpha_mode` of the surface to `CompositeAlphaMode::PreMultiplied`. If `get_capabilities` does not list it, the
  window will be opaque.
- On Windows with DirectX 12, wgpu lists it only if the instance was made with
  `backend_options.dx12.presentation_system = Dx12SwapchainKind::DxgiFromVisual`.
- With Vulkan it depends on the graphics driver, and OpenGL has none. Trying DirectX 12 helps on Windows.

[viewer.rs] does all of this, and warns if the window stays opaque.

## In another engine

`Renderer::for_host` draws into the picture and the depth of an engine that also uses wgpu, so that its objects and
avatars hide and shade each other. It needs no picture of its own, which saves about 70 MB at 1000x1200.
[oxivrm-bevy] does this for Bevy, and [tests/host.rs] shows the steps.

An engine that uses something else than wgpu, but shares its device, can take textures instead. `Renderer::render_apart`
draws only the part of the picture that the avatars cover, and gives its colors, its depth, and what the main light sees, from
which the engine can make their shadow. Web pages put avatars into other 3D scenes this way.

## Browsers without WebGPU

With the feature `webgl`, which is off by default, avatars also draw with WebGL 2. Use `wgpu::Backends::GL` and
`device_descriptor`, and everything else stays the same. `Renderer::new` notices by itself that the device has no storage
buffers. Pictures look the same, with these exceptions:

- Leaves and other cut-out parts of props have harder edges.
- In a room, avatars far from those closest to the camera don't get the shadows of furniture.
- wgpu calls the canvas opaque. `Background::Transparent` still lets the page show through.
- Drawing into the picture of another engine (`HostView`) doesn't work.
- A lost graphics context is not reported to wgpu. Listen for `webglcontextlost` on the canvas, call `preventDefault()`,
  and make a new device, renderer and avatars after `webglcontextrestored`.

wgpu then brings its own checks and shader translation, which adds about 550 KB to the compressed download. So build a
second file with `webgl` and without `webgpu`, and load it only where WebGPU is missing.

`LIKE_WEBGL=1 cargo test -p oxivrm-wgpu --features webgl` runs the tests without anything that WebGL 2 lacks, and
`LIKE_WEBGL=gl` draws with OpenGL too.

## Rooms and props

Any glTF model can stand around the avatars, or be held or worn by them:

```rust
let gltf = Gltf::from_path("room.glb")?;            // also reads a .gltf with files next to it
let mut room = Prop::from_gltf(&gltf)?;
let mut room_model = Model::new(&device, &queue, &renderer, &gltf, &room)?;

let mug_grip = Mount::grip(&vrm, Bone::RightHand).unwrap();    // fits the hand of every avatar
let hat_mount = Mount::on_head(&avatar_gltf, &vrm).unwrap();   // and the top of every head

// Every frame, after vrm.update(dt):
mug.follow(&vrm, &mug_grip);
mug_model.update(&queue, &mug);
let door = room.find("door").unwrap();
room.nodes[door].rotation = Quat::from_rotation_y(open);
room.update();
room_model.update(&queue, &room);
renderer.render_with_props(&device, &queue, &view, size, &scene, &[&avatar], &[&room_model, &mug_model, &hat_model]);
```

- Furniture hides avatars and avatars hide furniture. They shade each other, and the floor is darker around feet.
- The shadows of the room are only redrawn when something in it or the light moves.
- The main light shines through the walls and ceiling of a closed room. `Model::set_casts_shadow` changes that.
- Animations in the file play too, such as a fan, an opening door or a walking cat:

  ```rust
  let fan = room.find_animation("fan").unwrap();
  room.animations[fan].play(1.0, Repeat::Loop);     // for a door: Repeat::Hold, and a speed of -1 to close it

  // Every frame. Without a playing animation it does nothing and returns false:
  if room.animate(dt) {
      room_model.update(&queue, &room);
  }
  ```

  While something in a room moves, the shadows of the whole room are redrawn every frame. For small things that
  never stop, `Model::set_casts_shadow(node, false)` avoids that. Animations do not fade into each other.
- For a painted room, set `Background::Picture` and give the picture to `Renderer::set_picture`. With
  `Model::set_holdout`, invisible shapes hide parts of the avatar behind the painted furniture. `Holdout` says how dark
  the avatar's cast and contact shadows on them are.
- `Style::contact_shadows` and `Style::room_shadow_softness` set how shadows on rooms and props look.
- `Light::from_prop` reads the lamps of a file. At most 4 extra lights are used. They cast shadows if
  `Style::lamp_shadows` is on, with 2 MB for each lamp at `Quality::Medium`, or 3 MB for one that shines to all sides.
- `Renderer::set_lines` draws lines in the world, and `Camera::view_projection` helps to draw something of your own.

KTX2 images need the feature `ktx2`, and meshes packed with Draco or meshopt the features `draco` and `meshopt` of
[oxivrm]. All three are off by default. Not supported: light maps and animated materials. Skinned and morphed
props keep one shape unless an animation in their file changes it. MToon props have no outline, rim light or matcap.

## Crowds

```rust
let loader = renderer.loader(&device, &queue).for_crowds();   // also makes simpler meshes for distance
let first = loader.load(&gltf, &vrm)?;
let second_vrm = vrm.clone();
let second = loader.copy(&first, &second_vrm);                // shares textures and meshes with the first

// Every frame:
for (vrm, avatar) in &mut crowd {
    if let Some(dt) = avatar.due(dt, &scene.camera, size) {   // distant and hidden avatars move less often
        vrm.update(dt);
        avatar.update(&queue, vrm, dt);
    }
}
let avatars: Vec<&Avatar> = crowd.iter().map(|(_, avatar)| avatar).collect();
renderer.render(&device, &queue, &view, size, &scene, &avatars);
```

- The renderer picks each avatar's mesh by its size in the picture. A simpler one is used only where it is about
  half a pixel off at most, so avatars that look large are drawn exactly as they are.
- Shadows also come from a simpler mesh, at most half a pixel of the shadow map off. For a single avatar that saves
  little (3 to 5% of the graphics time in one test), so it is not worth the longer loading.
- Avatars outside the picture are skipped, unless their shadow may fall into it.
- If the avatars stand more than about 6 m apart, the fine shadow map covers those closest to the camera, and a second
  one the others. It takes 2 MB at `Quality::Medium`. Props that move do not shade the others.
- Copies have their own pose, expressions and colors. Each takes about half a megabyte.
- Making the simpler meshes adds about a second to loading for every 80,000 triangles on four processor cores, and less
  on more. So do it with the `Loader` on another thread.
- `vrm.update` is the largest part of the processor's work. Avatars do not depend on each other, so you can spread the
  loop over threads, as the [crowd example] does.

## Try it

In a copy of the repository:

```sh
cargo run --release -p oxivrm-wgpu --example viewer -- avatar.vrm dance.vrma
cargo run --release -p oxivrm-wgpu --example picture -- avatar.vrm out.png sunset
cargo run --release -p oxivrm-wgpu --example gpu_cost -- avatar.vrm   # what each feature costs
cargo run --release -p oxivrm-wgpu --example crowd -- avatar.vrm picture=crowd.png   # 100 of them

python3 tools/sample-room/make_room.py rooms          # makes a room, a mug and a hat
cargo run --release -p oxivrm-wgpu --example room -- avatar.vrm rooms/room.glb out.png --hold rooms/mug.glb
cargo run --release -p oxivrm-wgpu --example viewer -- avatar.vrm dance.vrma rooms/room.glb
```

The keys of the viewer are listed at the top of [viewer.rs].

## Good to know

- It needs compute shaders: Vulkan, Metal, DirectX 12 or WebGPU. For WebGL 2, see above.
- **Tested** on one graphics card, an NVIDIA GeForce RTX 2080 with Windows 11: Vulkan, DirectX 12, and WebGPU and WebGL
  2 in browsers, versions 0.2 and 0.3 only in a browser so far. On Linux only with a software renderer. **Not tested:**
  AMD, Intel and all other graphics cards, macOS with Metal, and phones. See [Where it was tried].
- Colors blend in linear light. Some viewers blend them after encoding, so see-through parts and soft edges can look
  slightly different. `style.web_mixing = true` does the same as they do.
- Outlines measured in screen height follow the specification, which makes them twice as wide on VRM 1.0 avatars
  as in some web viewers. On VRM 0.x avatars they are the same.
- The glow colors of VRM 0.x avatars are read as linear, as the format stores them. Some viewers convert them from
  sRGB, which makes soft glows dimmer and strong ones stronger.
- At most 4 extra lights, which can be suns, lamps or spotlights. The shadows of lamps are off by default.
- Materials without MToon get physically based shading. They reflect their surroundings, but not other objects.
- `device_descriptor` more than halves the GPU memory. It turns on texture compression, and keeps wgpu from
  reserving 128 MB or more at a time. Desktop GPUs read BC7 textures, and phones ASTC ones. If you make the device
  yourself, ask for `TEXTURE_COMPRESSION_BC` and `TEXTURE_COMPRESSION_ASTC` where the adapter has them.
- `renderer.loader(..).pack_textures()` leaves out the parts of textures that an avatar does not show. Large avatars
  take 15% less GPU memory on average, and some 40%. It can change a few pixels at the edges of the body.
- `Avatar::new` can take a second or more. `renderer.loader(..)` loads avatars on another thread instead, so that the
  window does not freeze.
- `Quality::High` does not compress. Compressing slightly changes colors in tiny details, so small textures that would
  change visibly stay as they are.

`cargo test -p oxivrm-wgpu` draws small scenes with known colors, and needs a GPU or a software renderer such as
Mesa's llvmpipe.

## License

Like all of oxivrm: [Apache 2.0](https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-APACHE) or [MIT](https://github.com/deanco-oy/oxivrm/blob/main/LICENSE-MIT), at your option. Some shaders are adapted from other projects:
ship these [notices](https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/THIRD-PARTY-NOTICES.md) and [those of oxivrm](https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm/THIRD-PARTY-NOTICES.md) with your program.

[oxivrm]: https://github.com/deanco-oy/oxivrm/blob/main/README.md
[licenses]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/THIRD-PARTY-NOTICES.md
[Where it was tried]: https://github.com/deanco-oy/oxivrm/blob/main/README.md#where-it-was-tried
[Take only what you need]: https://github.com/deanco-oy/oxivrm/blob/main/README.md#take-only-what-you-need
[oxivrm-bevy]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-bevy/README.md
[tests/host.rs]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/tests/host.rs
[crowd example]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/examples/crowd.rs
[viewer.rs]: https://github.com/deanco-oy/oxivrm/blob/main/crates/oxivrm-wgpu/examples/viewer.rs
