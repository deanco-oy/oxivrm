//! Decides which avatars are drawn, and how finely.

use std::sync::atomic::{AtomicU32, Ordering};

use glam::{Mat4, Vec3};

use crate::{
    Avatar, Camera,
    prop::{Bounds, corners, transformed},
    renderer::zoom,
    room::{ShadowView, overlaps, overlaps_hull},
    scene,
};

/// How far off a simpler mesh may be, in pixels.
pub(crate) const TOLERANCE: f32 = 0.5;
/// Outlines measured in screen height, and those that are kept from getting too thin, reach a
/// little farther than the avatar.
const EDGE: f32 = 1.03;
/// The widest space that one shadow map may cover while all avatars fit, in meters. Beyond that,
/// shadows on faces would get coarse.
const SHARP: f32 = 6.0;
/// How far shadows are followed, in meters.
const SHADOW_LENGTH: f32 = 40.0;

/// The longest step of an avatar's movement, in seconds.
const LONGEST_STEP: f32 = 0.1;
/// A step may always take as long as a movement of this speed, in meters per second, needs for a
/// pixel.
pub(crate) const SPEED: f32 = 0.5;
/// The same for an avatar that hardly moves. It may start to move fast at any time.
const SLOW: f32 = 0.1;
/// How far an avatar may move in one step, in pixels.
const STRIDE: f32 = 0.5;

/// An avatar and the mesh level to draw it with.
#[derive(Clone, Copy)]
pub(crate) struct Shown<'a> {
    pub avatar: &'a Avatar,
    pub level: usize,
    /// Whether the picture is taken through its own eyes.
    pub own: bool,
}

pub(crate) struct Crowd<'a> {
    /// Those in the picture.
    pub seen: Vec<Shown<'a>>,
    /// Those whose shadow may be in the picture.
    pub casters: Vec<Shown<'a>>,
}

impl<'a> Crowd<'a> {
    /// `light` is the direction to the light, or `None` without shadows. `floor` says
    /// whether something other than avatars can show shadows. `wearer` is the avatar whose eyes
    /// the camera is at.
    pub fn new(
        avatars: &[&'a Avatar],
        camera: &Camera,
        size: (u32, u32),
        light: Option<Vec3>,
        floor: bool,
        wearer: Option<usize>,
    ) -> Self {
        let view = camera.view_projection(size);
        let view = Mat4::from_diagonal(Vec3::new(1.0 / EDGE, 1.0 / EDGE, 1.0).extend(1.0)) * view;
        let all = avatars.iter().enumerate().map(|(i, &avatar)| {
            let level = avatar.level_for(TOLERANCE * meters_per_pixel(avatar.bounds, camera, size));
            Shown { avatar, level, own: wearer == Some(i) }
        });
        let all: Vec<_> = all.collect();
        // Something that cannot be measured is always drawn.
        let finite = |s: &Shown| s.avatar.reach.0.is_finite() && s.avatar.reach.1.is_finite();
        let is_seen = |s: &Shown| !finite(s) || overlaps(view, s.avatar.reach);
        let mut seen: Vec<_> = all.iter().copied().filter(is_seen).collect();
        // Whoever is in front hides others, which then need no shading.
        let far = |s: &Shown| -camera.view.transform_point3((s.avatar.bounds.0 + s.avatar.bounds.1) * 0.5).z;
        seen.sort_by(|a, b| far(a).total_cmp(&far(b)));
        let Some(light) = light else { return Self { seen, casters: Vec::new() } };
        let light = light.normalize_or(Vec3::Y);
        let from_light = scene::look_at(Vec3::ZERO, -light);
        let lit = |s: &Shown| transformed(s.avatar.reach, from_light);
        let receivers: Vec<Bounds> = seen.iter().map(lit).collect();
        let casts = |s: &Shown| {
            if !finite(s) {
                return true;
            }
            if floor {
                let corners = corners(s.avatar.reach);
                let far = corners.map(|c| c - light * SHADOW_LENGTH);
                return overlaps_hull(view, corners.into_iter().chain(far));
            }
            let (low, high) = lit(s);
            // The light looks along -Z, so whatever is behind has a lower z.
            receivers.iter().any(|r| {
                r.0.x <= high.x && low.x <= r.1.x && r.0.y <= high.y && low.y <= r.1.y && r.0.z <= high.z
            })
        };
        // Its shadow still has a head.
        let casters = all.iter().filter(|s| casts(s)).map(|s| Shown { own: false, ..*s }).collect();
        Self { seen, casters }
    }

    /// The avatars that the fine shadow map is for, or `None` if it can cover everybody. In a
    /// larger crowd, those are the ones closest to the camera.
    pub fn closest(&self, all: &[Bounds], camera: &Camera, light: Vec3) -> Option<Vec<Bounds>> {
        if all.len() < 2 || self.seen.is_empty() || ShadowView::around(all, light).extent <= SHARP {
            return None;
        }
        let eye = camera.view.inverse().w_axis.truncate();
        let far = |b: &Bounds| eye.distance_squared(eye.clamp(b.0.min(b.1), b.0.max(b.1)));
        let mut seen: Vec<Bounds> = self.seen.iter().map(|s| s.avatar.bounds).collect();
        seen.sort_by(|a, b| far(a).total_cmp(&far(b)));
        let fits = |count: &usize| ShadowView::around(&seen[..*count], light).extent <= SHARP;
        let count = (2..=seen.len()).take_while(fits).last().unwrap_or(1);
        seen.truncate(count);
        Some(seen)
    }

    /// Where everybody is who shows or casts a shadow.
    pub fn bounds(&self) -> Vec<Bounds> {
        self.seen.iter().chain(&self.casters).map(|s| s.avatar.bounds).collect()
    }
}

/// The same avatars, as fine as a shadow map with pixels of `texel` meters can show.
pub(crate) fn coarser<'a>(casters: &[Shown<'a>], texel: f32) -> Vec<Shown<'a>> {
    let coarser = |s: &Shown<'a>| Shown { level: s.level.max(s.avatar.level_for(TOLERANCE * texel)), ..*s };
    casters.iter().map(coarser).collect()
}

