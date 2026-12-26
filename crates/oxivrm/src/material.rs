//! Materials, with VRM 0.x MToon settings converted to the 1.0 form.

use std::{collections::BTreeSet, f32::consts::TAU};

use glam::Vec2;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    gltf::{self, Gltf, TextureInfo},
    json::{array, float, floats, index},
};

/// A texture and how it is placed.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)]
pub struct TextureRef {
    /// Index of the glTF texture.
    pub texture: usize,
    /// Which UV set to use.
    pub tex_coord: u32,
    pub offset: Vec2,
    pub scale: Vec2,
    /// Radians, counter-clockwise, as in `KHR_texture_transform`.
    pub rotation: f32,
}

/// How transparency works.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Alpha {
    /// Not transparent.
    #[default]
    Opaque,
    /// Pixels below this alpha are cut out.
    Mask(f32),
    /// Blended with what is behind.
    Blend,
}

/// How the outline's width is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutlineWidth {
    /// No outline.
    #[default]
    None,
    /// In meters.
    World,
    /// As a share of the screen height.
    Screen,
}

/// Anime-style shading settings (`VRMC_materials_mtoon`). Colors are linear.
#[derive(Debug, Clone, PartialEq)]
#[allow(missing_docs)]
pub struct MToon {
    pub transparent_with_z_write: bool,
    pub render_queue_offset: i32,
    pub shade_color: [f32; 3],
    pub shade_texture: Option<TextureRef>,
    pub shading_shift: f32,
    pub shading_shift_texture: Option<TextureRef>,
    pub shading_shift_texture_scale: f32,
    pub shading_toony: f32,
    pub gi_equalization: f32,
    pub matcap_color: [f32; 3],
    pub matcap_texture: Option<TextureRef>,
    pub rim_color: [f32; 3],
    pub rim_texture: Option<TextureRef>,
    pub rim_lighting_mix: f32,
    pub rim_fresnel_power: f32,
    pub rim_lift: f32,
    pub outline_width_mode: OutlineWidth,
    pub outline_width: f32,
    pub outline_width_texture: Option<TextureRef>,
    pub outline_color: [f32; 3],
    pub outline_lighting_mix: f32,
    pub uv_animation_mask: Option<TextureRef>,
    pub uv_scroll_speed: Vec2,
    pub uv_rotation_speed: f32,
}

impl Default for MToon {
    fn default() -> Self {
        Self {
            transparent_with_z_write: false,
            render_queue_offset: 0,
            // The schema file says 1, but the specification text and other implementations say 0.
            shade_color: [0.0; 3],
            shade_texture: None,
            shading_shift: 0.0,
            shading_shift_texture: None,
            shading_shift_texture_scale: 1.0,
            shading_toony: 0.9,
            gi_equalization: 0.9,
            matcap_color: [1.0; 3],
            matcap_texture: None,
            rim_color: [0.0; 3],
            rim_texture: None,
            rim_lighting_mix: 1.0,
            rim_fresnel_power: 5.0,
            rim_lift: 0.0,
            outline_width_mode: OutlineWidth::None,
            outline_width: 0.0,
            outline_width_texture: None,
            outline_color: [0.0; 3],
            outline_lighting_mix: 1.0,
            uv_animation_mask: None,
            uv_scroll_speed: Vec2::ZERO,
            uv_rotation_speed: 0.0,
        }
    }
}

/// A material at rest. Expressions change some of these values while running;
/// see [`crate::Expressions::materials`].
#[derive(Debug, Clone, PartialEq, Default)]
#[allow(missing_docs)]
pub struct Material {
    pub name: String,
    /// Linear RGBA.
    pub color: [f32; 4],
    pub color_texture: Option<TextureRef>,
    /// Linear RGB. Can exceed 1.
    pub emission: [f32; 3],
    pub emission_texture: Option<TextureRef>,
    pub normal_texture: Option<TextureRef>,
    pub normal_scale: f32,
    pub metallic: f32,
    pub roughness: f32,
    pub metallic_roughness_texture: Option<TextureRef>,
    /// Darkens creases that little light reaches.
    pub occlusion_texture: Option<TextureRef>,
    /// How much the occlusion texture darkens, from 0 to 1.
    pub occlusion_strength: f32,
    pub alpha: Alpha,
    pub double_sided: bool,
    /// Shown without lighting.
    pub unlit: bool,
    /// Present on materials with anime-style shading.
    pub mtoon: Option<MToon>,
}

