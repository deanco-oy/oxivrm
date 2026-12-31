//! Opens a small package made here, as real avatars have their own licenses.
#![cfg(feature = "avatars")]

use std::fmt::Write;

use oxivrm::{Bone, Gltf, Vrm, glam::Vec3};
use oxivrm_convert::{AvatarOptions, Error, UnityPackage};
use serde_json::Value;

/// A name, the parent, and the place in centimeters.
const BONES: [(&str, Option<usize>, [f32; 3]); 18] = [
    ("Hips", None, [0.0, 100.0, 0.0]),
    ("Spine", Some(0), [0.0, 120.0, 0.0]),
    ("Neck", Some(1), [0.0, 150.0, 0.0]),
    ("Head", Some(2), [0.0, 160.0, 0.0]),
    // These hang down a little.
    ("Arm_L", Some(1), [15.0, 145.0, 0.0]),
    ("Elbow_L", Some(4), [35.0, 130.0, 0.0]),
    ("Hand_L", Some(5), [55.0, 115.0, 0.0]),
    ("Arm_R", Some(1), [-15.0, 145.0, 0.0]),
    ("Elbow_R", Some(7), [-35.0, 130.0, 0.0]),
    ("Hand_R", Some(8), [-55.0, 115.0, 0.0]),
    ("Leg_L", Some(0), [10.0, 95.0, 0.0]),
    ("Knee_L", Some(10), [10.0, 50.0, 0.0]),
    ("Foot_L", Some(11), [10.0, 8.0, 0.0]),
    ("Leg_R", Some(0), [-10.0, 95.0, 0.0]),
    ("Knee_R", Some(13), [-10.0, 50.0, 0.0]),
    ("Foot_R", Some(14), [-10.0, 8.0, 0.0]),
    ("Hair", Some(3), [0.0, 170.0, -10.0]),
    ("Hair_end", Some(16), [0.0, 150.0, -10.0]),
];

const HUMAN: [(&str, &str); 15] = [
    ("Hips", "Hips"),
    ("Spine", "Spine"),
    ("Head", "Head"),
    ("LeftUpperArm", "Arm_L"),
    ("LeftLowerArm", "Elbow_L"),
    ("LeftHand", "Hand_L"),
    ("RightUpperArm", "Arm_R"),
    ("RightLowerArm", "Elbow_R"),
    ("RightHand", "Hand_R"),
    ("LeftUpperLeg", "Leg_L"),
    ("LeftLowerLeg", "Knee_L"),
    ("LeftFoot", "Foot_L"),
    ("RightUpperLeg", "Leg_R"),
    ("RightLowerLeg", "Knee_R"),
    ("RightFoot", "Foot_R"),
];

fn numbers(name: &str, values: &[f32]) -> String {
    let text: Vec<String> = values.iter().map(f32::to_string).collect();
    format!("{name}: *{} {{ a: {} }}\n", values.len(), text.join(","))
}

