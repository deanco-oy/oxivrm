//! What to draw and how it should look.

use std::f32::consts::PI;

use glam::{Mat4, Quat, Vec2, Vec3};
use oxivrm::Bone;

/// Where the picture is taken from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// World-to-camera matrix. The camera looks along its -Z axis.
    pub view: Mat4,
    /// Vertical field of view, in radians.
    pub fov: f32,
    /// Closest distance that is drawn, in meters. There is no farthest distance.
    pub near: f32,
    /// Slides the picture without turning the camera, like the shift of a lens. With
    /// `(1, 0)`, what was in the middle is at the right edge.
    pub shift: Vec2,
    /// Turns the perspective off, as in technical drawings and side-scrolling games: everything
    /// is equally large at any distance, and the picture shows this many meters from top to
    /// bottom instead of `fov`. It ends 1 km behind `near`.
    pub orthographic: Option<f32>,
}

impl Camera {
    /// A camera at `eye` that looks at `target`, with a 30° field of view.
    pub fn look_at(eye: Vec3, target: Vec3) -> Self {
        Self {
            view: look_at(eye, target - eye),
            fov: 30f32.to_radians(),
            near: 0.05,
            shift: Vec2::ZERO,
            orthographic: None,
        }
    }

    /// What the avatar sees where its head is turned to, with a 60° field of view. Use it with
    /// [`Scene::first_person`]. The avatar's own body may be cut where it is closer than `near`.
    /// `None` if it has no head.
    pub fn from_eyes(vrm: &oxivrm::Vrm) -> Option<Self> {
        let head = &vrm.nodes[vrm.humanoid.node(Bone::Head)?];
        let (place, rotation) = vrm.humanoid.world(&vrm.nodes, Bone::Head)?;
        let eyes = match &vrm.look_at {
            Some(look_at) => head.world().transform_point3(look_at.offset_from_head),
            None => place + rotation * Vec3::Y * 0.06 * vrm.nodes.placement.scale,
        };
        let view = Mat4::from_rotation_translation(rotation * Quat::from_rotation_y(PI), eyes).inverse();
        Some(Self { view, fov: 60f32.to_radians(), near: 0.05, shift: Vec2::ZERO, orthographic: None })
    }

    /// World to clip space for a picture of `size` pixels, to draw something of your
    /// own that lines up with the avatars. Depth is 1 at `near` and 0 at the far end.
    pub fn view_projection(&self, size: (u32, u32)) -> Mat4 {
        crate::renderer::projection(self, size) * self.view
    }

    /// The ray through a pixel of a picture of `size` pixels, as its start and its
    /// direction. `(0, 0)` is the top left corner. Give it to [`oxivrm::Body::hit`]
    /// to find out what the mouse points at.
    pub fn ray(&self, pixel: Vec2, size: (u32, u32)) -> (Vec3, Vec3) {
        let size = Vec2::new(size.0.max(1) as f32, size.1.max(1) as f32);
        let on_screen = (pixel / size * 2.0 - 1.0) * Vec2::new(1.0, -1.0) - self.shift;
        let side = on_screen * Vec2::new(size.x / size.y, 1.0) / crate::renderer::zoom(self);
        let to_world = self.view.inverse();
        if self.orthographic.is_some() {
            return (
                to_world.transform_point3(side.extend(0.0)),
                to_world.transform_vector3(Vec3::NEG_Z).normalize(),
            );
        }
        (to_world.w_axis.truncate(), to_world.transform_vector3(side.extend(-1.0)).normalize())
    }
}

impl Default for Camera {
    /// Shows a whole avatar that stands at the origin.
    fn default() -> Self {
        Self::look_at(Vec3::new(0.0, 0.9, 4.0), Vec3::new(0.0, 0.85, 0.0))
    }
}

/// A right-handed view matrix. Any direction works, including straight up and down.
pub(crate) fn look_at(eye: Vec3, direction: Vec3) -> Mat4 {
    let forward = direction.try_normalize().unwrap_or(Vec3::NEG_Z);
    let up = if forward.y.abs() > 0.999 { Vec3::NEG_Z * forward.y.signum() } else { Vec3::Y };
    let right = forward.cross(up).normalize();
    let up = right.cross(forward);
    let rotation = Mat4::from_cols(right.extend(0.0), up.extend(0.0), (-forward).extend(0.0), glam::Vec4::W);
    rotation.transpose() * Mat4::from_translation(-eye)
}