fn texture(info: &TextureInfo) -> TextureRef {
    let transform = info.extensions.get("KHR_texture_transform").unwrap_or(&Value::Null);
    TextureRef {
        texture: info.index,
        tex_coord: transform["texCoord"].as_u64().map_or(info.tex_coord, |t| t as u32),
        offset: floats(&transform["offset"], [0.0; 2]).into(),
        scale: floats(&transform["scale"], [1.0; 2]).into(),
        rotation: float(&transform["rotation"], 0.0),
    }
}

pub(crate) fn texture_json(value: &Value) -> Option<TextureRef> {
    TextureInfo::deserialize(value).ok().as_ref().map(texture)
}

pub(crate) fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub(crate) fn load(gltf: &Gltf, vrm0: Option<&Value>) -> Vec<Material> {
    let old = vrm0.map_or(&[][..], |vrm| array(&vrm["materialProperties"]));
    let queues = Queues::new(old);
    let materials = gltf.json.materials.iter().enumerate();
    let textures = gltf.json.textures.len();
    materials
        .map(|(i, source)| {
            let mut material = from_gltf(source);
            if let Some(old) = old.get(i) {
                apply_vrm0(&mut material, old, &queues, textures);
            }
            material
        })
        .collect()
}

/// What glows is this much brighter than its color.
pub(crate) fn emissive_strength(source: &gltf::Material) -> f32 {
    let extension = |name: &str| source.extensions.get(name).unwrap_or(&Value::Null);
    float(&extension("KHR_materials_emissive_strength")["emissiveStrength"], 1.0)
        * float(&extension("VRMC_materials_hdr_emissiveMultiplier")["emissiveMultiplier"], 1.0)
}

fn from_gltf(source: &gltf::Material) -> Material {
    let pbr = &source.pbr_metallic_roughness;
    let strength = emissive_strength(source);
    Material {
        name: source.name.clone().unwrap_or_default(),
        color: pbr.base_color_factor.unwrap_or([1.0; 4]),
        color_texture: pbr.base_color_texture.as_ref().map(texture),
        emission: source.emissive_factor.unwrap_or_default().map(|c| c * strength),
        emission_texture: source.emissive_texture.as_ref().map(texture),
        normal_texture: source.normal_texture.as_ref().map(texture),
        normal_scale: source.normal_texture.as_ref().and_then(|t| t.scale).unwrap_or(1.0),
        metallic: pbr.metallic_factor.unwrap_or(1.0),
        roughness: pbr.roughness_factor.unwrap_or(1.0),
        metallic_roughness_texture: pbr.metallic_roughness_texture.as_ref().map(texture),
        occlusion_texture: source.occlusion_texture.as_ref().map(texture),
        occlusion_strength: source.occlusion_texture.as_ref().and_then(|t| t.strength).unwrap_or(1.0),
        alpha: match source.alpha_mode.as_deref() {
            Some("BLEND") => Alpha::Blend,
            Some("MASK") => Alpha::Mask(source.alpha_cutoff.unwrap_or(0.5)),
            _ => Alpha::Opaque,
        },
        double_sided: source.double_sided,
        unlit: source.extensions.contains_key("KHR_materials_unlit"),
        mtoon: source.extensions.get("VRMC_materials_mtoon").map(mtoon),
    }
}