/// A model with a triangle at each bone. `front` is 1, or -1 to have it look backwards.
fn model(front: f32) -> String {
    let place = |i: usize| Vec3::from(BONES[i].2) * Vec3::new(front, 1.0, front);
    let (mut objects, mut links) = (String::new(), String::new());
    let mut points = Vec::new();
    let mut corners = String::new();
    for (i, (name, parent, _)) in BONES.iter().enumerate() {
        let [x, y, z] = (place(i) - parent.map_or(Vec3::ZERO, place)).to_array();
        let id = 100 + i;
        let shift = format!("P: \"Lcl Translation\", \"Lcl Translation\", \"\", \"A\", {x}, {y}, {z}");
        writeln!(objects, "Model: {id}, \"Model::{name}\", \"LimbNode\" {{ Properties70: {{\n{shift}\n}} }}")
            .unwrap();
        writeln!(links, "C: \"OO\", {id}, {}", parent.map_or(0, |p| 100 + p)).unwrap();
        for step in [Vec3::ZERO, Vec3::X * 2.0, Vec3::Y * 2.0] {
            points.extend((place(i) + step).to_array());
        }
        let first = i * 3;
        write!(corners, "{}{first},{},-{}", if i > 0 { "," } else { "" }, first + 1, first + 3).unwrap();
        let [x, y, z] = (-place(i)).to_array();
        let to_bone = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, z, 1.0];
        writeln!(
            objects,
            "Deformer: {}, \"SubDeformer::\", \"Cluster\" {{\nIndexes: *3 {{ a: {first},{},{} }}\n{}{}}}",
            200 + i,
            first + 1,
            first + 2,
            numbers("Weights", &[1.0; 3]),
            numbers("Transform", &to_bone),
        )
        .unwrap();
        writeln!(links, "C: \"OO\", {}, 20\nC: \"OO\", {id}, {}", 200 + i, 200 + i).unwrap();
    }
    // Three shapes, which move the triangle of the head.
    for (i, name) in ["Mouth A", "Lids", "Grin", "Unused"].iter().enumerate() {
        let (channel, shape) = (300 + i, 310 + i);
        writeln!(objects, "Deformer: {channel}, \"SubDeformer::{name}\", \"BlendShapeChannel\" {{ }}")
            .unwrap();
        let moves = numbers("Vertices", &[0.0, -1.0 - i as f32, 0.0]);
        writeln!(
            objects,
            "Geometry: {shape}, \"Geometry::{name}\", \"Shape\" {{\nIndexes: *1 {{ a: 9 }}\n{moves}}}"
        )
        .unwrap();
        writeln!(links, "C: \"OO\", {channel}, 21\nC: \"OO\", {shape}, {channel}").unwrap();
    }
    format!(
        "; FBX 7.4.0 project file\nFBXHeaderExtension: {{\nFBXVersion: 7400\n}}\nObjects: {{\n{objects}\
         Geometry: 11, \"Geometry::Body\", \"Mesh\" {{\n{}PolygonVertexIndex: *{} {{ a: {corners} }}\n}}\n\
         Model: 10, \"Model::Body\", \"Mesh\" {{ }}\nMaterial: 12, \"Material::Skin\", \"\" {{ }}\n\
         Deformer: 20, \"Deformer::\", \"Skin\" {{ }}\nDeformer: 21, \"Deformer::\", \"BlendShape\" {{ }}\n}}\n\
         Connections: {{\n{links}C: \"OO\", 10, 0\nC: \"OO\", 11, 10\nC: \"OO\", 12, 10\nC: \"OO\", 20, 11\n\
         C: \"OO\", 21, 11\n}}\n",
        numbers("Vertices", &points),
        BONES.len() * 3,
    )
}

fn model_settings() -> String {
    let mut human = String::new();
    for (bone, name) in HUMAN {
        write!(human, "    - boneName: {name}\n      humanName: {bone}\n").unwrap();
    }
    // Some parts have old numbers. The root gets the usual ones.
    format!(
        "fileFormatVersion: 2\nguid: {MODEL}\nModelImporter:\n  fileIDToRecycleName:\n    13700000: Body\n    \
         400000: Hair\n  meshes:\n    globalScale: 1\n    useFileScale: 1\n  humanDescription:\n    human:\n{human}"
    )
}

const MODEL: &str = "a0000000000000000000000000000001";
const SCENE: &str = "a0000000000000000000000000000002";
const SKIN: &str = "a0000000000000000000000000000003";
const PICTURE: &str = "a0000000000000000000000000000004";
const FACES: &str = "a0000000000000000000000000000005";
const GRIN: &str = "a0000000000000000000000000000006";
const TERMS: &str = "a0000000000000000000000000000007";

/// The numbers of the root of any model.
const ROOT: i64 = 919_132_149_155_446_097;

