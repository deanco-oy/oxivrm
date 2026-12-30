//! Shaders of an app.

use oxivrm_wgpu::{Pictures, Shader, ShaderDescriptor, ShaderError};

use super::*;

impl Setup {
    fn try_shader(&self, descriptor: &ShaderDescriptor) -> Result<Shader, ShaderError> {
        pollster::block_on(self.renderer.shader(&self.gpu.0, &self.gpu.1, descriptor))
    }

    #[track_caller]
    fn shader(&self, code: &str) -> Shader {
        self.try_shader(&ShaderDescriptor { code, ..Default::default() }).unwrap()
    }

    /// Gives it to all materials.
    fn wear(&self, avatar: &mut Avatar, vrm: &Vrm, shader: Option<&Shader>) {
        for i in 0..vrm.materials.len() {
            assert!(avatar.set_shader(&self.gpu.0, i, shader));
        }
        assert!(!avatar.set_shader(&self.gpu.0, vrm.materials.len(), shader));
    }

    /// The middle of the picture of a box.
    fn middle(&mut self, avatar: &Avatar) -> [u8; 4] {
        at(&self.draw(&front(), &[avatar]), 100, 100)
    }
}

fn image(color: [u8; 4]) -> String {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba(color))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    format!("data:image/png;base64,{}", STANDARD.encode(png.into_inner()))
}

#[test]
fn without_changes_everything_looks_as_usual() {
    for (file, quality) in [
        (samples::SAMPLE_A, Quality::Medium),
        (samples::SAMPLE_B, Quality::Medium),
        (samples::SAMPLE_0X, Quality::Low),
    ] {
        let (Some(mut s), Some(bytes)) = (setup(quality), samples::avatar(file)) else { return };
        let (vrm, mut avatar) = s.avatar(&Gltf::from_vec(bytes).unwrap());
        let shader = s.shader("");
        // Close enough to see everything, with all that a style can have.
        let mut scene = Scene {
            camera: Camera::look_at(Vec3::new(0.4, 1.3, 1.6), Vec3::new(0.0, 1.0, 0.0)),
            lighting: Lighting::SUNSET,
            ..Scene::default()
        };
        scene.style.body_shadow = Some(BodyShadow::default());
        for web in [false, true] {
            scene.style.web_mixing = web;
            s.wear(&mut avatar, &vrm, None);
            let usual = s.draw(&scene, &[&avatar]);
            s.wear(&mut avatar, &vrm, Some(&shader));
            let own = s.draw(&scene, &[&avatar]);
            let differ =
                usual.iter().zip(&own).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 1));
            assert_eq!(differ.count(), 0, "{file}");
            assert!(usual.iter().filter(|p| **p != usual[0]).count() > 5000);
        }
    }
}

#[test]
fn a_shader_decides_the_color_of_every_kind_of_material() {
    let Some(mut s) = setup(Quality::High) else { return };
    let code = "fn paint(here: Here) -> vec4f { return vec4f(settings.tint * here.normal.z, 0.5); }";
    let settings = [("strength", 1.0.into()), ("tint", [0.1, 0.4, 0.9].into())];
    let descriptor = ShaderDescriptor { code, settings: &settings, ..Default::default() };
    let shader = s.try_shader(&descriptor).unwrap();
    let see_through = s.try_shader(&ShaderDescriptor { see_through: true, ..descriptor }).unwrap();
    let blend = json!({"alphaMode": "BLEND"});
    let cutout = json!({"alphaMode": "MASK", "alphaCutoff": 0.5});
    let unlit = json!({"extensions": {"KHR_materials_unlit": {}}});
    let camera_side = 1.0 / 3f32.sqrt(); // of the corners' normals, everywhere on the front
    for material in [toon([1.0; 4], json!({})), json!({}), unlit, cutout, blend] {
        let is_blend = material["alphaMode"] == "BLEND";
        let (vrm, mut avatar) = s.avatar(&box_with(material));
        let before = s.middle(&avatar);
        for (shader, alpha) in [(&shader, if is_blend { 0.5 } else { 1.0 }), (&see_through, 0.5)] {
            s.wear(&mut avatar, &vrm, Some(shader));
            // Interpolated normals get their full length back.
            let middle = s.middle(&avatar);
            let bright = |c: f32| encoded(c) * alpha;
            let least = [0.1, 0.4, 0.9].map(|c| bright(c * camera_side) - 1.5);
            let most = [0.1, 0.4, 0.9].map(|c| bright(c) + 1.5);
            let fits = (0..3).all(|i| (least[i]..=most[i]).contains(&f32::from(middle[i])));
            assert!(fits && middle[3].abs_diff((alpha * 255.0) as u8) <= 1, "{middle:?} {least:?} {most:?}");
        }
        s.wear(&mut avatar, &vrm, None);
        assert_eq!(s.middle(&avatar), before);
    }
}