fn mtoon(m: &Value) -> MToon {
    let d = MToon::default();
    MToon {
        transparent_with_z_write: m["transparentWithZWrite"].as_bool().unwrap_or(false),
        render_queue_offset: float(&m["renderQueueOffsetNumber"], 0.0) as i32,
        shade_color: floats(&m["shadeColorFactor"], d.shade_color),
        shade_texture: texture_json(&m["shadeMultiplyTexture"]),
        shading_shift: float(&m["shadingShiftFactor"], d.shading_shift),
        shading_shift_texture: texture_json(&m["shadingShiftTexture"]),
        shading_shift_texture_scale: float(&m["shadingShiftTexture"]["scale"], 1.0),
        shading_toony: float(&m["shadingToonyFactor"], d.shading_toony),
        gi_equalization: float(&m["giEqualizationFactor"], d.gi_equalization),
        matcap_color: floats(&m["matcapFactor"], d.matcap_color),
        matcap_texture: texture_json(&m["matcapTexture"]),
        rim_color: floats(&m["parametricRimColorFactor"], d.rim_color),
        rim_texture: texture_json(&m["rimMultiplyTexture"]),
        rim_lighting_mix: float(&m["rimLightingMixFactor"], d.rim_lighting_mix),
        rim_fresnel_power: float(&m["parametricRimFresnelPowerFactor"], d.rim_fresnel_power),
        rim_lift: float(&m["parametricRimLiftFactor"], d.rim_lift),
        outline_width_mode: match m["outlineWidthMode"].as_str() {
            Some("worldCoordinates") => OutlineWidth::World,
            Some("screenCoordinates") => OutlineWidth::Screen,
            _ => OutlineWidth::None,
        },
        outline_width: float(&m["outlineWidthFactor"], d.outline_width),
        outline_width_texture: texture_json(&m["outlineWidthMultiplyTexture"]),
        outline_color: floats(&m["outlineColorFactor"], d.outline_color),
        outline_lighting_mix: float(&m["outlineLightingMixFactor"], d.outline_lighting_mix),
        uv_animation_mask: texture_json(&m["uvAnimationMaskTexture"]),
        uv_scroll_speed: Vec2::new(
            float(&m["uvAnimationScrollXSpeedFactor"], 0.0),
            float(&m["uvAnimationScrollYSpeedFactor"], 0.0),
        ),
        uv_rotation_speed: float(&m["uvAnimationRotationSpeedFactor"], 0.0),
    }
}

fn is_blended(old: &Value) -> bool {
    old["keywordMap"]["_ALPHABLEND_ON"].as_bool().unwrap_or(false)
        || old["shader"].as_str().is_some_and(|s| s.starts_with("VRM/UnlitTransparent"))
}

fn writes_depth(old: &Value) -> bool {
    float(&old["floatProperties"]["_ZWrite"], 0.0) == 1.0 || old["shader"] == "VRM/UnlitTransparentZWrite"
}

/// VRM 0.x stores the absolute render queues of a game engine. VRM 1.0 wants small offsets,
/// so number the queues that the avatar really uses.
struct Queues {
    blended: Vec<i64>,
    blended_with_depth: Vec<i64>,
}

impl Queues {
    fn new(old: &[Value]) -> Self {
        let collect = |depth: bool| -> Vec<i64> {
            let used = old.iter().filter(|m| is_blended(m) && writes_depth(m) == depth);
            used.filter_map(|m| m["renderQueue"].as_i64()).collect::<BTreeSet<_>>().into_iter().collect()
        };
        Self { blended: collect(false), blended_with_depth: collect(true) }
    }

    fn offset(&self, old: &Value) -> i32 {
        let Some(queue) = old["renderQueue"].as_i64().filter(|_| is_blended(old)) else { return 0 };
        let place = |list: &[i64]| list.binary_search(&queue).unwrap_or(0) as i32;
        match writes_depth(old) {
            true => place(&self.blended_with_depth).min(9),
            false => (place(&self.blended) - self.blended.len() as i32 + 1).clamp(-9, 0),
        }
    }
}

