//! Turns materials into the toon materials of VRM, as close as those come.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::{
    picture::Pictures,
    project::{Project, Reference, float, is_on, list, reference},
};

/// Shaders that avatars often use without bringing them along: their files' ids, and what
/// their names say about them.
const KNOWN: [(&str, &str); 47] = [
    ("df12117ecd77c31469c224178886498e", "opaque"),
    ("efa77a80ca0344749b4f19fdd5891cbe", "outline"),
    ("85d6126cae43b6847aff4b13f4adb8ec", "cutout"),
    ("3b4aa19949601f046a20ca8bdaee929f", "cutout outline"),
    ("165365ab7100a044ca85fc8c33548a62", "transparent"),
    ("3c79b10c7e0b2784aaa4c2f8dd17d55e", "transparent outline"),
    ("b269573b9937b8340b3e9e191a3ba5a8", "transparent"),
    ("7171688840c632447b22ec14e2bdef7e", "transparent outline"),
    ("6a77405f7dfdc1447af58854c7f43f39", "transparent"),
    ("9cf054060007d784394b8b0bb703e441", "transparent outline"),
    ("3eef4aee6ba0de047b0d40409ea2891c", "opaque"),
    ("c6d605ee23b18fc46903f38c67db701f", "outline"),
    ("bbfffd5515b843c41a85067191cbf687", "cutout"),
    ("5ba517885727277409feada18effa4a6", "cutout outline"),
    ("afa1a194f5a2fd243bda3a17bca1b36e", "transparent"),
    ("9b0c2630b12933248922527d4507cfa9", "transparent outline"),
    ("90f83c35b0769a748abba5d0880f36d5", "transparent"),
    ("67ed0252d63362a4ab23707a720508b7", "transparent outline"),
    ("7e398ea50f9b70045b1774e05b46a39f", "transparent"),
    ("7e61dbad981ad4f43a03722155db1c6a", "transparent outline"),
    ("381af8ba8e1740a41b9768ccfb0416c2", "opaque"),
    ("583a88005abb81a4ebbce757b4851a0d", "outline"),
    ("b957dce3d03ff5445ac989f8de643c7f", "cutout"),
    ("8cf5267d397b04846856f6d3d9561da0", "cutout outline"),
    ("0e3ece1bd59542743bccadb21f68318e", "transparent"),
    ("1c12a37046f07ac4486881deaf0187ea", "transparent outline"),
    ("34c2907eba944ed45a43970e0c11bcfd", "transparent"),
    ("701268c07d37f5441b25b2cb99fae4b3", "transparent outline"),
    ("82226adb1a0b8c4418f574cfdcf523da", "transparent"),
    ("62df797f407281640a224388953448cc", "transparent outline"),
    ("55706696b2bdb5d4d8541b89e17085c8", "fur transparent"),
    ("544c75f56e9af8048b29a6ace5f52091", "fur cutout"),
    ("54bc8b41278802d4a81b27fe402994e2", "fur transparent"),
    ("a8d94439709469942bc7dcc9156ba110", "gem transparent"),
    ("dce3f3e248acc7b4daeda00daf616b4d", "refraction transparent"),
    ("a3678756e883b9349ac22fce33313139", "opaque"),
    ("8c7888a4ac175584f81e0b6e7d4af5a7", "cutout"),
    ("15212414cba0c7a4aac92d94a4ae8750", "transparent"),
    ("a5ae7f40ac53e274ea0bc1262e1f6895", "outline"),
    ("ab4eb87c406a22f46887cf72178e2685", "cutout outline"),
    ("5523e041d29d259439fa14bd131f5c82", "transparent outline"),
    ("5498b01615002d948bea7542f55e0c07", "transparent outline"),
    ("4bd76f6599a5b8e4d88d81300fb74c37", "opaque"),
    ("af3422dc9372a89449a9f44d409d9714", "cutout"),
    ("0a7a6cdca16a38548a5d81aca8d4e3ba", "transparent"),
    ("98bb3de5d5444094aa041a65f8a85708", "outline"),
    ("3276a740671679f44b1141523bf73e33", "cutout outline"),
];

