//! VRM avatars in [Bevy](https://bevy.org), with [`oxivrm`] and its own renderer.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use oxivrm_bevy::{Avatar, AvatarPlugin, Motion, Preset, Vrm};
//!
//! fn main() {
//!     App::new()
//!         .add_plugins((DefaultPlugins, AvatarPlugin::default()))
//!         .add_systems(Startup, setup)
//!         .add_systems(Update, smile)
//!         .run();
//! }
//!
//! fn setup(mut commands: Commands, assets: Res<AssetServer>) {
//!     commands.spawn((Avatar(assets.load("avatar.vrm")), Motion(assets.load("idle.vrma"))));
//!     commands.spawn((Camera3d::default(), Transform::from_xyz(0.0, 1.4, 2.0)));
//!     commands.spawn((
//!         DirectionalLight { shadow_maps_enabled: true, ..default() },
//!         Transform::from_xyz(1.0, 2.0, 2.0).looking_at(Vec3::ZERO, Vec3::Y),
//!     ));
//! }
//!
//! fn smile(mut avatars: Query<&mut Vrm, Added<Vrm>>) {
//!     for mut vrm in &mut avatars {
//!         vrm.expressions.set(Preset::Happy, 0.7);
//!     }
//! }
//! ```
//!
//! Avatars are drawn straight into Bevy's own picture, with its depth. They hide other
//! objects and are hidden by them, at every pixel. They cast shadows into Bevy's shadow
//! maps, and Bevy's objects shade them.

mod asset;
mod avatar;
mod light;
mod render;

use bevy::{
    app::{App, Plugin},
    asset::AssetApp,
    ecs::prelude::*,
    math::Vec3,
};
pub use oxivrm::{self, Bone, Mount, Preset};
pub use oxivrm_wgpu::{self, BodyShadow, Light, Lighting, Quality, RimLight, Style, Surroundings};

pub use asset::{AvatarFile, FileError, MotionFile};
pub use avatar::{Animator, Avatar, AvatarSystems, Drawn, FirstPerson, Held, Motion, SelfDriven, Vrm};

/// Adds avatars to an app. Put it after Bevy's `DefaultPlugins`.
#[derive(Debug, Clone, Copy, Default)]
pub struct AvatarPlugin {
    /// How much GPU time and memory to spend on textures and shadows. How smooth edges are is up
    /// to Bevy's `Msaa`.
    pub quality: Quality,
    /// Makes many avatars cheaper: distant ones get simpler meshes and move less often. The
    /// difference is about half a pixel. Loading takes a little longer.
    #[cfg(feature = "crowds")]
    pub crowds: bool,
}

impl Plugin for AvatarPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<AvatarFile>()
            .init_asset::<MotionFile>()
            .init_asset_loader::<asset::AvatarLoader>()
            .init_asset_loader::<asset::MotionLoader>()
            .init_resource::<AvatarLook>();
        avatar::build(app, *self);
        render::build(app, *self);
    }
}

/// Where the light on avatars comes from.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum LightSource {
    /// Bevy's lights. The brightest directional light is the main one, and the strongest four of
    /// the others are added.
    #[default]
    World,
    /// Always the same light, whatever the world looks like.
    Fixed(Lighting),
}

/// How all avatars look. Change this resource at any time.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct AvatarLook {
    /// The shading. `protect_highlights`, `film` and everything about rooms are not used, because
    /// Bevy finishes the picture.
    pub style: Style,
    /// Where the light comes from.
    pub light: LightSource,
    /// Multiplies the light of the world on avatars.
    pub brightness: f32,
    /// How bright the light of the world may get on avatars. At 1, textures show in their own
    /// colors in full light. A bright sun would wash out toon shading.
    pub brightest: f32,
    /// Light on the edges, which gets darker together with the world.
    pub rim: RimLight,
    /// What metal and leather reflect, which gets darker together with the world. Cel-shaded parts
    /// don't need it. For example `Surroundings::studio(device.wgpu_device(), &queue)`, with
    /// Bevy's resources `RenderDevice` and `RenderQueue`.
    pub surroundings: Option<Surroundings>,
}

impl Default for AvatarLook {
    fn default() -> Self {
        Self {
            style: Style::default(),
            light: LightSource::World,
            brightness: 1.0,
            brightest: 1.0,
            rim: Lighting::STUDIO.rim,
            surroundings: None,
        }
    }
}

/// The two libraries use different versions of the same math types.
pub(crate) fn vec3(v: Vec3) -> oxivrm::glam::Vec3 {
    oxivrm::glam::Vec3::from_array(v.to_array())
}

pub(crate) fn mat4(m: bevy::math::Mat4) -> oxivrm::glam::Mat4 {
    oxivrm::glam::Mat4::from_cols_array(&m.to_cols_array())
}