fn apply_vrm0(material: &mut Material, old: &Value, queues: &Queues, texture_count: usize) {
    let shader = old["shader"].as_str().unwrap_or_default();
    let (number, vector) = (&old["floatProperties"], &old["vectorProperties"]);
    // VRM 0.x stores [offset, scale] with V pointing up.
    let [ox, oy, sx, sy] = floats(&vector["_MainTex"], [0.0, 0.0, 1.0, 1.0]);
    let texture = |name: &str| {
        index(&old["textureProperties"][name], texture_count).map(|texture| TextureRef {
            texture,
            tex_coord: 0,
            offset: Vec2::new(ox, 1.0 - sy - oy),
            scale: Vec2::new(sx, sy),
            rotation: 0.0,
        })
    };
    let color = |name: &str, default: [f32; 3]| floats(&vector[name], default).map(srgb_to_linear);
    let rgba = || {
        let [r, g, b, a] = floats(&vector["_Color"], [1.0; 4]);
        [srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b), a]
    };
    let mask = || Alpha::Mask(float(&number["_Cutoff"], 0.5));

    if shader == "VRM/MToon" {
        material.color = rgba();
        material.color_texture = texture("_MainTex");
        material.normal_texture = texture("_BumpMap");
        material.normal_scale = float(&number["_BumpScale"], 1.0);
        // VRM 0.x keeps HDR colors, such as this one, linear.
        material.emission = floats(&vector["_EmissionColor"], [0.0; 3]);
        material.emission_texture = texture("_EmissionMap");
        material.alpha = match () {
            _ if is_blended(old) => Alpha::Blend,
            _ if old["keywordMap"]["_ALPHATEST_ON"] == true => mask(),
            _ => Alpha::Opaque,
        };
        material.double_sided = float(&number["_CullMode"], 2.0) == 0.0;
        material.unlit = false;
        let shift = float(&number["_ShadeShift"], 0.0);
        let toony = float(&number["_ShadeToony"], 0.9);
        let toony = toony + (1.0 - toony) * (0.5 + 0.5 * shift);
        let mixed_outline = float(&number["_OutlineColorMode"], 0.0) == 1.0;
        material.mtoon = Some(MToon {
            transparent_with_z_write: is_blended(old) && writes_depth(old),
            render_queue_offset: queues.offset(old),
            shade_color: color("_ShadeColor", [0.97, 0.81, 0.86]),
            shade_texture: texture("_ShadeTexture"),
            shading_shift: -shift - (1.0 - toony),
            shading_toony: toony,
            gi_equalization: 1.0 - float(&number["_IndirectLightIntensity"], 0.1),
            matcap_texture: texture("_SphereAdd").map(|t| TextureRef {
                offset: Vec2::ZERO,
                scale: Vec2::ONE,
                ..t
            }),
            rim_color: color("_RimColor", [0.0; 3]),
            rim_texture: texture("_RimTexture"),
            rim_lighting_mix: float(&number["_RimLightingMix"], 0.0),
            rim_fresnel_power: float(&number["_RimFresnelPower"], 1.0),
            rim_lift: float(&number["_RimLift"], 0.0),
            outline_width_mode: match float(&number["_OutlineWidthMode"], 0.0) as i32 {
                1 => OutlineWidth::World,
                2 => OutlineWidth::Screen,
                _ => OutlineWidth::None,
            },
            // Centimeters to meters, or percent of half the screen height to a share of all of it.
            outline_width: float(&number["_OutlineWidth"], 0.0)
                * if float(&number["_OutlineWidthMode"], 0.0) as i32 == 2 { 0.005 } else { 0.01 },
            outline_width_texture: texture("_OutlineWidthTexture"),
            outline_color: color("_OutlineColor", [0.0; 3]),
            outline_lighting_mix: match mixed_outline {
                true => float(&number["_OutlineLightingMix"], 1.0),
                false => 0.0,
            },
            uv_animation_mask: texture("_UvAnimMaskTexture"),
            uv_scroll_speed: Vec2::new(
                float(&number["_UvAnimScrollX"], 0.0),
                -float(&number["_UvAnimScrollY"], 0.0),
            ),
            // Turns to radians.
            uv_rotation_speed: TAU * float(&number["_UvAnimRotation"], 0.0),
            ..MToon::default()
        });
    } else if shader.starts_with("VRM/Unlit") {
        material.color = rgba();
        material.color_texture = texture("_MainTex");
        material.unlit = true;
        material.alpha = match () {
            _ if is_blended(old) => Alpha::Blend,
            _ if shader == "VRM/UnlitCutout" => mask(),
            _ => Alpha::Opaque,
        };
    }
}
