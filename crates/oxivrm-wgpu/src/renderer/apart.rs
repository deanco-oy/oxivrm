//! Avatars alone in textures, for a picture that another engine makes on the same device.

use super::*;

/// The textures keep a size as long as they are at most this many times larger than needed.
const ROOMY: u32 = 2;
/// Their sides are a multiple of this, so that they rarely change when somebody moves.
const STEP: u32 = 64;
/// Room for soft edges and outlines, in pixels.
const MARGIN: f32 = 4.0;

/// The part of a picture that avatars cover, from [`Renderer::render_apart`]. The textures belong
/// to the renderer. They change with the next picture, and may then be others.
#[derive(Clone, Copy)]
pub struct Apart<'a> {
    /// Linear light, multiplied by the opacity.
    pub color: &'a TextureView,
    /// `Depth32Float`, 1 at the camera's `near` and 0 where there is nothing. Outlines and
    /// see-through parts are not in it.
    pub depth: &'a TextureView,
    /// Where its top left corner is in the whole picture, in pixels.
    pub origin: (u32, u32),
    /// The size of both textures.
    pub size: (u32, u32),
    /// Whether no avatar is in the picture.
    pub is_empty: bool,
    /// `None` without shadows.
    pub shadow: Option<ApartShadow<'a>>,
}

/// The avatars as [`Lighting::direction`] sees them.
#[derive(Clone, Copy)]
pub struct ApartShadow<'a> {
    /// 0 is close to the light and 1 is empty.
    pub depth: &'a TextureView,
    /// From the world to the clip space of the texture.
    pub matrix: Mat4,
    /// The corners of the part that is not empty, from 0 at the top left to 1.
    pub part: (Vec2, Vec2),
}

/// The part of a square shadow map with `side` pixels that boxes cover.
pub(super) fn lit_part(boxes: impl Iterator<Item = Bounds>, view_proj: Mat4, side: u32) -> (Vec2, Vec2) {
    let (mut low, mut high) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
    for corner in boxes.flat_map(corners) {
        let place = view_proj.project_point3(corner).truncate() * Vec2::new(0.5, -0.5) + 0.5;
        if !place.is_finite() {
            return (Vec2::ZERO, Vec2::ONE);
        }
        (low, high) = (low.min(place), high.max(place));
    }
    let margin = MARGIN / side as f32;
    let (low, high) = ((low - margin).max(Vec2::ZERO), (high + margin).min(Vec2::ONE));
    if low.cmplt(high).all() { (low, high) } else { (Vec2::ZERO, Vec2::ZERO) }
}

/// A part of a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cut {
    pub origin: (u32, u32),
    pub size: (u32, u32),
}

impl Cut {
    /// The part that boxes cover. `now` is the size of the textures that there already are.
    pub fn around(boxes: &[Bounds], view_proj: Mat4, whole: (u32, u32), now: Option<(u32, u32)>) -> Self {
        let points = boxes.iter().flat_map(|b| corners(*b)).map(|c| view_proj * c.extend(1.0));
        let (mut low, mut high) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
        let all = Vec2::new(whole.0 as f32, whole.1 as f32);
        for point in points {
            // Next to or behind the camera, corners say nothing about the picture.
            if !point.is_finite() || point.w < 1e-3 || point.z > point.w {
                return Self { origin: (0, 0), size: whole };
            }
            let place = (point.truncate().truncate() / point.w * Vec2::new(0.5, -0.5) + 0.5) * all;
            (low, high) = (low.min(place), high.max(place));
        }
        let (low, high) = ((low - MARGIN).max(Vec2::ZERO), (high + MARGIN).min(all));
        let is_there = low.cmplt(high).all();
        let (low, high) = if is_there { (low.floor(), high.ceil()) } else { (Vec2::ZERO, Vec2::ONE) };
        let needed = (high.x - low.x, high.y - low.y);
        let fits = |now: u32, needed: f32, whole: u32| {
            now <= whole && now as f32 >= needed && now <= (needed as u32).next_multiple_of(STEP) * ROOMY
        };
        let size = match now {
            Some(now) if fits(now.0, needed.0, whole.0) && fits(now.1, needed.1, whole.1) => now,
            _ => (
                (needed.0 as u32).next_multiple_of(STEP).min(whole.0),
                (needed.1 as u32).next_multiple_of(STEP).min(whole.1),
            ),
        };
        let origin = ((low.x as u32).min(whole.0 - size.0), (low.y as u32).min(whole.1 - size.1));
        Self { origin, size }
    }

