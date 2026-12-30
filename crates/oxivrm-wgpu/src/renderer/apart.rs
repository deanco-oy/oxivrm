//! Avatars alone in textures, for a picture that another engine makes on the same device.

use glam::UVec2;

use super::*;

/// The textures keep a size as long as they are at most this many times larger than needed.
const ROOMY: u32 = 2;
/// A side that has become too short gets this part of its length on top.
const GROWTH: u32 = 4;
/// Their sides are a multiple of this, so that they rarely change when somebody moves.
const STEP: u32 = 64;
/// Room for soft edges, in pixels.
const MARGIN: f32 = 4.0;

/// The part of a picture that avatars cover, from [`Renderer::render_apart`]. The textures belong
/// to the renderer. They change with the next picture of the same view, and may then be others. In browsers, the old
/// ones then stop working, so take these again after each picture.
#[derive(Clone, Copy)]
pub struct Apart<'a> {
    /// `Rgba16Float`, or `Rgba8Unorm` after [`Renderer::clamp_apart_colors`]. Linear light, multiplied by the
    /// opacity. With `is_encoded`, sRGB colors instead: divide them by the opacity before you turn them into
    /// linear light.
    pub color: &'a TextureView,
    /// As [`Style::web_mixing`](crate::Style::web_mixing) says.
    pub is_encoded: bool,
    /// Whether the film curve of [`Renderer::film_apart_colors`] is in the colors, so that you must not
    /// apply it again.
    pub has_film: bool,
    /// `Depth32Float`, 1 at the camera's `near` and 0 where there is nothing. Outlines and
    /// see-through parts are not in it.
    pub depth: &'a TextureView,
    /// What has to be copied to `depth` first, after [`Renderer::leave_apart_depth`]: the depth of the
    /// picture with several samples per pixel. Outlines are in it.
    #[doc(hidden)]
    pub depth_source: Option<&'a TextureView>,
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
    /// 0 is close to the light and 1 is empty. It is only drawn anew when an avatar has moved
    /// enough to see it, or something else has changed.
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
    /// The part that boxes cover, and `outline` pixels around them. `now` is the size of the
    /// textures that there already are. With `like_whole`, pixels are the same as in the whole
    /// picture, but the part is a little larger.
    pub fn around(
        boxes: &[Bounds],
        view_proj: Mat4,
        whole: (u32, u32),
        now: Option<(u32, u32)>,
        outline: f32,
        like_whole: bool,
    ) -> Self {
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
        let margin = MARGIN + outline;
        let (low, high) = ((low - margin).max(Vec2::ZERO), (high + margin).min(all));
        let is_there = low.cmplt(high).all();
        let (low, high) =
            if is_there { (low.as_uvec2(), high.ceil().as_uvec2()) } else { (UVec2::ZERO, UVec2::ONE) };
        let fits = |now: u32, needed: u32, whole: u32| {
            now <= whole && (needed..=needed.next_multiple_of(STEP) * ROOMY).contains(&now)
        };
        if !like_whole {
            let needed = high - low;
            let tight = |needed: u32, whole: u32| needed.next_multiple_of(STEP).min(whole);
            let now = now.filter(|now| fits(now.0, needed.x, whole.0) && fits(now.1, needed.y, whole.1));
            let size = now.unwrap_or((tight(needed.x, whole.0), tight(needed.y, whole.1)));
            return Self { origin: (low.x.min(whole.0 - size.0), low.y.min(whole.1 - size.1)), size };
        }
        // One side after the other: where it begins, and its size.
        let side = |low: u32, high: u32, whole: u32, now: Option<u32>| {
            // GPUs draw in blocks. Parts that begin with one get the same pixels as the whole picture
            // even where surfaces touch.
            let from = low / STEP * STEP;
            let needed = high - from;
            if let Some(now) = now.filter(|now| fits(*now, needed, whole)) {
                return (from.min(whole - now), now);
            }
            // Whoever comes closer soon needs more, and new textures take time.
            let grows = now.is_some_and(|now| now < needed);
            let roomy = if grows { needed + needed / GROWTH } else { needed };
            (from, roomy.next_multiple_of(STEP).min(whole - from))
        };
        let (x, width) = side(low.x, high.x, whole.0, now.map(|now| now.0));
        let (y, height) = side(low.y, high.y, whole.1, now.map(|now| now.1));
        Self { origin: (x, y), size: (width, height) }
    }

    /// Turns places in the whole picture into places in this part: scale and offset, where 1 is the
    /// size of either.
    pub fn place(&self, whole: (u32, u32)) -> Vec4 {
        let scale = Vec2::new(whole.0 as f32 / self.size.0 as f32, whole.1 as f32 / self.size.1 as f32);
        let offset =
            Vec2::new(self.origin.0 as f32 / self.size.0 as f32, self.origin.1 as f32 / self.size.1 as f32);
        Vec4::new(scale.x, scale.y, -offset.x, -offset.y)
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

    /// Lets [`Renderer::render_apart`] leave its depth in a texture with several samples per pixel when it
    /// can. That spares drawing the avatars once more, but only WebGL can copy such a texture, and only
    /// when asked directly. For oxivrm-web, which does so.
    #[doc(hidden)]
    pub fn leave_apart_depth(&mut self, leave: bool) {
        self.leaves_depth = leave;
    }

    /// Whether your picture shows colors above 1 like 1, because it has no film curve or glow. Then
    /// [`Renderer::render_apart`] can save time and memory: with
    /// [`Style::web_mixing`](crate::Style::web_mixing), [`Apart::color`] is `Rgba8Unorm` as long as there are
    /// no props. Off by default. Say so before [`Renderer::prepare_for`].
    pub fn clamp_apart_colors(&mut self, clamps: bool) {
        self.clamps = clamps;
    }

    /// The exposure of the film curve that your picture has, if it is the one of
    /// [`Style::film`](crate::Style::film). Where [`Renderer::clamp_apart_colors`] makes the colors smaller,
    /// they then get the curve while avatars are drawn, before see-through parts are mixed, as web viewers
    /// do. [`Apart::has_film`] says whether they have it.
    pub fn film_apart_colors(&mut self, exposure: Option<f32>) {
        self.apart_film = exposure;
    }

    /// Chooses which of several views of the same moment [`Renderer::render_apart`] draws next, such as 0 and then 1
    /// of 2 for the eyes in a headset. Each view has textures of its own, so an [`Apart`] stays as it is while
    /// the others are drawn, and avatars and shadow maps are not made anew for each. Without this there is one
    /// view. Those from `count` on are freed.
    pub fn choose_apart_view(&mut self, view: usize, count: usize) {
        self.other_targets.resize_with(count.max(view + 1), || None);
        if view == self.apart_view {
            return;
        }
        let chosen = self.other_targets[view].take().filter(|t| t.age == self.targets_age);
        let last = std::mem::replace(&mut self.targets, chosen);
        if let Some(place) = self.other_targets.get_mut(self.apart_view) {
            *place = last;
        }
        self.apart_view = view;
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
            is_encoded: scene.style.web_mixing,
            has_film: targets.format == SMALL_COLOR && self.apart_film.is_some(),
            depth: targets.scene_depth.as_ref()?,
            depth_source: self.left_depth.then_some(&targets.depth),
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
        let cut = Cut::around(&[body], view_proj, whole, None, 0.0, true);
        assert!(cut.size.0 < whole.0 / 2, "{cut:?}");
        // An engine gets the smallest part, wherever it begins.
        let least = Cut::around(&[body], view_proj, whole, None, 0.0, false);
        assert!(least.size.0 <= cut.size.0 && least.origin.0 >= cut.origin.0, "{least:?}");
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
        assert_eq!(Cut::around(&[moved], view_proj, whole, Some(cut.size), 0.0, true).size, cut.size);
        let closer =
            Cut::around(&[(body.0 * 3.0, body.1 * 1.5)], view_proj, whole, Some(cut.size), 0.0, true);
        assert!(closer.size.0 > cut.size.0);
        // Whoever stands around the camera needs all of the picture.
        let around = (Vec3::splat(-5.0), Vec3::splat(5.0));
        assert_eq!(Cut::around(&[around], view_proj, whole, None, 0.0, true).size, whole);
        // From the side, only the middle of a map for something larger is used.
        let light = Mat4::from_scale(Vec3::new(0.5, 0.5, -0.1));
        let (low, high) = lit_part([body].into_iter(), light, 2048);
        assert!((low - Vec2::new(0.425, 0.1)).abs().max_element() < 0.003, "{low}");
        assert!((high - Vec2::new(0.575, 0.5)).abs().max_element() < 0.003, "{high}");
        assert_eq!(lit_part([].into_iter(), light, 2048), (Vec2::ZERO, Vec2::ZERO));
        // Nobody needs next to nothing.
        assert_eq!(Cut::around(&[], view_proj, whole, None, 0.0, true).size, (STEP, STEP));
    }
}