#[test]
fn settings_and_time_change_at_once() {
    let Some(mut s) = setup(Quality::High) else { return };
    let code = "fn paint(here: Here) -> vec4f {
        return vec4f(settings.red, settings.two.y, settings.four.w, 1.0) + vec4f(0.0, time(), 0.0, 0.0);
    }";
    let settings =
        [("red", 0.5.into()), ("two", [0.0, 0.25].into()), ("four", [0.0, 0.0, 0.0, 0.125].into())];
    let shader = s.try_shader(&ShaderDescriptor { code, settings: &settings, ..Default::default() }).unwrap();
    let (vrm, mut avatar) = s.avatar(&box_with(json!({})));
    s.wear(&mut avatar, &vrm, Some(&shader));
    assert_color(s.middle(&avatar), [0.5, 0.25, 0.125], 1.0);
    let queue = s.gpu.1.clone();
    let other = shader.another(&s.gpu.0, &queue);
    assert!(shader.set(&queue, "red", 1.0) && shader.set(&queue, "two", [0.0, 0.0]));
    assert!(!shader.set(&queue, "green", 1.0) && !shader.set(&queue, "red", [1.0, 1.0]));
    shader.set_time(&queue, 0.75);
    assert_color(s.middle(&avatar), [1.0, 0.75, 0.125], 1.0);
    // The other one kept its own.
    s.wear(&mut avatar, &vrm, Some(&other));
    assert_color(s.middle(&avatar), [0.5, 0.25, 0.125], 1.0);
}

#[test]
fn what_is_left_out_or_bent_takes_its_shadow_along() {
    let Some(mut s) = setup(Quality::High) else { return };
    let (_, floor) = s.avatar(&box_with(toon([1.0; 4], json!({}))));
    let (mut other, mut above) = s.avatar(&box_with(toon([1.0; 4], json!({}))));
    other.nodes.placement.translation = Vec3::new(0.0, 0.0, 2.0);
    other.nodes.placement.scale = 0.4;
    other.update(0.0);
    let mut scene = front();
    scene.style.shadows = true;
    // The shadow of the small box falls beside it.
    scene.lighting.direction = Vec3::new(0.13, 0.0, 1.0);
    above.update(&s.gpu.1, &other, 0.0);
    let draw = |s: &mut Setup, above: &Avatar| {
        let picture = s.draw(&scene, &[&floor, above]);
        [at(&picture, 100, 100), at(&picture, 72, 100), at(&picture, 60, 60)].map(|p| p[0])
    };
    let [_, shaded, open] = draw(&mut s, &above);
    assert!(shaded < open - 50, "{shaded} {open}");
    let gone = "fn keep(spot: Spot) -> bool { return spot.place.x > settings.least; }";
    let settings = [("least", (-9.0).into())];
    let gone =
        s.try_shader(&ShaderDescriptor { code: gone, settings: &settings, ..Default::default() }).unwrap();
    s.wear(&mut above, &other, Some(&gone));
    assert_eq!(draw(&mut s, &above)[1], shaded);
    // Nothing but the shader changes, and its shadow follows all the same.
    gone.set(&s.gpu.1, "least", 9.0);
    assert_eq!(draw(&mut s, &above), [open; 3]);

    let away = "fn bend(point: Point) -> vec3f { return point.place + vec3f(0.0, 0.5 * time(), 0.0); }";
    let away = s.try_shader(&ShaderDescriptor { code: away, reach: 1.5, ..Default::default() }).unwrap();
    s.wear(&mut above, &other, Some(&away));
    assert_eq!(draw(&mut s, &above)[1], shaded);
    away.set_time(&s.gpu.1, 1.4);
    above.update(&s.gpu.1, &other, 0.0);
    assert_eq!(draw(&mut s, &above)[1], open);
}

#[test]
fn a_box_bent_far_away_stays_whole() {
    let Some(mut s) = setup(Quality::High) else { return };
    let away = "fn bend(point: Point) -> vec3f { return point.place + vec3f(0.0, 0.4, 0.0); }
        fn paint(here: Here) -> vec4f { return vec4f(1.0); }";
    let shader = s.try_shader(&ShaderDescriptor { code: away, reach: 0.4, ..Default::default() }).unwrap();
    let (vrm, mut avatar) = s.avatar(&box_with(json!({})));
    s.wear(&mut avatar, &vrm, Some(&shader));
    avatar.update(&s.gpu.1, &vrm, 0.0);
    let picture = s.draw(&front(), &[&avatar]);
    assert_eq!([12, 100, 107, 115].map(|y| at(&picture, 100, y)[3]), [255, 255, 255, 0]);
}