/// The file of the shaders that are built into the editor, and the usual one among them.
const BUILT_IN: &str = "0000000000000000f000000000000000";
const STANDARD: i64 = 46;

/// The settings of a material, by name.
#[derive(Default)]
struct Settings {
    name: String,
    values: HashMap<String, Value>,
    shader: Option<Reference>,
    queue: f32,
    tag: String,
}

impl Settings {
    fn read(project: &Project, file: &str, depth: usize) -> Option<Self> {
        let value = project.main_object(file, 21)?;
        // Variants list only what differs from another material.
        let parent = reference(&value["m_Parent"]).filter(|_| depth < 8);
        let mut out = parent.and_then(|p| Self::read(project, &p.file, depth + 1)).unwrap_or_default();
        out.name = value["m_Name"].as_str().unwrap_or_default().to_owned();
        out.shader = reference(&value["m_Shader"]).or(out.shader);
        out.queue = float(&value["m_CustomRenderQueue"], -1.0);
        if let Some(tag) = value["stringTagMap"]["RenderType"].as_str() {
            out.tag = tag.to_owned();
        }
        for kind in ["m_TexEnvs", "m_Ints", "m_Floats", "m_Colors"] {
            for entry in list(&value["m_SavedProperties"][kind]) {
                // Old versions write the name and the value apart.
                if let Some(name) = entry["first"]["name"].as_str() {
                    out.values.insert(name.to_owned(), entry["second"].clone());
                } else {
                    for (name, value) in entry.as_object().into_iter().flatten() {
                        out.values.insert(name.clone(), value.clone());
                    }
                }
            }
        }
        Some(out)
    }

