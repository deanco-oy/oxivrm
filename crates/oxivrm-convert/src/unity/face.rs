//! Faces: mouth shapes, blinks and moods.

use serde_json::Value;

use super::{
    project::{SKINNED, float, is_on, list, reference},
    rig::Rig,
    yaml::documents,
};

/// One shape of a mesh, and its weight from 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Bind {
    /// The item with the mesh.
    pub item: usize,
    pub shape: String,
    pub weight: f32,
}

#[derive(Debug, Clone)]
pub struct Face {
    pub name: String,
    /// Whether every VRM program knows the name.
    pub preset: bool,
    pub binds: Vec<Bind>,
    /// Whether it closes or changes the eyes and the mouth, so that blinks and speech rest.
    pub whole: bool,
}

/// Names of shapes for each expression, the surest first.
const NAMES: [(&str, &[&str]); 13] = [
    ("aa", &["vrc.v_aa", "v_aa", "mth_a", "mouth_a", "あ", "aa", "a"]),
    ("ih", &["vrc.v_ih", "v_ih", "mth_i", "mouth_i", "い", "ih", "i"]),
    ("ou", &["vrc.v_ou", "v_ou", "mth_u", "mouth_u", "う", "ou", "u"]),
    ("ee", &["vrc.v_e", "v_e", "mth_e", "mouth_e", "え", "ee", "e"]),
    ("oh", &["vrc.v_oh", "v_oh", "mth_o", "mouth_o", "お", "oh", "o"]),
    ("blink", &["vrc.blink", "blink", "eye_blink", "eye_close", "まばたき", "eyes_closed", "close"]),
    ("blinkLeft", &["blink_l", "blink_left", "eye_blink_l", "wink_l", "ウィンク", "eyeblinkleft"]),
    ("blinkRight", &["blink_r", "blink_right", "eye_blink_r", "wink_r", "ウィンク右", "eyeblinkright"]),
    ("happy", &["happy", "smile", "joy", "笑顔", "笑い", "にこり", "喜び", "うれしい"]),
    ("angry", &["angry", "anger", "怒り", "怒る", "おこ"]),
    ("sad", &["sad", "sorrow", "cry", "悲しい", "悲しむ", "困る", "哀"]),
    ("relaxed", &["relaxed", "fun", "なごみ", "楽しい"]),
    ("surprised", &["surprised", "surprise", "びっくり", "驚き", "驚く"]),
];

/// The mouth shapes that VRM has, by their place in the list of the editor's scripts.
const MOUTH: [(usize, &str); 5] = [(10, "aa"), (11, "ee"), (12, "ih"), (13, "oh"), (14, "ou")];

/// More are not made of animations.
const MAX_CLIPS: usize = 64;

/// The shapes of each mesh, by item.
pub type Shapes<'a> = dyn Fn(usize) -> Vec<String> + 'a;

pub fn read(rig: &Rig, descriptor: Option<&Value>, shapes: &Shapes) -> Vec<Face> {
    let mut out: Vec<Face> = Vec::new();
    let mut add = |name: &str, binds: Vec<Bind>, preset: bool| {
        if !binds.is_empty() && !out.iter().any(|f| f.name == name) {
            let whole = !preset || ["happy", "angry", "sad", "relaxed", "surprised"].contains(&name);
            out.push(Face { name: name.to_owned(), preset, binds, whole });
        }
    };
    let mut face = None;
    if let Some(d) = descriptor {
        if let Some(item) = rig.item(&d["VisemeSkinnedMesh"]) {
            face = Some(item);
            let own = shapes(item);
            for (i, name) in MOUTH {
                let shape = d["VisemeBlendShapes"][i].as_str().unwrap_or_default().to_owned();
                if own.contains(&shape) {
                    add(name, vec![Bind { item, shape, weight: 1.0 }], true);
                }
            }
        }
        let eyes = &d["customEyeLookSettings"];
        if is_on(&d["enableEyeLook"]) && float(&eyes["eyelidType"], 0.0) == 2.0 {
            if let Some(item) = rig.item(&eyes["eyelidsSkinnedMesh"]) {
                face = face.or(Some(item));
                let shape = numbers(&eyes["eyelidsBlendshapes"]).first().copied().unwrap_or(-1);
                let shape = usize::try_from(shape).ok().and_then(|i| shapes(item).get(i).cloned());
                if let Some(shape) = shape {
                    add("blink", vec![Bind { item, shape, weight: 1.0 }], true);
                }
            }
        }
    }
    let moods = ["happy", "angry", "sad", "relaxed", "surprised"];
    if let (Some(d), Some(face)) = (descriptor, face) {
        for (name, binds) in clips(rig, d, face, shapes) {
            let is = |mood: &&str| {
                let words = NAMES.iter().find(|n| n.0 == *mood).map_or(&[][..], |n| n.1);
                let name = name.to_lowercase();
                words.iter().any(|w| name.contains(w))
            };
            if let Some(mood) = moods.iter().find(|m| is(m)) {
                add(mood, binds.clone(), true);
            }
            add(&name, binds, false);
        }
    }
    // What nobody set up is found by the names of the shapes.
    let meshes: Vec<(usize, Vec<String>)> = rig
        .parts(SKINNED)
        .filter(|(i, _)| rig.items[*i].shown && face.is_none_or(|f| f == *i))
        .map(|(i, _)| (i, shapes(i)))
        .collect();
    let plain = |name: &str| name.to_lowercase().replace([' ', '-', '.'], "_");
    for (name, words) in NAMES {
        let found = words.iter().find_map(|word| {
            meshes.iter().find_map(|(item, shapes)| {
                let shape = shapes.iter().find(|s| plain(s) == plain(word))?;
                Some(Bind { item: *item, shape: shape.clone(), weight: 1.0 })
            })
        });
        add(name, found.into_iter().collect(), true);
    }
    out
}