/// An extra light. Colors are linear, and 1 is as bright as the main light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Light {
    /// Far away, like the sun.
    Directional {
        /// Points from the avatar toward the light.
        direction: Vec3,
        #[allow(missing_docs)]
        color: [f32; 3],
    },
    /// At a place in the world. `color` is its brightness at one meter.
    Point {
        #[allow(missing_docs)]
        position: Vec3,
        #[allow(missing_docs)]
        color: [f32; 3],
    },
    /// Like `Point`, but only in a cone. Angles are measured from the middle of the cone, in
    /// radians.
    Spot {
        #[allow(missing_docs)]
        position: Vec3,
        /// Where it shines to.
        direction: Vec3,
        #[allow(missing_docs)]
        color: [f32; 3],
        /// Where it starts to fade.
        inner: f32,
        /// Where it ends. At most a quarter turn.
        outer: f32,
    },
}

/// Light that catches the avatar's edges from behind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RimLight {
    /// Linear color. Values above 1 also make the edge glow.
    pub color: [f32; 3],
    /// Width in meters. 0 turns it off.
    pub width: f32,
}

/// All light in the scene. Colors are linear.
///
/// Start from one of the moods, such as [`Lighting::SUNSET`], and change what
/// you like. [`Lighting::blend`] fades from one to another.
#[derive(Debug, Clone, PartialEq)]
pub struct Lighting {
    /// Points from the avatar toward the main light, which also casts the shadows.
    pub direction: Vec3,
    /// Main light. White at 1 shows textures in their own colors.
    pub color: [f32; 3],
    /// Soft light from above.
    pub sky: [f32; 3],
    /// Soft light from below.
    pub ground: [f32; 3],
    #[allow(missing_docs)]
    pub rim: RimLight,
    /// Up to [`Lighting::MAX_LIGHTS`] more lights. They cast shadows if
    /// [`Style::lamp_shadows`] is on.
    pub lights: Vec<Light>,
}

const fn mood(
    direction: [f32; 3],
    color: [f32; 3],
    sky: [f32; 3],
    ground: [f32; 3],
    rim: [f32; 3],
) -> Lighting {
    let direction = Vec3::new(direction[0], direction[1], direction[2]);
    Lighting { direction, color, sky, ground, rim: RimLight { color: rim, width: 0.01 }, lights: Vec::new() }
}

impl Lighting {
    /// How many extra lights are used. More are ignored.
    pub const MAX_LIGHTS: usize = 4;
    /// Neutral light from the front, for judging an avatar's own colors.
    pub const STUDIO: Self = mood([0.5, 0.9, 1.2], [0.8; 3], [0.24; 3], [0.18; 3], [0.4, 0.4, 0.45]);
    /// Clear daylight.
    pub const DAY: Self =
        mood([0.7, 1.1, 0.9], [0.86, 0.84, 0.79], [0.26, 0.29, 0.36], [0.2, 0.18, 0.17], [0.55, 0.6, 0.7]);
    /// Low, warm sun and a violet sky.
    pub const SUNSET: Self =
        mood([-1.1, 0.55, 0.7], [1.0, 0.62, 0.38], [0.22, 0.2, 0.38], [0.24, 0.12, 0.12], [1.6, 0.7, 0.3]);
    /// Dim blue light with a cyan edge.
    pub const NIGHT: Self =
        mood([0.8, 0.9, 0.7], [0.3, 0.36, 0.62], [0.08, 0.1, 0.2], [0.05, 0.05, 0.1], [0.2, 0.9, 1.4]);
    /// A small flame in front of the avatar.
    pub const CANDLE: Self =
        mood([0.35, 0.1, 1.0], [0.95, 0.5, 0.2], [0.05, 0.05, 0.1], [0.16, 0.07, 0.03], [0.25, 0.3, 0.6]);

    /// Pink and cyan city lights.
    pub fn neon() -> Self {
        let pink = Light::Directional { direction: Vec3::new(-1.5, 0.3, 0.6), color: [0.75, 0.08, 0.42] };
        let (color, sky, ground) = ([0.42, 0.38, 0.75], [0.08, 0.08, 0.2], [0.2, 0.04, 0.16]);
        Self { lights: vec![pink], ..mood([0.8, 0.7, 0.7], color, sky, ground, [0.2, 1.3, 1.9]) }
    }