fn scene() -> String {
    let of_model = |id: i64| format!("{{fileID: {id}, guid: {MODEL}, type: 3}}");
    let visemes: String = (0..15).map(|i| if i == 10 { "  - Mouth A\n" } else { "  - None\n" }).collect();
    format!(
        "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n\
--- !u!1001 &50
PrefabInstance:
  m_Modification:
    m_TransformParent: {{fileID: 0}}
    m_Modifications:
    - target: {root}
      propertyPath: m_Name
      value: Somebody
      objectReference: {{fileID: 0}}
    m_RemovedComponents: []
  m_SourcePrefab: {{fileID: 100100000, guid: {MODEL}, type: 3}}
--- !u!1 &51 stripped
GameObject:
  m_CorrespondingSourceObject: {root}
  m_PrefabInstance: {{fileID: 50}}
--- !u!137 &52 stripped
SkinnedMeshRenderer:
  m_CorrespondingSourceObject: {body}
  m_PrefabInstance: {{fileID: 50}}
--- !u!4 &53 stripped
Transform:
  m_CorrespondingSourceObject: {hair}
  m_PrefabInstance: {{fileID: 50}}
--- !u!114 &60
MonoBehaviour:
  m_GameObject: {{fileID: 51}}
  m_Enabled: 1
  ViewPosition: {{x: 0, y: 1.65, z: 0.05}}
  VisemeSkinnedMesh: {{fileID: 52}}
  VisemeBlendShapes:
{visemes}  enableEyeLook: 1
  customEyeLookSettings:
    eyelidType: 2
    eyelidsSkinnedMesh: {{fileID: 52}}
    eyelidsBlendshapes: 01000000ffffffffffffffff
  baseAnimationLayers:
  - isEnabled: 0
    type: 5
    animatorController: {{fileID: 9100000, guid: {FACES}, type: 2}}
--- !u!114 &61
MonoBehaviour:
  m_GameObject: {{fileID: 51}}
  m_Enabled: 1
  rootTransform: {{fileID: 53}}
  pull: 0.2
  spring: 0.6
  gravity: 0.5
  multiChildType: 0
  radius: 0.02
",
        root = of_model(ROOT),
        body = of_model(13_700_000),
        hair = of_model(400_000),
    )
}

/// One red pixel, in a format that VRM does not have.
fn picture() -> Vec<u8> {
    let mut out = vec![0; 18];
    (out[2], out[12], out[14], out[16]) = (2, 1, 1, 24);
    out.extend([0, 0, 255]);
    out
}

type Files = Vec<(&'static str, &'static str, Vec<u8>, String)>;

fn files(front: f32) -> Files {
    let skin = format!(
        "%YAML 1.1\n--- !u!21 &2100000\nMaterial:\n  m_Name: Skin\n  m_SavedProperties:\n    m_TexEnvs:\n    \
         - _MainTex:\n        m_Texture: {{fileID: 2800000, guid: {PICTURE}, type: 3}}\n        \
         m_Scale: {{x: 1, y: 1}}\n        m_Offset: {{x: 0, y: 0}}\n    m_Floats: []\n    m_Colors:\n    \
         - _Color: {{r: 1, g: 0.5, b: 1, a: 1}}\n"
    );
    let faces = format!(
        "%YAML 1.1\n--- !u!1102 &1\nAnimatorState:\n  m_Motion: {{fileID: 7400000, guid: {GRIN}, type: 2}}\n"
    );
    let grin = "%YAML 1.1\n--- !u!74 &7400000\nAnimationClip:\n  m_Name: \"\\u7B11\\u9854\"\n  m_FloatCurves:\n  \
                - curve:\n      m_Curve:\n      - time: 0\n        value: 50\n    attribute: blendShape.Grin\n    \
                path: Body\n    classID: 137\n";
    vec![
        (MODEL, "Assets/Somebody/Somebody.fbx", model(front).into_bytes(), model_settings()),
        (SCENE, "Assets/Somebody/Somebody.prefab", scene().into_bytes(), String::new()),
        (SKIN, "Assets/Somebody/Skin.mat", skin.into_bytes(), String::new()),
        (PICTURE, "Assets/Somebody/skin.tga", picture(), String::new()),
        (FACES, "Assets/Somebody/Faces.controller", faces.into_bytes(), String::new()),
        (GRIN, "Assets/Somebody/Grin.anim", grin.into(), String::new()),
        (TERMS, "Assets/Somebody/License.txt", b"Be kind.".to_vec(), String::new()),
    ]
}

fn pack(files: &Files) -> Vec<u8> {
    let mut archive = Vec::new();
    let mut add = |name: String, data: &[u8]| {
        let mut header = [0; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        header[156] = b'0';
        archive.extend(header);
        archive.extend(data);
        archive.resize(archive.len().next_multiple_of(512), 0);
    };
    for (id, path, data, meta) in files {
        add(format!("{id}/asset"), data);
        add(format!("{id}/asset.meta"), meta.as_bytes());
        add(format!("{id}/pathname"), path.as_bytes());
    }
    archive.resize(archive.len() + 1024, 0);
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0];
    out.extend(miniz_oxide::deflate::compress_to_vec(&archive, 6));
    out.extend([0; 8]);
    out
}