/// Numbers in a list, or written as one text of bytes.
fn numbers(value: &Value) -> Vec<i32> {
    if let Some(text) = value.as_str() {
        let digit = |i: usize| text.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok()).unwrap_or(0);
        let whole = |i: usize| i32::from_le_bytes([0, 2, 4, 6].map(|k| digit(i * 8 + k)));
        return (0..text.len() / 8).map(whole).collect();
    }
    list(value).iter().map(|v| float(v, -1.0) as i32).collect()
}

/// The faces that the avatar's animations make, for example with the gestures of a hand.
fn clips(rig: &Rig, descriptor: &Value, face: usize, shapes: &Shapes) -> Vec<(String, Vec<Bind>)> {
    let project = rig.project;
    let layers = list(&descriptor["baseAnimationLayers"]).iter();
    // The fifth kind of layer is the one for faces.
    let effects = layers.filter(|l| float(&l["type"], 0.0) == 5.0);
    let mut files: Vec<String> = Vec::new();
    for controller in effects.filter_map(|l| reference(&l["animatorController"])) {
        let Some(asset) = project.assets.get(&controller.file) else { continue };
        for document in documents(&asset.data) {
            let motions = match document.class {
                1102 => vec![&document.value["m_Motion"]],
                206 => list(&document.value["m_Childs"]).iter().map(|c| &c["m_Motion"]).collect(),
                _ => continue,
            };
            for motion in motions.into_iter().filter_map(reference) {
                if !motion.file.is_empty() && !files.contains(&motion.file) {
                    files.push(motion.file);
                }
            }
        }
    }
    let (own, name) = (shapes(face), &rig.items[face].name);
    let mut out = Vec::new();
    for file in files {
        let Some(clip) = project.main_object(&file, 74) else { continue };
        let others =
            ["m_RotationCurves", "m_PositionCurves", "m_ScaleCurves", "m_EulerCurves", "m_PPtrCurves"];
        if others.iter().any(|k| !list(&clip[*k]).is_empty()) {
            continue;
        }
        let mut binds = Vec::new();
        let mut only_face = true;
        for curve in list(&clip["m_FloatCurves"]) {
            let shape = curve["attribute"].as_str().and_then(|a| a.strip_prefix("blendShape."));
            let path = curve["path"].as_str().unwrap_or_default();
            let (Some(shape), true) = (shape, path.rsplit('/').next() == Some(name)) else {
                only_face = false;
                break;
            };
            let keys = list(&curve["curve"]["m_Curve"]);
            let weight = keys.last().map_or(0.0, |k| float(&k["value"], 0.0)) / 100.0;
            if weight > 0.0 && own.iter().any(|s| s == shape) {
                binds.push(Bind { item: face, shape: shape.to_owned(), weight: weight.min(1.0) });
            }
        }
        if only_face && !binds.is_empty() && out.len() < MAX_CLIPS {
            out.push((clip["m_Name"].as_str().unwrap_or_default().to_owned(), binds));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_come_in_two_forms() {
        assert_eq!(numbers(&json!("1f000000ffffffff00010000")), [31, -1, 256]);
        assert_eq!(numbers(&json!(["3", "-1"])), [3, -1]);
        assert_eq!(numbers(&json!("ああああ")), [0]);
    }
}
