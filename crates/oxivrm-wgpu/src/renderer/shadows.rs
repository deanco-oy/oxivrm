//! Decides when the shadow maps have to be drawn anew.
//!
//! An avatar that stands moves less than a pixel of its shadow map from one picture to the next.
//! Drawing all its triangles into the map each time would only cost power.

use super::*;
use crate::avatar::Cast;

/// How far the fastest part of an avatar may move until its shadow follows, in pixels of the map. The
/// shadow's soft edge is wider. It is never more than a pixel of the picture, so that shadows move as
/// smoothly as everything else also when the camera is close.
const REACH: f32 = 2.0;
/// After so many pictures without any movement, the shadow gets exactly where it belongs.
const SETTLED: u32 = 8;

/// What the shadow maps hold.
#[derive(Debug, PartialEq)]
pub(super) struct Kept {
    pub near: ShadowView,
    pub far: Option<ShadowView>,
    direction: Vec3,
    /// Those in the first map, then those in the second, with their mesh levels.
    casters: Vec<(Cast, usize)>,
    /// How far everybody had moved in the picture before, together.
    way: f64,
    /// For how many pictures nobody has moved.
    still: u32,
}

impl Kept {
    /// What the maps would hold now.
    pub fn new<'a>(
        near: ShadowView,
        far: Option<ShadowView>,
        direction: Vec3,
        casters: impl Iterator<Item = &'a Shown<'a>>,
    ) -> Self {
        let casters: Vec<_> = casters.map(|s| (s.avatar.cast, s.level)).collect();
        let way = casters.iter().map(|(cast, _)| cast.way).sum();
        Self { near, far, direction, casters, way, still: 0 }
    }

    /// Whether the maps of the picture before are good enough. `pixel` is the size of the smallest one of
    /// the picture at any avatar, in meters. Then this becomes what they hold.
    pub fn can_stay(&mut self, before: Self, size: f32, pixel: f32) -> bool {
        let still = if self.way == before.way { before.still.saturating_add(1) } else { 0 };
        let is_exact = self.casters == before.casters;
        let same = |((now, level), (then, old)): (&(Cast, usize), &(Cast, usize))| {
            let far = f64::from((REACH * self.near.extent / size).min(pixel));
            (now.id, now.look, level) == (then.id, then.look, old) && now.way - then.way <= far
        };
        let views = match (&before.far, &self.far) {
            (None, None) => true,
            (Some(before), Some(now)) => before.is_close_to(now, size),
            _ => false,
        };
        let stays = self.direction == before.direction
            && self.casters.len() == before.casters.len()
            && self.casters.iter().zip(&before.casters).all(same)
            && views
            && before.near.is_close_to(&self.near, size)
            && (is_exact || still != SETTLED);
        if stays {
            *self = Self { way: self.way, still, ..before };
        }
        stays
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: u32 = 256;

    fn draw(renderer: &mut Renderer, gpu: &(wgpu::Device, wgpu::Queue), scene: &Scene, avatars: &[&Avatar]) {
        let usage = TextureUsages::RENDER_ATTACHMENT;
        let view = texture(&gpu.0, (SIDE, SIDE), TextureFormat::Rgba8Unorm, 1, usage);
        renderer.render(&gpu.0, &gpu.1, &view, (SIDE, SIDE), scene, avatars);
    }

    #[test]
    fn a_shadow_follows_when_it_has_to() {
        // The Bevy version of this crate is in a deeper folder.
        let folders = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors();
        let file = folders.skip(2).find_map(|f| std::fs::read(f.join("avatars/sample-a.vrm")).ok());
        let (Some(gpu), Some(file)) = (crate::images::tests::gpu(), file) else {
            let missing = "no GPU or software renderer, or no avatars: run scripts/fetch-avatars.sh";
            assert!(std::env::var_os("SKIP_MISSING").is_some(), "{missing}");
            return;
        };
        let gltf = oxivrm::Gltf::from_vec(file).unwrap();
        let mut vrm = Vrm::from_gltf(&gltf).unwrap();
        let mut renderer = Renderer::new(&gpu.0, &gpu.1, TextureFormat::Rgba8Unorm, Quality::Medium);
        let mut avatar = Avatar::new(&gpu.0, &gpu.1, &renderer, &gltf, &vrm).unwrap();
        let mut other = Avatar::new(&gpu.0, &gpu.1, &renderer, &gltf, &vrm).unwrap();
        let mut scene =
            Scene { camera: Camera::look_at(Vec3::new(0.0, 1.0, 4.0), Vec3::Y), ..Scene::default() };
        scene.style.shadows = true;
        let mut place = |avatar: &mut Avatar, x: f32| {
            vrm.nodes.placement.translation.x = x;
            vrm.update(0.0);
            avatar.update(&gpu.1, &vrm, 0.0);
        };
        // Where the first avatar was when the map was drawn.
        let drawn = |renderer: &Renderer| renderer.kept_shadows.as_ref().unwrap().casters[0].0;
        place(&mut avatar, 0.0);
        place(&mut other, 1.0);
        draw(&mut renderer, &gpu, &scene, &[&avatar]);
        assert_eq!(drawn(&renderer), avatar.cast);
        let pixel = renderer.kept_shadows.as_ref().unwrap().near.extent / 1024.0;

        // Many small steps add up.
        let first = avatar.cast;
        for step in 1..=3 {
            place(&mut avatar, pixel * 0.6 * step as f32);
            draw(&mut renderer, &gpu, &scene, &[&avatar]);
            assert_eq!(drawn(&renderer), first, "{step}");
        }
        place(&mut avatar, pixel * 2.4);
        draw(&mut renderer, &gpu, &scene, &[&avatar]);
        assert_eq!(drawn(&renderer), avatar.cast);

        // Back to the same place is a way too.
        for x in [1.2, 2.4] {
            place(&mut avatar, pixel * x);
        }
        draw(&mut renderer, &gpu, &scene, &[&avatar]);
        assert_eq!(drawn(&renderer), avatar.cast);

        // Whoever stops gets an exact shadow.
        place(&mut avatar, pixel * 3.0);
        draw(&mut renderer, &gpu, &scene, &[&avatar]);
        assert_ne!(drawn(&renderer), avatar.cast);
        for _ in 0..SETTLED {
            draw(&mut renderer, &gpu, &scene, &[&avatar]);
        }
        assert_eq!(drawn(&renderer), avatar.cast);

        // Everything else shows at once.
        let mut is_anew = |scene: &Scene, avatars: &[&Avatar]| {
            draw(&mut renderer, &gpu, scene, avatars);
            // Settled ones never have this number.
            let kept = renderer.kept_shadows.as_mut().unwrap();
            std::mem::replace(&mut kept.still, 1000) == 0
        };
        is_anew(&scene, &[&avatar]);
        assert!(!is_anew(&scene, &[&avatar]));
        assert!(is_anew(&scene, &[&avatar, &other]));
        assert!(!is_anew(&scene, &[&avatar, &other]));
        assert!(is_anew(&scene, &[&avatar]));
        scene.lighting.direction.x += 0.001;
        assert!(is_anew(&scene, &[&avatar]));
        assert!(!is_anew(&scene, &[&avatar]));
        scene.camera = Camera::look_at(Vec3::new(0.0, 1.0, 0.7), Vec3::Y);
        is_anew(&scene, &[&avatar]);
        place(&mut avatar, pixel * 3.2);
        assert!(is_anew(&scene, &[&avatar]), "a pixel of the picture is smaller now");
        let node = gltf.json.nodes.iter().position(|node| node.mesh.is_some()).unwrap();
        avatar.set_visible(node, false);
        assert!(is_anew(&scene, &[&avatar]));
        avatar.set_visible(node, false);
        assert!(!is_anew(&scene, &[&avatar]));
    }
}
