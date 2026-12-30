//! Shaders of an app, in place of the usual one of a material.

use std::{fmt::Write as _, sync::Mutex};

use super::*;

/// Renames what is in the usual shader, so that an app can use the same names.
const PREFIX: &str = "oxi_";
/// Those that pipelines look for.
const KEPT: [&str; 9] = [
    "CUTOUT",
    "PART",
    "NECK",
    "surface_vertex",
    "shadow_vertex",
    "outline_vertex",
    "surface_depth",
    "shadow_depth",
    "nothing",
];
const OWN: &str = include_str!("../shaders/own.wgsl");
/// The first setting is for ourselves.
const RESERVED: usize = 1;
/// The most settings that a shader can have.
const MOST_SETTINGS: usize = 64;

/// A value that a shader reads as `settings.name`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Setting {
    /// An `f32`.
    One(f32),
    /// A `vec2f`.
    Two([f32; 2]),
    /// A `vec3f`, such as a color. Colors are linear.
    Three([f32; 3]),
    /// A `vec4f`.
    Four([f32; 4]),
}

impl Setting {
    /// Its type in WGSL, the parts of a `vec4f` that it takes, and these.
    fn parts(self) -> (&'static str, &'static str, [f32; 4]) {
        match self {
            Self::One(x) => ("f32", "x", [x, 0.0, 0.0, 0.0]),
            Self::Two([x, y]) => ("vec2f", "xy", [x, y, 0.0, 0.0]),
            Self::Three([x, y, z]) => ("vec3f", "xyz", [x, y, z, 0.0]),
            Self::Four(all) => ("vec4f", "xyzw", all),
        }
    }
}

impl From<f32> for Setting {
    fn from(value: f32) -> Self {
        Self::One(value)
    }
}

impl From<[f32; 2]> for Setting {
    fn from(value: [f32; 2]) -> Self {
        Self::Two(value)
    }
}

impl From<[f32; 3]> for Setting {
    fn from(value: [f32; 3]) -> Self {
        Self::Three(value)
    }
}

impl From<[f32; 4]> for Setting {
    fn from(value: [f32; 4]) -> Self {
        Self::Four(value)
    }
}

/// Pictures that a shader reads with `picture(number, uv)`. All have the same size.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pictures<'a> {
    /// Width and height of each, in pixels.
    pub size: (u32, u32),
    /// Red, green, blue and opacity of each pixel, row by row from the top. One list for each picture.
    pub pixels: &'a [&'a [u8]],
    /// Whether they hold numbers instead of colors, such as directions. The shader then gets them from 0 to 1
    /// as they are, and otherwise as linear light.
    pub numbers: bool,
}

/// What [`Renderer::shader`] makes a [`Shader`] of.
#[derive(Clone, Copy, Debug, Default)]
pub struct ShaderDescriptor<'a> {
    /// WGSL with the function `paint`, and maybe `keep` and `bend`. See [`Shader`].
    pub code: &'a str,
    /// Values that you can change later, by name.
    pub settings: &'a [(&'a str, Setting)],
    #[allow(missing_docs)]
    pub pictures: Pictures<'a>,
    /// Whether the opacity that `paint` returns counts on materials that are solid without it. These then
    /// mix with what is behind them, and cast no shadow.
    pub see_through: bool,
    /// How far `bend` moves vertices at most, in meters. Otherwise what is moved out of the picture's part
    /// for the avatar is missing.
    pub reach: f32,
}

/// Why there is no [`Shader`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ShaderError {
    /// The code has mistakes. The lines are those of [`ShaderDescriptor::code`].
    #[error("the shader has a mistake: {0}")]
    Code(String),
    /// A setting has a name that WGSL does not allow, or there are too many.
    #[error("{0}")]
    Setting(String),
    /// The pictures do not have the size that was given, or are too large or too many.
    #[error("{0}")]
    Picture(String),
}