    /// Fades to another lighting. 0 gives `self` and 1 gives `other`.
    pub fn blend(&self, other: &Self, amount: f32) -> Self {
        let t = amount.clamp(0.0, 1.0);
        let mix = |a: [f32; 3], b: [f32; 3]| (Vec3::from(a).lerp(b.into(), t)).to_array();
        let dim = |light: &Light, k: f32| {
            let scale = |c: [f32; 3]| c.map(|c| c * k);
            match *light {
                Light::Directional { direction, color } => {
                    Light::Directional { direction, color: scale(color) }
                }
                Light::Point { position, color } => Light::Point { position, color: scale(color) },
                Light::Spot { position, direction, color, inner, outer } => {
                    Light::Spot { position, direction, color: scale(color), inner, outer }
                }
            }
        };
        let (from, to) = (self.direction.normalize_or(Vec3::Y), other.direction.normalize_or(Vec3::Y));
        let ours = self.lights.iter().filter(|_| t < 1.0).map(|l| dim(l, 1.0 - t));
        let theirs = other.lights.iter().filter(|_| t > 0.0).map(|l| dim(l, t));
        Self {
            direction: from.lerp(to, t).try_normalize().unwrap_or(to),
            color: mix(self.color, other.color),
            sky: mix(self.sky, other.sky),
            ground: mix(self.ground, other.ground),
            rim: RimLight {
                color: mix(self.rim.color, other.rim.color),
                width: self.rim.width + (other.rim.width - self.rim.width) * t,
            },
            lights: ours.chain(theirs).collect(),
        }
    }
}

impl Default for Lighting {
    fn default() -> Self {
        Self::STUDIO
    }
}

/// A wide, soft shadow on the body, for avatars that look flat because their painted
/// shade colors are close to the lit ones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyShadow {
    /// Linear color that the shadow multiplies the avatar's own with. White has no effect.
    pub color: [f32; 3],
    /// How far its edge spreads to each side, in meters for an avatar at its normal size.
    pub softness: f32,
}

impl Default for BodyShadow {
    /// A warm, dark plum, which suits skin and most clothes.
    fn default() -> Self {
        Self { color: [0.36, 0.23, 0.31], softness: 0.016 }
    }
}

/// How the shading is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// Everything this library adds to MToon: gap-free outlines, crisp shadow
    /// edges, colored lights that keep the painted shade colors, and rim light.
    /// Off gives plain MToon as the VRM specification describes it.
    pub extras: bool,
    /// Lets the main light cast shadows.
    pub shadows: bool,
    /// Whether the head and what hangs from it, such as hair and hats, cast shadows on the head.
    /// Off keeps faces clean. Hair still shades the neck and shoulders, and whatever is more than
    /// 0.3 m from the head, such as a roof or somebody else, still shades the face.
    pub head_shadows: bool,
    /// Darkens neck, skin and clothes where the main light does not reach, on top of
    /// their own shade colors. Head and hair stay as they are. Needs `shadows`.
    /// The soft edges of cut-out fur, hair and clothes also become cleaner, so fur can
    /// look a little fuller.
    pub body_shadow: Option<BodyShadow>,
    /// Whether [`Light::Point`] and [`Light::Spot`] cast shadows. Off by default. Needs a
    /// [`Quality`] above `Low`, and is not used in the picture of another engine.
    ///
    /// Each lamp takes a shadow map, which is 2 MB at `Quality::Medium`. A `Point` that shines on
    /// a room, or is too close to an avatar to see it whole, takes six, and then the maps of all
    /// lamps have half the width, so 0.5 MB each. A lampshade around the lamp keeps its light in,
    /// unless [`Model::set_casts_shadow`](crate::Model::set_casts_shadow) says otherwise.
    pub lamp_shadows: bool,
    /// How much to darken rooms and props where an avatar or a small prop touches or
    /// nearly touches them, from 0 to 1. Without it, feet and cups seem to float.
    /// Up to 32 props under 0.8 m wide count, those that look largest first.
    pub contact_shadows: f32,
    /// How far the edges of shadows on rooms and props are spread, in meters. 0 is as
    /// crisp as the shadow map allows.
    pub room_shadow_softness: f32,
    /// How much to calm the shading on faces, from 0 to 1. Hides the blotches
    /// that noses and cheeks cause. Needs `extras`.
    pub soft_face: f32,
    /// Thinnest and thickest outline, in pixels. Needs `extras`.
    pub outline_pixels: (f32, f32),
    /// Lets bright colors roll off and keep their hue, instead of clipping to white.
    pub protect_highlights: bool,
    /// Exposure of a film-like color curve with more contrast, instead of
    /// `protect_highlights`. It is the ACES curve as fitted by Stephen Hill, made
    /// brighter as is common on the web, and 1 is its normal exposure. It changes all colors of avatars and props.
    pub film: Option<f32>,
    /// Whether [`Lighting`] is in the units of physically based renderers: white light shows
    /// textures in their own colors at a brightness of π instead of 1. Applies to all lights, but
    /// not to the rim light. The moods get dark with it.
    pub physical_lights: bool,
    /// Mixes see-through parts and smooth edges after encoding the colors, as web viewers do, instead of
    /// in linear light. Blush, lashes and soft hair then look exactly as strong as there. Off by
    /// default, because linear light is how real layers mix. Not used for
    /// [`Renderer::draw`](crate::Renderer::draw), and what a [`Layer`](crate::Layer) draws must then be encoded too.
    pub web_mixing: bool,
}