fn inside(vrm: &[u8]) -> Value {
    let size = u32::from_le_bytes(vrm[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&vrm[20..20 + size]).unwrap()
}

fn check(front: f32) {
    let package = UnityPackage::open(&pack(&files(front))).unwrap();
    let avatars: Vec<_> = package.avatars().collect();
    assert_eq!(avatars.len(), 1);
    assert_eq!((&*avatars[0].name, &*avatars[0].path), ("Somebody", "Assets/Somebody/Somebody.prefab"));
    let options = AvatarOptions { authors: vec!["Me".into()], ..AvatarOptions::default() };
    let made = package.convert(0, &options).unwrap();
    assert!(made.notes.iter().any(|n| n.starts_with("Assets/Somebody/License.txt")), "{:?}", made.notes);

    let gltf = Gltf::from_slice(&made.vrm).unwrap();
    let mut vrm = Vrm::from_gltf(&gltf).unwrap();
    for _ in 0..60 {
        vrm.update(1.0 / 60.0);
    }
    let json = inside(&made.vrm);
    let nodes = json["nodes"].as_array().unwrap();
    let humanoid = &json["extensions"]["VRMC_vrm"]["humanoid"]["humanBones"];
    // It stands in a T-pose, 1.6 m up to the head, and looks along +Z.
    let mut parents = vec![None; nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        for child in node["children"].as_array().into_iter().flatten() {
            parents[child.as_u64().unwrap() as usize] = Some(i);
        }
    }
    let local = |i: usize| {
        let list = |key: &str| {
            let list = nodes[i][key].as_array().into_iter().flatten();
            list.map(|v| v.as_f64().unwrap() as f32).collect::<Vec<_>>()
        };
        let (at, turn) = (list("translation"), list("rotation"));
        let turn =
            <[f32; 4]>::try_from(turn).map_or(oxivrm::glam::Quat::IDENTITY, oxivrm::glam::Quat::from_array);
        (<[f32; 3]>::try_from(at).map_or(Vec3::ZERO, Vec3::from), turn)
    };
    let place = |bone: Bone| {
        let mut at = Some(humanoid[bone.name()]["node"].as_u64().unwrap() as usize);
        let mut place = Vec3::ZERO;
        while let Some(i) = at {
            let (shift, turn) = local(i);
            place = shift + turn * place;
            at = parents[i];
        }
        place
    };
    let near = |bone, [x, y, z]: [f32; 3]| {
        let (is, wanted) = (place(bone), Vec3::new(x, y, z));
        assert!(is.distance(wanted) < 1e-3, "{bone:?} is at {is} and not {wanted}");
    };
    near(Bone::Head, [0.0, 1.6, 0.0]);
    near(Bone::LeftUpperArm, [0.15, 1.45, 0.0]);
    near(Bone::LeftHand, [0.65, 1.45, 0.0]);
    near(Bone::RightHand, [-0.65, 1.45, 0.0]);
    near(Bone::LeftFoot, [0.1, 0.08, 0.0]);

    let faces = &json["extensions"]["VRMC_vrm"]["expressions"];
    let weight = |face: &Value| face["morphTargetBinds"][0]["weight"].as_f64();
    assert_eq!(weight(&faces["preset"]["aa"]), Some(1.0));
    assert_eq!(weight(&faces["preset"]["blink"]), Some(1.0));
    assert_eq!(weight(&faces["preset"]["happy"]), Some(0.5));
    assert_eq!(weight(&faces["custom"]["笑顔"]), Some(0.5));
    assert_eq!(json["meshes"][0]["primitives"][0]["targets"].as_array().unwrap().len(), 3);

    let springs = json["extensions"]["VRMC_springBone"]["springs"].as_array().unwrap();
    assert_eq!(springs.len(), 1);
    let joints = springs[0]["joints"].as_array().unwrap();
    let names: Vec<_> = joints.iter().map(|j| &nodes[j["node"].as_u64().unwrap() as usize]["name"]).collect();
    assert_eq!(names[..2], ["Hair", "Hair_end"]);

    assert_eq!(json["images"][0]["mimeType"], "image/png");
    assert!(json["materials"][0]["extensions"].get("VRMC_materials_mtoon").is_some());
    let meta = &json["extensions"]["VRMC_vrm"]["meta"];
    assert_eq!((&meta["name"], &meta["authors"][0]), (&"Somebody".into(), &"Me".into()));
    assert_eq!(meta["avatarPermission"], "onlyAuthor");
}

#[test]
fn an_avatar_becomes_vrm() {
    check(1.0);
}

#[test]
fn models_that_look_backwards_are_turned() {
    check(-1.0);
}

#[test]
fn all_shapes_stay_if_wanted() {
    let package = UnityPackage::open(&pack(&files(1.0))).unwrap();
    let options = AvatarOptions { all_shapes: true, ..AvatarOptions::default() };
    let made = package.convert(0, &options).unwrap();
    assert_eq!(inside(&made.vrm)["meshes"][0]["primitives"][0]["targets"].as_array().unwrap().len(), 4);
    assert!(matches!(package.convert(1, &options), Err(Error::NoAvatar(_))));
}

#[test]
fn toon_shaders_become_mtoon() {
    let mut files = files(1.0);
    let settings = "    m_Floats:\n    - _UseShadow: 1\n    - _ShadowBorder: 0.6\n    - _ShadowBlur: 0.2\n    \
                    - _ShadowStrength: 1\n    - _UseOutline: 1\n    - _OutlineWidth: 0.1\n    - _UseRim: 1\n    \
                    m_Colors:\n    - _ShadowColor: {r: 0.5, g: 0.5, b: 0.5, a: 1}\n    \
                    - _RimColor: {r: 1, g: 1, b: 1, a: 0.5}\n";
    let skin = String::from_utf8(files[2].2.clone()).unwrap();
    files[2].2 = skin.replace("    m_Floats: []\n    m_Colors:\n", settings).into_bytes();
    let made = UnityPackage::open(&pack(&files)).unwrap().convert(0, &AvatarOptions::default()).unwrap();
    let toon = &inside(&made.vrm)["materials"][0]["extensions"]["VRMC_materials_mtoon"];
    let near = |value: &Value, wanted: f64| {
        let is = value.as_f64().unwrap();
        assert!((is - wanted).abs() < 1e-4, "{is} and not {wanted}: {toon}");
    };
    near(&toon["shadingToonyFactor"], 0.8);
    near(&toon["shadingShiftFactor"], -0.2);
    // Half as bright on a screen is a fifth as much light.
    near(&toon["shadeColorFactor"][0], 0.21404);
    near(&toon["parametricRimColorFactor"][0], 0.5);
    assert_eq!(toon["outlineWidthMode"], "worldCoordinates");
    near(&toon["outlineWidthFactor"], 0.001);
}

#[test]
fn packages_without_avatars_say_so() {
    let mut files = files(1.0);
    files.retain(|f| f.0 == TERMS);
    assert!(matches!(UnityPackage::open(&pack(&files)), Err(Error::NoAvatar(_))));
    assert!(UnityPackage::open(b"glTF").is_err());
}

#[test]
fn damaged_packages_do_no_harm() {
    let whole = pack(&files(1.0));
    for end in (0..whole.len()).step_by(whole.len() / 50) {
        assert!(UnityPackage::open(&whole[..end]).is_err());
    }
    // Files inside that are damaged: any answer is fine, as long as there is one.
    let mut state = 1_u32;
    let mut random = |below: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize % below
    };
    for round in 0..300 {
        let mut files = files(1.0);
        let which = round % files.len();
        let data = if round % 11 == 0 { None } else { Some(&mut files[which].2) };
        if let Some(data) = data {
            for _ in 0..=random(4) {
                let at = random(data.len());
                data[at] = *b"0-9{}:, \n&\xff".get(random(11)).unwrap();
            }
        } else {
            let settings = files[0].3.len();
            files[0].3.truncate(random(settings));
        }
        if let Ok(package) = UnityPackage::open(&pack(&files)) {
            if let Ok(made) = package.convert(0, &AvatarOptions::default()) {
                // What comes out can be read, whatever it looks like.
                Gltf::from_slice(&made.vrm).unwrap();
            }
        }
    }
}

#[test]
fn numbers_that_are_too_large_leave_a_readable_file() {
    let mut files = files(1.0);
    let skin = String::from_utf8_lossy(&files[2].2).replace("r: 1,", "r: 1e38,");
    files[2].2 = skin.into_bytes();
    let made = UnityPackage::open(&pack(&files)).unwrap().convert(0, &AvatarOptions::default()).unwrap();
    Vrm::from_gltf(&Gltf::from_slice(&made.vrm).unwrap()).unwrap();
}

/// Writes the package that the tests of oxivrm-web open.
#[test]
#[ignore = "only after changes to the package"]
fn write_the_package() {
    std::fs::write("../oxivrm-web/tests/somebody.unitypackage", pack(&files(1.0))).unwrap();
}