/// A shader of your own for materials of avatars, for [`Avatar::set_shader`]. It is made with
/// [`Renderer::shader`] and only fits that renderer. Copies are the same shader; [`Shader::another`]
/// has settings of its own.
///
/// You write a function in WGSL that returns the color of a pixel, in linear light, and its opacity.
/// Avatars still move, cast shadows, have smooth edges and hide each other as usual:
///
/// ```wgsl
/// fn paint(here: Here) -> vec4f {
///   let glow = 0.5 + 0.5 * sin(here.place.y * 40.0 - time() * settings.speed);
///   return usual() + vec4f(settings.color * glow, 0.0);
/// }
/// ```
///
/// Two more functions are optional. They also apply to shadows, so `keep` should not depend on the camera:
///
/// ```wgsl
/// // Whether to draw a pixel at all.
/// fn keep(spot: Spot) -> bool { return fract(spot.uv.x * 20.0) > settings.gone; }
/// // Where a vertex goes, in the world. `ShaderDescriptor::reach` has to be large enough.
/// fn bend(point: Point) -> vec3f { return point.place + point.normal * 0.01 * sin(time()); }
/// ```
///
/// They can use:
///
/// - `here.uv`, `second_uv`, `place` in the world, `normal`, `to_eye`, `pixel`, `front`, and `outline`, which
///   says whether it is the outline that is drawn. `spot` has the first three, and `point` the normal too.
/// - `usual()`: what the material looks like without your shader. It includes all light and shadow. Only
///   in `paint`.
/// - `painted(uv)`: the color texture with the material's color.
/// - `picture(number, uv)`: one of your [`Pictures`].
/// - `sun_direction()`, `sun_color()`, `sun_open()` and `sky(normal)`: the main light, how much of it
///   arrives here, which is only known in `paint`, and the light from all around.
/// - `time()`: what [`Shader::set_time`] says.
/// - `settings.name`: your settings.
///
/// The names of these, `CUTOUT`, `PART`, `NECK`, and all that begin with `oxi_` are taken. As always in
/// WGSL, `usual`, `painted` and `picture` must not be called inside an `if` that depends on the pixel.
#[derive(Clone)]
pub struct Shader(Arc<Inner>);

struct Inner {
    made: Arc<Made>,
    /// The time and whether it is see-through, then the settings.
    values: Mutex<Vec<[f32; 4]>>,
    buffer: wgpu::Buffer,
    _memory: Memory,
}

/// What others with the same code share.
struct Made {
    pipelines: Pipelines,
    layout: BindGroupLayout,
    names: Vec<(String, &'static str)>,
    pictures: TextureView,
    sampler: wgpu::Sampler,
    white: TextureView,
    keeper: Keeper,
    see_through: bool,
    reach: f32,
    /// Whether it changes the shape of avatars, and so their shadows.
    shapes: bool,
    _memory: Memory,
}

impl std::fmt::Debug for Shader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shader").field("settings", &self.0.made.names).finish_non_exhaustive()
    }
}

impl PartialEq for Shader {
    /// Whether they are the same, with the same settings.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Shader {
    /// Sets what `time()` returns, in seconds. It is 0 before. To keep movements smooth for hours, start
    /// again from 0 at a moment that does not show.
    pub fn set_time(&self, queue: &wgpu::Queue, seconds: f32) {
        self.0.write(queue, 0, |all| all[0] = seconds);
    }

    /// Changes a setting. Returns whether the shader has one with this name and type.
    pub fn set(&self, queue: &wgpu::Queue, name: &str, value: impl Into<Setting>) -> bool {
        let (kind, _, value) = value.into().parts();
        let at = self.0.made.names.iter().position(|(known, of)| known == name && *of == kind);
        if let Some(at) = at {
            self.0.write(queue, at + RESERVED, |all| *all = value);
        }
        at.is_some()
    }

    /// Replaces one of the pictures. `pixels` has the same size and form as before. Returns whether it has.
    pub fn set_picture(&self, queue: &wgpu::Queue, number: u32, pixels: &[u8]) -> bool {
        let pictures = self.0.made.pictures.texture();
        let fits = number < pictures.depth_or_array_layers()
            && pixels.len() as u64 == u64::from(pictures.width()) * u64::from(pictures.height()) * 4;
        if fits {
            write_picture(queue, pictures, number, pixels);
        }
        fits
    }