impl Style {
    /// Plain MToon, as close to other VRM viewers as possible.
    pub const PLAIN: Self = Self {
        extras: false,
        shadows: false,
        head_shadows: true,
        body_shadow: None,
        lamp_shadows: false,
        contact_shadows: 0.0,
        room_shadow_softness: 0.0,
        soft_face: 0.0,
        outline_pixels: (0.0, f32::MAX),
        protect_highlights: false,
        film: None,
        physical_lights: false,
        web_mixing: false,
    };
    /// For apps that show avatars with the usual web libraries and should keep their look. Copy the
    /// lights with their numbers, and set [`Glow::strength`] to 0. If the app has an ACES film curve,
    /// its exposure goes into `film`. If it has shadows, turn on `shadows`.
    pub const WEB: Self = Self { physical_lights: true, ..Self::PLAIN };
}

impl Default for Style {
    fn default() -> Self {
        Self {
            extras: true,
            shadows: true,
            head_shadows: true,
            body_shadow: None,
            lamp_shadows: false,
            contact_shadows: 0.7,
            room_shadow_softness: 0.02,
            soft_face: 0.85,
            outline_pixels: (0.5, 4.0),
            protect_highlights: true,
            film: None,
            physical_lights: false,
            web_mixing: false,
        }
    }
}

/// Light that spreads from very bright places. It works over a transparent
/// background too.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glow {
    /// 0 turns it off.
    pub strength: f32,
    /// Only what is brighter than this glows. Lit surfaces stay below 1.4, so by
    /// default only emission, rim light and matcaps glow.
    pub threshold: f32,
}

impl Default for Glow {
    fn default() -> Self {
        Self { strength: 0.12, threshold: 1.45 }
    }
}

/// What is behind the avatars. Colors are linear.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Background {
    /// Nothing, for see-through windows and overlays.
    #[default]
    Transparent,
    /// One color.
    Color([f32; 3]),
    /// From top to bottom.
    Gradient([f32; 3], [f32; 3]),
    /// The picture from [`crate::Renderer::set_picture`]. Black until there is one.
    Picture,
}

/// Everything about a picture except the avatars.
#[derive(Debug, Clone, PartialEq, Default)]
#[allow(missing_docs)]
pub struct Scene {
    pub camera: Camera,
    pub lighting: Lighting,
    pub style: Style,
    pub glow: Glow,
    pub background: Background,
    /// The avatar whose eyes the camera is at, as its place in the list of avatars. Its head and
    /// what hangs from it are left out of this picture, as the file says in
    /// [`oxivrm::Vrm::first_person`], but not out of its shadow. Leave it `None` for mirrors and
    /// other cameras. [`Camera::from_eyes`] finds the place.
    pub first_person: Option<usize>,
}

/// How much GPU time and memory to spend. The look stays the same; edges,
/// shadows and textures get finer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    /// No smooth edges, shadows, rim light or glow, and compressed textures up to 1024 pixels.
    Low,
    /// Smooth edges, 1024-pixel shadows, and compressed textures up to 2048 pixels.
    #[default]
    Medium,
    /// Smooth edges, 2048-pixel shadows, and textures in full size without compression.
    High,
}

impl Quality {
    pub(crate) fn samples(self) -> u32 {
        if self == Self::Low { 1 } else { 4 }
    }

    pub(crate) fn shadow_size(self) -> u32 {
        match self {
            Self::Low => 1,
            Self::Medium => 1024,
            Self::High => 2048,
        }
    }

    pub(crate) fn texture_size(self) -> u32 {
        match self {
            Self::Low => 1024,
            Self::Medium => 2048,
            Self::High => u32::MAX,
        }
    }
}