    /// From the clip space of the whole picture to that of this part.
    pub fn matrix(&self, whole: (u32, u32)) -> Mat4 {
        let part = |whole: u32, from: u32, size: u32| {
            let scale = whole as f32 / size as f32;
            (scale, scale - 1.0 - 2.0 * from as f32 / size as f32)
        };
        let (x, right) = part(whole.0, self.origin.0, self.size.0);
        let (y, down) = part(whole.1, self.origin.1, self.size.1);
        Mat4::from_translation(Vec3::new(right, -down, 0.0)) * Mat4::from_scale(Vec3::new(x, y, 1.0))
    }
}

impl Renderer {
    /// Lets [`Renderer::prepare_for`] prepare what [`Renderer::render_apart`] needs, before its first
    /// call.
    pub fn prepare_apart(&mut self) {
        self.is_apart = true;
    }

    /// Draws the avatars into textures of their own, for an engine that puts them into its picture
    /// and uses the same `device`, so that nothing has to be copied. Only the part of the picture
    /// that they cover is drawn. `size` is the size of the whole picture, and the camera should be
    /// the one of the engine.
    ///
    /// The engine also gets their depth, to hide them behind its own objects, and what the main
    /// light sees of them, to let them cast shadows. The background, glow, the film curve and
    /// highlight protection are not used, because the engine finishes the picture.
    #[allow(clippy::too_many_arguments)]
    pub fn render_apart(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        scene: &Scene,
        avatars: &[&Avatar],
        props: &[&Model],
    ) -> Option<Apart<'_>> {
        self.is_apart = true;
        let cut = self.render_all(device, queue, None, size, scene, avatars, props, None);
        let targets = self.targets.as_ref()?;
        let shadow = self.shown_shadow.map(|(far, matrix, part)| {
            let far_map = self.far_map.as_ref().filter(|_| far);
            ApartShadow { depth: far_map.unwrap_or(&self.shadow_map), matrix, part }
        });
        Some(Apart {
            color: &targets.color,
            depth: targets.scene_depth.as_ref()?,
            origin: cut?.origin,
            size: targets.size,
            is_empty: self.shown_nobody,
            shadow,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_shows_the_same_place_at_the_same_pixel() {
        let camera = Camera::look_at(Vec3::new(1.0, 1.5, 3.0), Vec3::new(0.4, 1.0, 0.0));
        let whole = (1280, 720);
        let view_proj = camera.view_projection(whole);
        let body = (Vec3::new(-0.3, 0.0, -0.2), Vec3::new(0.3, 1.6, 0.2));
        let cut = Cut::around(&[body], view_proj, whole, None);
        assert!(cut.size.0 < whole.0 / 2, "{cut:?}");
        assert_eq!(cut.size.0 % STEP, 0);
        let pixel = |matrix: Mat4, size: (u32, u32), point: Vec3| {
            let clip = matrix.project_point3(point);
            Vec2::new((clip.x + 1.0) * size.0 as f32, (1.0 - clip.y) * size.1 as f32) * 0.5
        };
        for corner in corners(body) {
            let full = pixel(view_proj, whole, corner);
            let part = pixel(cut.matrix(whole) * view_proj, cut.size, corner);
            let origin = Vec2::new(cut.origin.0 as f32, cut.origin.1 as f32);
            assert!((part + origin - full).length() < 0.01, "{part} {full}");
            let inside = part.cmpge(Vec2::ZERO).all() && part.y <= cut.size.1 as f32 + 0.01;
            // The feet are below this picture.
            assert!(inside || full.y > whole.1 as f32);
        }
        // Small movements keep the textures, large ones don't.
        let moved = (body.0 + 0.005, body.1 - 0.02);
        assert_eq!(Cut::around(&[moved], view_proj, whole, Some(cut.size)).size, cut.size);
        let closer = Cut::around(&[(body.0 * 3.0, body.1 * 1.5)], view_proj, whole, Some(cut.size));
        assert!(closer.size.0 > cut.size.0);
        // Whoever stands around the camera needs all of the picture.
        let around = (Vec3::splat(-5.0), Vec3::splat(5.0));
        assert_eq!(Cut::around(&[around], view_proj, whole, None).size, whole);
        // From the side, only the middle of a map for something larger is used.
        let light = Mat4::from_scale(Vec3::new(0.5, 0.5, -0.1));
        let (low, high) = lit_part([body].into_iter(), light, 2048);
        assert!((low - Vec2::new(0.425, 0.1)).abs().max_element() < 0.003, "{low}");
        assert!((high - Vec2::new(0.575, 0.5)).abs().max_element() < 0.003, "{high}");
        assert_eq!(lit_part([].into_iter(), light, 2048), (Vec2::ZERO, Vec2::ZERO));
        // Nobody needs next to nothing.
        assert_eq!(Cut::around(&[], view_proj, whole, None).size, (STEP, STEP));
    }
}