    /// The same code and pictures with settings of their own, which begin as they are now. It takes next
    /// to no memory or time.
    pub fn another(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let values = self.0.values.lock().unwrap_or_else(PoisonError::into_inner).clone();
        Self(Arc::new(Inner::new(device, queue, self.0.made.clone(), values)))
    }

    pub(super) fn pipelines(&self) -> &Pipelines {
        &self.0.made.pipelines
    }

    /// What the material becomes with it.
    pub(crate) fn traits(&self, usual: Traits) -> Traits {
        if !self.0.made.see_through || usual.blend {
            return usual;
        }
        Traits { blend: true, cutout: false, writes_depth: true, ..usual }
    }

    pub(crate) fn reach(&self) -> f32 {
        self.0.made.reach
    }

    pub(crate) fn shapes(&self) -> bool {
        self.0.made.shapes
    }

    /// The bindings of a material with this shader. `images` are in the usual order.
    pub(crate) fn bind<'a>(
        &'a self,
        device: &wgpu::Device,
        material: &wgpu::Buffer,
        mut images: Vec<(Option<&'a TextureView>, &'a wgpu::Sampler)>,
        is_toon: bool,
    ) -> wgpu::BindGroup {
        let made = &self.0.made;
        // WebGL has no room for one more texture. Toon materials never read the last one, and others have
        // no shade texture, so theirs moves there.
        let last = images.len() - 1;
        if !is_toon {
            images[1] = images[last];
        }
        images[last] = (Some(&made.pictures), &made.sampler);
        let views = images.iter().map(|(view, _)| BindingResource::TextureView(view.unwrap_or(&made.white)));
        let samplers = images.iter().map(|(_, sampler)| BindingResource::Sampler(sampler));
        let mut resources = vec![material.as_entire_binding()];
        resources.extend(views.chain(samplers));
        resources.push(self.0.buffer.as_entire_binding());
        group(device, &made.layout, &resources)
    }
}

impl Inner {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, made: Arc<Made>, values: Vec<[f32; 4]>) -> Self {
        let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        let bytes = cast_slice(&values);
        let buffer = posing::filled_buffer(device, queue, "oxivrm shader settings", bytes, usage);
        let memory = made.keeper.keep([Owned::from(&buffer)]);
        Self { made, values: Mutex::new(values), buffer, _memory: memory }
    }

    fn write(&self, queue: &wgpu::Queue, at: usize, change: impl FnOnce(&mut [f32; 4])) {
        let mut values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        let old = values[at];
        change(&mut values[at]);
        if values[at] != old {
            queue.write_buffer(&self.buffer, at as u64 * 16, cast_slice(&values[at]));
        }
    }
}

/// Splits WGSL into names and what is between them.
fn words(code: &str) -> impl Iterator<Item = &str> {
    let mut rest = code;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let in_word = |c: char| c.is_alphanumeric() || c == '_';
        let end = rest.find(|c| in_word(c) != in_word(first)).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        rest = after;
        Some(word)
    })
}

/// What a line of WGSL declares for the whole shader.
fn declared(line: &str) -> Option<&str> {
    let kind = |w: &str| ["fn", "const", "struct", "override", "var"].contains(&w);
    // In bodies, lines are indented.
    if line.starts_with(|c: char| c.is_whitespace() || c == '/') {
        return None;
    }
    let after = line.split_whitespace().skip_while(|w| !kind(w.split('<').next().unwrap_or(w))).nth(1)?;
    words(after).next()
}