/// How large a pixel is at the nearest point of a box.
pub(crate) fn meters_per_pixel(bounds: Bounds, camera: &Camera, size: (u32, u32)) -> f32 {
    if camera.orthographic.is_some() {
        return 2.0 / (zoom(camera) * size.1 as f32);
    }
    let nearest = corners(bounds).map(|c| -camera.view.transform_point3(c).z).into_iter();
    let nearest = nearest.fold(f32::INFINITY, f32::min).max(0.0);
    2.0 * nearest / (zoom(camera) * size.1 as f32)
}

/// How large a pixel of a square map is at the nearest point of a box.
pub(crate) fn meters_per_map_pixel(bounds: Bounds, view_proj: Mat4, size: u32) -> f32 {
    let nearest = corners(bounds).map(|c| (view_proj * c.extend(1.0)).w).into_iter();
    let nearest = nearest.fold(f32::INFINITY, f32::min).max(0.0);
    2.0 * nearest / (view_proj.row(0).truncate().length() * size.max(1) as f32)
}

/// How many seconds may pass until the avatar has to move.
pub(crate) fn step(avatar: &Avatar, camera: &Camera, size: (u32, u32)) -> f32 {
    let size = (size.0.max(1), size.1.max(1));
    // A little more than the picture, for avatars that are about to walk into it.
    let wider = Mat4::from_diagonal(Vec3::new(0.7, 0.7, 1.0).extend(1.0));
    let (low, high) = avatar.reach;
    if low.is_finite() && high.is_finite() && !overlaps(wider * camera.view_projection(size), avatar.reach) {
        return LONGEST_STEP;
    }
    let speed = (avatar.speed / STRIDE).clamp(SLOW, SPEED);
    (meters_per_pixel(avatar.bounds, camera, size) / speed).min(LONGEST_STEP)
}

/// Spreads the steps of avatars over the frames, so that they do not all fall into the same one.
pub(crate) fn head_start() -> f32 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    (NEXT.fetch_add(1, Ordering::Relaxed) as f32 * 0.618_034).fract() * LONGEST_STEP
}