    fn has(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    fn number(&self, name: &str, standard: f32) -> f32 {
        self.values.get(name).map_or(standard, |v| float(v, standard))
    }

    fn is_on(&self, name: &str) -> bool {
        self.values.get(name).is_some_and(is_on)
    }

    fn color(&self, names: &[&str]) -> Option<[f32; 4]> {
        let value = names.iter().find_map(|n| self.values.get(*n)).filter(|v| v.is_object())?;
        Some(["r", "g", "b", "a"].map(|k| float(&value[k], 1.0)))
    }

    /// The first texture that is there, ready for glTF.
    fn texture(&self, names: &[&str], pictures: &mut Pictures) -> Option<Value> {
        names.iter().find_map(|name| {
            let entry = self.values.get(*name)?;
            let index = pictures.texture(&reference(&entry["m_Texture"])?)?;
            let pair = |key: &str, standard| {
                let at = &entry[key];
                [float(&at["x"], standard), float(&at["y"], standard)]
            };
            let ([sx, sy], [x, y]) = (pair("m_Scale", 1.0), pair("m_Offset", 0.0));
            let mut out = json!({"index": index});
            if [sx, sy, x, y] != [1.0, 1.0, 0.0, 0.0] {
                // Pictures start at the top here, and at the bottom there.
                let transform = json!({"offset": [x, 1.0 - sy - y], "scale": [sx, sy]});
                out["extensions"] = json!({"KHR_texture_transform": transform});
            }
            Some(out)
        })
    }
}

fn linear(c: f32) -> f32 {
    let c = c.max(0.0);
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn rgb(color: [f32; 4]) -> [f32; 3] {
    [linear(color[0]), linear(color[1]), linear(color[2])]
}

fn times(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

/// From white to a color.
fn fade(color: [f32; 3], strength: f32) -> [f32; 3] {
    color.map(|c| 1.0 + (c - 1.0) * strength.clamp(0.0, 1.0))
}

/// A material without a file.
pub fn plain(name: &str, color: [f32; 4], texture: Option<usize>) -> Value {
    let [r, g, b] = rgb(color);
    let mut base =
        json!({"baseColorFactor": [r, g, b, color[3]], "metallicFactor": 0.0, "roughnessFactor": 0.9});
    if let Some(index) = texture {
        base["baseColorTexture"] = json!({"index": index});
    }
    let toon = json!({
        "specVersion": "1.0", "shadeColorFactor": [r, g, b], "shadingToonyFactor": 0.9,
        "shadeMultiplyTexture": base.get("baseColorTexture").cloned(),
    });
    let mut out = json!({
        "name": name, "pbrMetallicRoughness": base,
        "extensions": {"VRMC_materials_mtoon": without_null(toon)},
    });
    if color[3] < 1.0 {
        out["alphaMode"] = json!("BLEND");
    }
    out
}

fn without_null(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            map.into_iter().filter(|(_, v)| !v.is_null()).collect::<Map<String, Value>>().into()
        }
        value => value,
    }
}

/// The material in a file, as glTF has it.
pub fn material(project: &Project, file: &str, pictures: &mut Pictures) -> Option<Value> {
    let s = Settings::read(project, file, 0)?;
    let shader = s.shader.clone().unwrap_or_default();
    let known = KNOWN.iter().find(|k| k.0 == shader.file).map(|k| k.1.to_owned());
    let own = project.assets.get(&shader.file).map(|a| {
        let text = String::from_utf8_lossy(&a.data);
        let name = text.split_once("Shader").and_then(|(_, rest)| rest.split('"').nth(1));
        name.unwrap_or_default().to_lowercase()
    });
    let kind = known.or(own).unwrap_or_default();

    // How see-through it is: 0 not, 1 with holes, 2 like glass.
    let alpha = if kind.contains("trans") && !kind.contains("cutout") {
        2
    } else if kind.contains("cutout") {
        1
    } else if let Some(mode) = ["_TransparentMode", "_BlendMode", "_Mode"].iter().find(|n| s.has(n)) {
        (s.number(mode, 0.0) as i64).clamp(0, 2)
    } else if s.tag.contains("Cutout") || (2450.0..=2500.0).contains(&s.queue) {
        1
    } else if s.tag.contains("Transparent") || s.queue > 2500.0 || s.number("_DstBlend", 0.0) != 0.0 {
        2
    } else {
        0
    };
    for special in ["fur", "gem", "refraction"] {
        if kind.split([' ', '/']).any(|w| w.contains(special)) {
            project.note(format!("{}: {special} has no match in VRM and looks plainer", s.name));
        }
    }

    let base = s.color(&["_Color", "_BaseColor"]).unwrap_or([1.0; 4]);
    let color = rgb(base);
    let picture = s.texture(&["_MainTex", "_BaseMap", "_BaseTexture"], pictures);
    let both_sides = ["_Cull", "_CullMode", "_Culling"].iter().any(|n| s.has(n) && !s.is_on(n));
    let mut out = json!({
        "name": s.name,
        "pbrMetallicRoughness": {
            "baseColorFactor": [color[0], color[1], color[2], base[3]],
            "baseColorTexture": picture, "metallicFactor": 0.0, "roughnessFactor": 0.9,
        },
        "doubleSided": both_sides,
    });
    match alpha {
        1 => {
            out["alphaMode"] = json!("MASK");
            out["alphaCutoff"] = json!(s.number("_Cutoff", 0.5).clamp(0.0, 1.0));
        }
        2 => out["alphaMode"] = json!("BLEND"),
        _ => out["pbrMetallicRoughness"]["baseColorFactor"][3] = json!(1.0),
    }
    if !s.has("_UseBumpMap") || s.is_on("_UseBumpMap") {
        if let Some(mut normal) = s.texture(&["_BumpMap", "_NormalMap"], pictures) {
            normal["scale"] = json!(s.number("_BumpScale", 1.0));
            out["normalTexture"] = normal;
        }
    }
    let glows = ["_UseEmission", "_EnableEmission", "_ES_Enable"].iter().find(|n| s.has(n));
    if glows.is_none_or(|n| s.is_on(n)) {
        if let Some(glow) = s.color(&["_EmissionColor"]) {
            // This one is not stored like the others, as it can be brighter than white.
            let glow = [0, 1, 2].map(|i| glow[i].max(0.0) * s.number("_EmissionBlend", 1.0));
            let most = glow.iter().copied().fold(0.0, f32::max);
            if most > 0.0 {
                out["emissiveFactor"] = json!(glow.map(|c| c / most.max(1.0)));
                if let Some(map) = s.texture(&["_EmissionMap"], pictures) {
                    out["emissiveTexture"] = map;
                }
                if most > 1.0 {
                    out["extensions"]["KHR_materials_emissive_strength"] = json!({"emissiveStrength": most});
                }
            }
        }
    }

    let is_standard = shader == Reference { file: BUILT_IN.into(), id: STANDARD };
    if is_standard || kind.starts_with("standard") {
        let pbr = &mut out["pbrMetallicRoughness"];
        pbr["metallicFactor"] = json!(s.number("_Metallic", 0.0).clamp(0.0, 1.0));
        pbr["roughnessFactor"] = json!(1.0 - s.number("_Glossiness", 0.5).clamp(0.0, 1.0));
    } else {
        let toon = toon(&s, &kind, color, &out["pbrMetallicRoughness"]["baseColorTexture"], alpha, pictures);
        out["extensions"]["VRMC_materials_mtoon"] = toon;
    }
    for layer in ["_UseMain2ndTex", "_UseMain3rdTex", "_UseAudioLink", "_UseGlitter"] {
        if s.is_on(layer) {
            project.note(format!("{}: extra picture layers and glitter are left out", s.name));
        }
    }
    let pbr = out["pbrMetallicRoughness"].take();
    out["pbrMetallicRoughness"] = without_null(pbr);
    Some(out)
}

fn toon(
    s: &Settings,
    kind: &str,
    color: [f32; 3],
    picture: &Value,
    alpha: i64,
    pictures: &mut Pictures,
) -> Value {
    let mut out = json!({"specVersion": "1.0", "giEqualizationFactor": 0.9});
    // The color of the shade next to the lit one, its picture, and where it starts and how
    // soft it is, both on a scale from the dark side (0) to the lit one (1).
    let (mut shade, mut texture, mut border, mut blur) = (color, Value::Null, 0.5, 0.1);
    let switch = ["_UseShadow", "_ShadingEnabled"].iter().find(|n| s.has(n));
    if switch.is_some_and(|n| s.is_on(n)) {
        let tint = rgb(s.color(&["_ShadowColor"]).unwrap_or([0.82, 0.76, 0.85, 1.0]));
        shade = times(color, fade(tint, s.number("_ShadowStrength", 1.0)));
        texture = s.texture(&["_ShadowColorTex"], pictures).unwrap_or_default();
        (border, blur) = (s.number("_ShadowBorder", 0.5), s.number("_ShadowBlur", 0.1));
    } else if s.is_on("_TS_Enable") {
        let tint = |name: &str| rgb(s.color(&[name]).unwrap_or([1.0; 4]));
        let lit = tint("_TS_BaseColor");
        // Two or three steps become one, in between.
        let steps = [("_TS_1stColor", 1.0), ("_TS_2ndColor", 2.0), ("_TS_3rdColor", 3.0)];
        let count = s.number("_TS_Steps", 2.0).clamp(1.0, 3.0);
        let mut sum = [0.0; 3];
        for (name, _) in steps.iter().filter(|(_, n)| *n <= count) {
            let c = tint(name);
            sum = [0, 1, 2].map(|i| sum[i] + c[i] / lit[i].max(1e-3) / count);
        }
        shade = times(color, fade(sum, s.number("_TS_Power", 1.0))).map(|c| c.min(1.0));
        texture = s.texture(&["_TS_1stTex", "_TS_2ndTex"], pictures).unwrap_or_default();
        (border, blur) = (s.number("_TS_1stBorder", 0.4), s.number("_TS_1stFeather", 0.05));
    } else if let Some(c) = s.color(&["_ShadeColor", "_1st_ShadeColor"]) {
        shade = rgb(c);
        texture = s.texture(&["_ShadeTexture", "_1st_ShadeMap"], pictures).unwrap_or_default();
        if s.has("_ShadeToony") {
            // The older form of the same material.
            let (toony, shift) = (s.number("_ShadeToony", 0.9), s.number("_ShadeShift", 0.0));
            let (dark, lit) = (shift, 1.0 + (shift - 1.0) * toony);
            (border, blur) = ((dark + lit) / 4.0 + 0.5, (lit - dark) / 2.0);
        } else {
            (border, blur) = (s.number("_BaseColor_Step", 0.5), s.number("_BaseShade_Feather", 0.05));
        }
    } else if s.has("_Ramp") || s.has("_ToonRamp") {
        shade = color.map(|c| c * 0.6);
        blur = 0.3;
    }
    if shade == color && !texture.is_object() {
        // Nothing to see, so it doesn't matter where.
        (border, blur) = (0.5, 0.1);
    }
    out["shadeColorFactor"] = json!(shade);
    out["shadeMultiplyTexture"] = if texture.is_object() { texture } else { picture.clone() };
    out["shadingToonyFactor"] = json!((1.0 - blur).clamp(0.0, 1.0));
    out["shadingShiftFactor"] = json!((1.0 - 2.0 * border).clamp(-1.0, 1.0));

    // Outlines: whether there is one, its width in meters, and its color.
    let line = if s.has("_TL_LineWidth") {
        let on = if s.has("_TL_Enable") { s.is_on("_TL_Enable") } else { true };
        (on && kind.contains("outline"), s.number("_TL_LineWidth", 0.0) * 0.01)
    } else if s.has("_EnableOutlines") {
        (s.is_on("_EnableOutlines"), s.number("_LineWidth", 0.0) * 0.01)
    } else if s.has("_OutlineWidthMode") {
        (s.is_on("_OutlineWidthMode"), s.number("_OutlineWidth", 0.0) * 0.01)
    } else if s.has("_Outline_Width") {
        (true, s.number("_Outline_Width", 0.0) * 0.001)
    } else {
        let on = kind.contains("outline") || s.is_on("_UseOutline");
        (on, s.number("_OutlineWidth", 0.0) * 0.01)
    };
    if line.0 && line.1 > 0.0 {
        let tint = s.color(&["_TL_LineColor", "_LineColor", "_OutlineColor", "_Outline_Color"]);
        out["outlineWidthMode"] = json!("worldCoordinates");
        out["outlineWidthFactor"] = json!(line.1.min(0.05));
        out["outlineColorFactor"] = json!(rgb(tint.unwrap_or([0.0, 0.0, 0.0, 1.0])));
        out["outlineLightingMixFactor"] = json!(1.0);
        let mask = ["_OutlineWidthMask", "_TL_MaskTex", "_OutlineMask", "_OutlineWidthTexture"];
        out["outlineWidthMultiplyTexture"] = s.texture(&mask, pictures).unwrap_or_default();
    }

    if s.is_on("_UseRim") {
        let c = s.color(&["_RimColor"]).unwrap_or([0.0; 4]);
        out["parametricRimColorFactor"] = json!(rgb(c).map(|v| v * c[3].clamp(0.0, 1.0)));
        out["parametricRimFresnelPowerFactor"] = json!(s.number("_RimFresnelPower", 3.5).max(0.1));
        out["rimLightingMixFactor"] = json!(s.number("_RimEnableLighting", 1.0).clamp(0.0, 1.0));
    }
    // Only those that add light have a match.
    if s.is_on("_UseMatCap") && [1.0, 2.0].contains(&s.number("_MatCapBlendMode", 1.0)) {
        if let Some(mut matcap) = s.texture(&["_MatCapTex"], pictures) {
            matcap.as_object_mut().map(|m| m.remove("extensions"));
            let c = s.color(&["_MatCapColor"]).unwrap_or([1.0; 4]);
            let strength = s.number("_MatCapBlend", 1.0) * c[3];
            out["matcapTexture"] = matcap;
            out["matcapFactor"] = json!(rgb(c).map(|v| (v * strength).clamp(0.0, 1.0)));
            out["rimMultiplyTexture"] = s.texture(&["_MatCapBlendMask"], pictures).unwrap_or_default();
        }
    }
    if alpha == 2 && s.number("_ZWrite", 1.0) != 0.0 {
        out["transparentWithZWrite"] = json!(true);
    }
    without_null(out)
}