/// Gives everything that the usual shader declares another name.
fn renamed(code: &str) -> String {
    let declared = code.lines().filter_map(declared).filter(|name| !KEPT.contains(name));
    // It is only in what follows.
    let names: std::collections::HashSet<&str> = declared.chain(["bent"]).collect();
    let mut out = String::with_capacity(code.len() + code.len() / 8);
    for line in code.lines() {
        // Members of a structure keep their names, because nothing follows from them.
        let has_members = line.starts_with("struct ") || line.starts_with("  ") && !line.contains('(');
        let is_member = |after: &str| has_members && after.starts_with(':');
        let mut before = "";
        let mut at = 0;
        for word in words(line) {
            at += word.len();
            let is_free = !before.ends_with(['.', '@']) && !is_member(&line[at..]);
            if names.contains(word) && is_free {
                out.push_str(PREFIX);
            }
            out.push_str(word);
            before = word;
        }
        out.push('\n');
    }
    out
}

/// WGSL without comments, in which line ends stay where they are.
fn without_comments(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let (mut rest, mut depth) = (code, 0);
    while let Some(c) = rest.chars().next() {
        if depth == 0 && rest.starts_with("//") {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
        } else if rest.starts_with("/*") {
            (depth, rest) = (depth + 1, &rest[2..]);
        } else if depth > 0 && rest.starts_with("*/") {
            (depth, rest) = (depth - 1, &rest[2..]);
        } else {
            if depth == 0 || c == '\n' {
                out.push(c);
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Whether code has a function with this name.
fn has_function(code: &str, name: &str) -> bool {
    let mut names = words(code).filter(|w| !w.trim().is_empty());
    while let Some(word) = names.next() {
        if word == "fn" && names.next() == Some(name) {
            return true;
        }
    }
    false
}

/// The whole shader before the code of the app, and whether that changes the shape of avatars.
fn beginning(base: &str, descriptor: &ShaderDescriptor) -> Result<(String, bool), ShaderError> {
    let ShaderDescriptor { code, settings, .. } = descriptor;
    if settings.len() > MOST_SETTINGS {
        let error = format!("a shader can have {MOST_SETTINGS} settings, not {}", settings.len());
        return Err(ShaderError::Setting(error));
    }
    // See `Shader::bind`.
    // Browsers are strict about where textures are read. They count all that follows from a setting or from
    // `here` as different in each pixel, though that is not so, and refuse what works everywhere.
    let mut text = "diagnostic(off, derivative_uniformity);\n".to_owned() + &renamed(base);
    for (old, new) in [
        ("@group(1) @binding(10) var oxi_surface_t: texture_2d<f32>;\n", ""),
        ("textureSample(oxi_surface_t, oxi_surface_s,", "textureSample(oxi_shade_t, oxi_shade_s,"),
    ] {
        assert!(text.matches(old).count() == 1, "the usual shader has changed");
        text = text.replace(old, new);
    }
    text += &OWN.replace("OXI_COUNT", &(settings.len() + RESERVED).to_string());
    let (mut members, mut reads) = (String::new(), String::new());
    for (i, (name, value)) in settings.iter().enumerate() {
        let letters = name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !letters || settings[..i].iter().any(|(before, _)| before == name) {
            let error = format!("{name:?} is not a name for a setting, or there are two");
            return Err(ShaderError::Setting(error));
        }
        let (kind, parts, _) = value.parts();
        let _ = write!(members, "{name}: {kind}, ");
        let _ = write!(reads, "settings.{name} = oxi_settings[{}].{parts}; ", i + RESERVED);
    }
    if !settings.is_empty() {
        let _ = writeln!(text, "struct oxi_Settings {{ {members}}};\nvar<private> settings: oxi_Settings;");
    }
    let _ = writeln!(text, "fn oxi_read() {{ {reads}}}");
    let plain = without_comments(code);
    let (keeps, bends) = (has_function(&plain, "keep"), has_function(&plain, "bend"));
    for (is_there, usual) in [
        (has_function(&plain, "paint"), "fn paint(here: Here) -> vec4f { return usual(); }\n"),
        (keeps, "fn keep(spot: Spot) -> bool { return true; }\n"),
        (bends, "fn bend(point: Point) -> vec3f { return point.place; }\n"),
    ] {
        text += if is_there { "" } else { usual };
    }
    Ok((text, keeps || bends))
}

/// What a compiler says without the pictures that it draws of the code, whose lines are not those of the app.
fn in_short(message: &str) -> String {
    let lines = message.lines().map(str::trim).filter(|line| !line.is_empty() && !line.contains(['│', '┌']));
    let whole = lines.map(|line| line.trim_start_matches("= ")).collect::<Vec<_>>().join(". ");
    whole.split_once("parsing error: ").map_or(whole.clone(), |(_, rest)| rest.to_owned())
}

/// The mistakes that the compiler found, with the lines of the app's code, which begins after `before` lines.
fn mistakes(info: &wgpu::CompilationInfo, before: u32) -> String {
    let errors = info.messages.iter().filter(|m| m.message_type == wgpu::CompilationMessageType::Error);
    let errors = errors.map(|m| match m.location {
        Some(at) if at.line_number > before => {
            format!("line {}, column {}: {}", at.line_number - before, at.line_position, in_short(&m.message))
        }
        _ => in_short(&m.message),
    });
    errors.collect::<Vec<_>>().join("\n")
}

/// Sends a picture and smaller versions of it, down to one pixel.
fn write_picture(queue: &wgpu::Queue, texture: &wgpu::Texture, layer: u32, pixels: &[u8]) {
    let is_color = texture.format() == TextureFormat::Rgba8UnormSrgb;
    let mut now = std::borrow::Cow::Borrowed(pixels.as_chunks::<4>().0);
    let (mut width, mut height) = (texture.width(), texture.height());
    for level in 0..texture.mip_level_count() {
        let mut place = texture.as_image_copy();
        (place.mip_level, place.origin.z) = (level, layer);
        let rows =
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None };
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        queue.write_texture(place, now.as_flattened(), rows, size);
        let (half_width, half_height) = ((width / 2).max(1), (height / 2).max(1));
        let half = (0..half_height).flat_map(|y| (0..half_width).map(move |x| (x, y))).map(|(x, y)| {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(right, down)| {
                let (x, y) = ((x * 2 + right).min(width - 1), (y * 2 + down).min(height - 1));
                now[(y * width + x) as usize].map(f32::from)
            });
            std::array::from_fn(|part| {
                // The mean of light is brighter than that of its numbers. Squares come close.
                if is_color && part < 3 {
                    (four.iter().map(|p| p[part] * p[part]).sum::<f32>() / 4.0).sqrt().round() as u8
                } else {
                    (four.iter().map(|p| p[part]).sum::<f32>() / 4.0).round() as u8
                }
            })
        });
        now = std::borrow::Cow::Owned(half.collect());
        (width, height) = (half_width, half_height);
    }
}

fn pictures(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pictures: &Pictures,
) -> Result<TextureView, ShaderError> {
    let one = Pictures { size: (1, 1), pixels: &[&[255; 4]], numbers: false };
    let Pictures { size: (width, height), pixels, numbers } =
        if pictures.pixels.is_empty() { &one } else { pictures };
    let (width, height) = (*width, *height);
    let limits = device.limits();
    let (longest, most) = (limits.max_texture_dimension_2d, limits.max_texture_array_layers);
    if width.max(height) > longest || width.min(height) == 0 || pixels.len() > most as usize {
        let error = format!("this device allows up to {most} pictures of up to {longest} pixels per side");
        return Err(ShaderError::Picture(error));
    }
    if pixels.iter().any(|p| p.len() as u64 != u64::from(width) * u64::from(height) * 4) {
        let error = format!("a picture has not four numbers for each of {width} times {height} pixels");
        return Err(ShaderError::Picture(error));
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("oxivrm shader pictures"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: pixels.len() as u32 },
        mip_level_count: width.max(height).ilog2() + 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: if *numbers { TextureFormat::Rgba8Unorm } else { TextureFormat::Rgba8UnormSrgb },
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
        #[cfg(not(oxivrm_wgpu30))]
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
    });
    for (layer, pixels) in pixels.iter().enumerate() {
        write_picture(queue, &texture, layer as u32, pixels);
    }
    Ok(texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    }))
}