#[test]
fn pictures_of_the_app_leave_those_of_the_file_alone() {
    let Some(mut s) = setup(Quality::High) else { return };
    let (red, green) = ([[255u8, 0, 0, 255]; 16], [[0u8, 188, 0, 255]; 16]);
    let code = "fn paint(here: Here) -> vec4f {
        let seen = picture(u32(settings.number), here.uv * 3.0);
        return usual() * 0.5 + seen * 0.5 + painted(here.uv) * 0.0;
    }";
    let pixels = [red.as_flattened(), green.as_flattened()];
    let settings = [("number", 0.0.into())];
    let mut descriptor = ShaderDescriptor {
        code,
        settings: &settings,
        pictures: Pictures { size: (4, 4), pixels: &pixels, numbers: false },
        ..Default::default()
    };
    let shader = s.try_shader(&descriptor).unwrap();
    descriptor.pictures.numbers = true;
    let numbers = s.try_shader(&descriptor).unwrap();
    // Rough and not metallic, which only the texture says.
    let mut metal = json!({"pbrMetallicRoughness": {"metallicRoughnessTexture": {"index": 0}}});
    let mut toon = toon([1.0; 4], json!({"shadeMultiplyTexture": {"index": 0}}));
    for material in [&mut metal, &mut toon] {
        let mut file = box_file(material.take(), 1.0);
        file["images"] = json!([{"uri": image([0, 255, 0, 255])}]);
        file["textures"] = json!([{"source": 0}]);
        let (vrm, mut avatar) = s.avatar(&Gltf::from_slice(file.to_string().as_bytes()).unwrap());
        let usual = s.middle(&avatar).map(|c| linear(f32::from(c) / 255.0));
        let mixed = |[r, g, b]: [f32; 3]| [(usual[0] + r) / 2.0, (usual[1] + g) / 2.0, (usual[2] + b) / 2.0];
        s.wear(&mut avatar, &vrm, Some(&shader));
        shader.set(&s.gpu.1, "number", 0.0);
        assert_color(s.middle(&avatar), mixed([1.0, 0.0, 0.0]), 1.0);
        shader.set(&s.gpu.1, "number", 1.0);
        let half = linear(188.0 / 255.0);
        assert_color(s.middle(&avatar), mixed([0.0, half, 0.0]), 1.0);
        s.wear(&mut avatar, &vrm, Some(&numbers));
        numbers.set(&s.gpu.1, "number", 1.0);
        assert_color(s.middle(&avatar), mixed([0.0, 188.0 / 255.0, 0.0]), 1.0);
    }
    assert!(!shader.set_picture(&s.gpu.1, 2, red.as_flattened()));
    assert!(!shader.set_picture(&s.gpu.1, 0, &[0; 4]));
    assert!(shader.set_picture(&s.gpu.1, 1, red.as_flattened()));
}

#[test]
fn mistakes_say_where_they_are() {
    let Some(s) = setup(Quality::High) else { return };
    for (code, line) in [
        ("fn paint(here: Here) -> vec4f {\n  return vec4f(nothing_like_that);\n}", "line 2, column 16"),
        ("\n\nfn paint(here: Here) -> vec4f { return 1; }", "line 3"),
        ("fn paint(here: Here) -> vec4f {\n  return", "line 2"),
    ] {
        match s.try_shader(&ShaderDescriptor { code, ..Default::default() }) {
            Err(ShaderError::Code(text)) => {
                assert!(text.contains(line) && !text.contains('│'), "{text}")
            }
            other => panic!("{other:?}"),
        }
    }
    let twice = [("a", 1.0.into()), ("a", 2.0.into())];
    for settings in [&twice[..], &[("a b", 1.0.into())], &[("", 1.0.into())], &[("a", 1.0.into()); 100]] {
        let shader = s.try_shader(&ShaderDescriptor { settings, ..Default::default() });
        assert!(matches!(shader, Err(ShaderError::Setting(_))));
    }
    let good = [0; 16];
    for (size, pixels) in [((3, 2), &[&good[..]][..]), ((0, 0), &[&[]]), ((1 << 30, 1), &[&good])] {
        let pictures = Pictures { size, pixels, numbers: false };
        let shader = s.try_shader(&ShaderDescriptor { pictures, ..Default::default() });
        assert!(matches!(shader, Err(ShaderError::Picture(_))));
    }
}

#[test]
fn a_shader_that_was_prepared_makes_nothing_later() {
    // Names of the app that the usual shader has too, and light of its own.
    let Some(mut s) = setup(Quality::Medium) else { return };
    let shader = s.shader(
        "const film = 0.5;
        fn edge(here: Here) -> f32 { return film * max(dot(here.normal, sun_direction()), 0.0) * sun_open(); }
        fn paint(here: Here) -> vec4f { return vec4f(edge(here) * sun_color() + sky(here.normal), 1.0); }",
    );
    let (vrm, mut avatar) = s.avatar(&box_with(toon([1.0; 4], json!({}))));
    s.renderer.prepare_shader(&front(), &avatar, &[0, 5], &shader);
    s.wear(&mut avatar, &vrm, Some(&shader));
    let middle = s.middle(&avatar);
    assert!(
        (encoded(0.2 + 0.35 * 0.577) - 2.0..encoded(0.2 + 0.35) + 2.0).contains(&f32::from(middle[0])),
        "{middle:?}"
    );
}