impl Renderer {
    /// Makes a shader of your own for materials, and finds mistakes in its code. Outside of browsers the
    /// result is ready at once, so any executor will do, such as `pollster::block_on`.
    ///
    /// ```no_run
    /// # async fn example(renderer: &oxivrm_wgpu::Renderer, device: &wgpu::Device, queue: &wgpu::Queue,
    /// # vrm: &oxivrm::Vrm, avatar: &mut oxivrm_wgpu::Avatar) -> Result<(), oxivrm_wgpu::ShaderError> {
    /// # use oxivrm_wgpu::wgpu;
    /// use oxivrm_wgpu::ShaderDescriptor;
    ///
    /// let shader = renderer.shader(device, queue, &ShaderDescriptor {
    ///     code: "fn paint(here: Here) -> vec4f { return vec4f(settings.color * here.normal.y, 1.0); }",
    ///     settings: &[("color", [0.2, 0.9, 1.0].into())],
    ///     ..Default::default()
    /// }).await?;
    /// for (i, material) in vrm.materials.iter().enumerate() {
    ///     if material.name.contains("Hair") {
    ///         avatar.set_shader(device, i, Some(&shader));
    ///     }
    /// }
    /// shader.set(queue, "color", [1.0, 0.4, 0.1]);
    /// # Ok(()) }
    /// ```
    pub fn shader(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        descriptor: &ShaderDescriptor,
    ) -> impl Future<Output = Result<Shader, ShaderError>> + use<> {
        // Nothing of the renderer is borrowed while a browser compiles, so that a page can go on drawing.
        let begun = self.begin_shader(device, queue, descriptor);
        async move {
            let (scope, module, before, shader) = begun?;
            let error = scope.await;
            let found = mistakes(&module.get_compilation_info().await, before);
            match error {
                None if found.is_empty() => Ok(shader),
                Some(error) if found.is_empty() => Err(ShaderError::Code(in_short(&error.to_string()))),
                _ => Err(ShaderError::Code(found)),
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn begin_shader(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        descriptor: &ShaderDescriptor,
    ) -> Result<
        (impl Future<Output = Option<wgpu::Error>> + use<>, wgpu::ShaderModule, u32, Shader),
        ShaderError,
    > {
        // Browsers and oxivrm-web tell pipelines apart by the labels of what they are made of.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let label = format!("own.wgsl {}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let base = posing::for_device(device, posing::AVATAR_BASE, posing::WEBGL_AVATAR);
        let (mut text, shapes) = beginning(&base, descriptor)?;
        let pictures = pictures(device, queue, &descriptor.pictures)?;
        let before = text.lines().count() as u32;
        text += descriptor.code;

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(&label),
            source: wgpu::ShaderSource::Wgsl(text.into()),
        });
        let error = scope.pop();

        let several = BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        };
        let mut types = material_types();
        types[10] = several;
        types.push(types[0]);
        let layout = layout(device, ShaderStages::VERTEX_FRAGMENT, &types);
        let whole = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oxivrm own shader"),
            bind_group_layouts: &[Some(&self.frame_layout), Some(&layout), self.posing.drawn()],
            immediate_size: 0,
        });
        let usual = &self.makes;
        let makes = AvatarPipelines {
            device: device.clone(),
            shader: module.clone(),
            layouts: [whole.clone(), whole],
            moves: usual.moves,
            color: usual.color,
            samples: usual.samples,
            casts: usual.casts,
            suffix: format!(" of {label}"),
        };
        let repeat = wgpu::AddressMode::Repeat;
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: repeat,
            address_mode_v: repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let see_through = f32::from(u8::from(descriptor.see_through));
        let mut values = vec![[0.0, see_through, 0.0, 0.0]];
        let (mut names, all) = (Vec::new(), descriptor.settings);
        for (name, value) in all {
            let (kind, _, value) = value.parts();
            names.push(((*name).to_owned(), kind));
            values.push(value);
        }
        let made = Made {
            pipelines: Arc::new(makes).all(),
            layout,
            names,
            _memory: self.keeper.keep([Owned::from(&pictures)]),
            pictures,
            sampler,
            white: self.white.clone(),
            keeper: self.keeper.clone(),
            see_through: descriptor.see_through,
            reach: descriptor.reach.max(0.0),
            shapes,
        };
        Ok((error, module, before, Shader(Arc::new(Inner::new(device, queue, Arc::new(made), values)))))
    }

    /// Makes what drawing these materials of an avatar with a shader of your own needs in this scene, before
    /// [`Avatar::set_shader`] gets it. Otherwise the first picture with it makes it, which can delay that
    /// picture. Numbers without a material do nothing.
    pub fn prepare_shader(&self, scene: &Scene, avatar: &Avatar, materials: &[usize], shader: &Shader) {
        self.needed_for_shader(scene, avatar, materials, shader).into_iter().for_each(Lazy::prepare);
    }

    /// As [`rehearse`](Self::rehearse) for [`prepare_shader`](Self::prepare_shader).
    #[doc(hidden)]
    pub fn rehearse_shader(&self, scene: &Scene, avatar: &Avatar, materials: &[usize], shader: &Shader) {
        self.needed_for_shader(scene, avatar, materials, shader).into_iter().for_each(Lazy::rehearse);
    }

    fn needed_for_shader<'a>(
        &self,
        scene: &Scene,
        avatar: &Avatar,
        materials: &[usize],
        shader: &'a Shader,
    ) -> Vec<&'a Lazy<RenderPipeline>> {
        let traits = materials.iter().filter_map(|i| Some(shader.traits(avatar.materials.get(*i)?.usual())));
        self.needed_of(scene, shader.pipelines(), traits, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_usual_gets_another_name() {
        let code = "struct Size { width: f32 };\nstruct Place {\n  size: vec4f, // of it\n};\n\
            @group(0) @binding(1) var<uniform> size: Place;\nconst LEAST = 4u;\nfn width(size: f32) -> f32 {\n  \
            let place = size.width;\n  return width(size.size.x) + LEAST;\n}\n";
        let new = renamed(code);
        assert!(new.contains("struct oxi_Size { width: f32 };\nstruct oxi_Place {\n  size: vec4f,"), "{new}");
        assert!(new.contains("var<uniform> oxi_size: oxi_Place;\nconst oxi_LEAST = 4u;"), "{new}");
        assert!(new.contains("fn oxi_width(oxi_size: f32) -> f32 {\n  let place = oxi_size.width;"), "{new}");
        assert!(new.contains("return oxi_width(oxi_size.size.x) + oxi_LEAST;"), "{new}");
    }

    #[test]
    fn functions_in_comments_do_not_count() {
        let code = "// fn keep(\n/* fn bend( /* fn bend( */ \n fn bend( */\nfn  paint (here: Here) {}";
        let plain = without_comments(code);
        assert_eq!(plain.lines().count(), code.lines().count());
        assert!(has_function(&plain, "paint"));
        assert!(!has_function(&plain, "keep") && !has_function(&plain, "bend"));
    }

    #[test]
    fn apps_can_use_the_names_of_the_usual_shader() {
        let code = "fn paint(here: Here) -> vec4f { return vec4f(edge(here.uv.x)) + usual(); }\n\
            fn edge(film: f32) -> f32 { let frame = film; return frame * lit; }\nconst lit = 0.5;";
        let mut all = vec![posing::AVATAR_BASE.to_owned()];
        if cfg!(feature = "webgl") {
            all.push(posing::without_marked(posing::AVATAR_BASE) + posing::WEBGL_AVATAR);
        }
        // Git may write files like that on Windows.
        all.push(posing::AVATAR_BASE.replace("\r\n", "\n").replace('\n', "\r\n"));
        for base in all {
            let settings = [("place", 1.0.into()), ("tint", [1.0; 3].into())];
            let descriptor = ShaderDescriptor { code, settings: &settings, ..Default::default() };
            let (text, shapes) = beginning(&base, &descriptor).unwrap();
            assert!(!shapes);
            wgpu::naga::front::wgsl::parse_str(&(text + code)).unwrap();
        }
    }
}
