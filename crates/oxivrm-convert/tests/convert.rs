//! Converts small files made here, as real animations have their own licenses.

use std::collections::HashMap;

use oxivrm::{
    Bone, Gltf,
    glam::{EulerRot, Quat, Vec3},
};
use oxivrm_convert::{Converter, Error, Motion, convert};

/// A name, the parent, the offset in centimeters, and Euler angles in degrees,
/// which turn X first, for the first and the last key.
type Joint = (&'static str, Option<usize>, [f32; 3], [[f32; 3]; 2]);

const STILL: [[f32; 3]; 2] = [[0.0; 3]; 2];

/// Someone lowers the left arm, bends the left elbow forward and walks 1 m.
/// The arms rest `lowered` degrees below a T-pose.
fn person(lowered: f32) -> Vec<Joint> {
    let arm = |side: f32, length: f32| {
        let (y, x) = lowered.to_radians().sin_cos();
        [side * length * x, -length * y, 0.0]
    };
    let down = lowered - 90.0;
    vec![
        ("Hips", None, [0.0, 100.0, 0.0], [[0.0; 3], [0.0, 30.0, 0.0]]),
        ("Spine", Some(0), [0.0, 20.0, 0.0], [[0.0; 3], [10.0, 0.0, 0.0]]),
        ("Neck", Some(1), [0.0, 30.0, 0.0], STILL),
        ("Head", Some(2), [0.0, 10.0, 0.0], STILL),
        ("LeftArm", Some(1), [15.0, 25.0, 0.0], [[0.0, 0.0, lowered], [0.0, 0.0, down]]),
        ("LeftForeArm", Some(4), arm(1.0, 25.0), [[0.0; 3], [-45.0, 0.0, 0.0]]),
        ("LeftHand", Some(5), arm(1.0, 25.0), STILL),
        ("RightArm", Some(1), [-15.0, 25.0, 0.0], [[0.0, 0.0, -lowered]; 2]),
        ("RightForeArm", Some(7), arm(-1.0, 25.0), STILL),
        ("RightHand", Some(8), arm(-1.0, 25.0), STILL),
        ("LeftUpLeg", Some(0), [10.0, -5.0, 0.0], [[0.0; 3], [-40.0, 0.0, 0.0]]),
        ("LeftLeg", Some(10), [0.0, -45.0, 0.0], [[0.0; 3], [60.0, 0.0, 0.0]]),
        ("LeftFoot", Some(11), [0.0, -42.0, 0.0], STILL),
        ("LeftToeBase", Some(12), [0.0, -8.0, 12.0], STILL),
        ("RightUpLeg", Some(0), [-10.0, -5.0, 0.0], STILL),
        ("RightLeg", Some(14), [0.0, -45.0, 0.0], STILL),
        ("RightFoot", Some(15), [0.0, -42.0, 0.0], STILL),
        ("RightToeBase", Some(16), [0.0, -8.0, 12.0], STILL),
    ]
}

/// The hips at the end of the walk.
const END: [f32; 3] = [0.0, 95.0, 100.0];

fn turn([x, y, z]: [f32; 3]) -> Quat {
    Quat::from_euler(EulerRot::ZYX, z.to_radians(), y.to_radians(), x.to_radians())
}

fn bvh(joints: &[Joint], text: &mut String, at: usize) {
    let (name, parent, [x, y, z], _) = joints[at];
    let kind = if parent.is_none() { "HIERARCHY\nROOT" } else { "JOINT" };
    *text += &format!("{kind} {name}\n{{\nOFFSET {x} {y} {z}\n");
    *text += match parent {
        None => "CHANNELS 6 Xposition Yposition Zposition Zrotation Yrotation Xrotation\n",
        Some(_) => "CHANNELS 3 Zrotation Yrotation Xrotation\n",
    };
    for child in (0..joints.len()).filter(|i| joints[*i].1 == Some(at)) {
        bvh(joints, text, child);
    }
    *text += "}\n";
}

/// Only works while `joints` are in depth-first order, as they are above.
fn bvh_file(joints: &[Joint]) -> Vec<u8> {
    let mut text = String::new();
    bvh(joints, &mut text, 0);
    text += "MOTION\nFrames: 2\nFrame Time: 1.0\n";
    for key in 0..2 {
        let [x, y, z] = if key == 0 { joints[0].2 } else { END };
        text += &format!("{x} {y} {z}");
        for (.., turns) in joints {
            let [x, y, z] = turns[key];
            text += &format!(" {z} {y} {x}");
        }
        text += "\n";
    }
    text.into_bytes()
}

/// An FBX element: its name, its values as in the text format, and children.
struct Element(&'static str, Vec<Value>, Vec<Element>);

enum Value {
    Int(i64),
    Float(f64),
    Text(String),
    Times(Vec<i64>),
    Floats(Vec<f32>),
}

fn property(name: &str, v: [f32; 3]) -> Element {
    let mut values = vec![Value::Text(name.into())];
    values.extend(["", "", "A"].map(|t| Value::Text(t.into())));
    values.extend(v.map(|v| Value::Float(v.into())));
    Element("P", values, vec![])
}

fn fbx(joints: &[Joint]) -> Vec<Element> {
    let text = |t: &str| Value::Text(t.into());
    let int = |name, i| Element(name, vec![Value::Int(i)], vec![]);
    let (mut objects, mut connections) = (Vec::new(), Vec::new());
    let mut connect = |child: i64, parent: i64, at: &str| {
        let kind = if at.is_empty() { "OO" } else { "OP" };
        let mut values = vec![text(kind), Value::Int(child), Value::Int(parent)];
        if !at.is_empty() {
            values.push(text(at));
        }
        connections.push(Element("C", values, vec![]));
    };
    objects.push(Element("AnimationStack", vec![Value::Int(1), text("AnimStack::Walk"), text("")], vec![]));
    objects.push(Element("AnimationLayer", vec![Value::Int(2), text("AnimLayer::"), text("")], vec![]));
    connect(2, 1, "");
    for (i, (name, parent, offset, turns)) in joints.iter().enumerate() {
        let id = 100 + i as i64;
        let properties = vec![
            Element("P", vec![text("RotationActive"), text(""), text(""), text(""), Value::Int(1)], vec![]),
            property("Lcl Translation", *offset),
        ];
        objects.push(Element(
            "Model",
            vec![Value::Int(id), Value::Text(format!("Model::rig:{name}")), text("LimbNode")],
            vec![Element("Properties70", vec![], properties)],
        ));
        connect(id, parent.map_or(0, |p| 100 + p as i64), "");
        let mut curves = |node: i64, at: &str, keys: [[f32; 3]; 2]| {
            objects.push(Element("AnimationCurveNode", vec![Value::Int(node), text(""), text("")], vec![]));
            connect(node, 2, "");
            connect(node, id, at);
            for (axis, name) in ["d|X", "d|Y", "d|Z"].iter().enumerate() {
                let curve = node * 10 + axis as i64;
                let parts = vec![
                    Element("KeyTime", vec![Value::Times(vec![0, 46_186_158_000])], vec![]),
                    Element("KeyValueFloat", vec![Value::Floats(vec![keys[0][axis], keys[1][axis]])], vec![]),
                ];
                objects.push(Element("AnimationCurve", vec![Value::Int(curve), text(""), text("")], parts));
                connect(curve, node, name);
            }
        };
        curves(1000 + id, "Lcl Rotation", *turns);
        if parent.is_none() {
            curves(5000, "Lcl Translation", [*offset, END]);
        }
    }
    vec![
        Element("FBXHeaderExtension", vec![], vec![int("FBXVersion", 7400)]),
        Element("Objects", vec![], objects),
        Element("Connections", vec![], connections),
    ]
}

fn fbx_text(elements: &[Element], out: &mut String) {
    for Element(name, values, children) in elements {
        let list = |numbers: Vec<String>| format!("*{} {{\n a: {}\n}}", numbers.len(), numbers.join(","));
        let values: Vec<String> = values
            .iter()
            .map(|v| match v {
                Value::Int(i) => i.to_string(),
                Value::Float(f) => f.to_string(),
                Value::Text(t) => format!("\"{t}\""),
                Value::Times(t) => list(t.iter().map(i64::to_string).collect()),
                Value::Floats(f) => list(f.iter().map(f32::to_string).collect()),
            })
            .collect();
        *out += &format!("{name}: {}", values.join(", "));
        if !children.is_empty() {
            *out += " {\n";
            fbx_text(children, out);
            *out += "}";
        }
        *out += "\n";
    }
}

fn fbx_text_file(joints: &[Joint]) -> Vec<u8> {
    let mut out = "; FBX 7.4.0 project file\n".to_owned();
    fbx_text(&fbx(joints), &mut out);
    out.into_bytes()
}

fn fbx_binary(elements: &[Element], out: &mut Vec<u8>) {
    for Element(name, values, children) in elements {
        let start = out.len();
        out.extend([0; 12]);
        out.push(name.len() as u8);
        out.extend(name.bytes());
        let first = out.len();
        for value in values {
            match value {
                Value::Int(i) => {
                    out.push(b'L');
                    out.extend(i.to_le_bytes());
                }
                Value::Float(f) => {
                    out.push(b'D');
                    out.extend(f.to_le_bytes());
                }
                Value::Text(t) => {
                    out.push(b'S');
                    out.extend((t.len() as u32).to_le_bytes());
                    out.extend(t.bytes());
                }
                Value::Times(t) => {
                    // One kind of list is compressed.
                    let bytes: Vec<u8> = t.iter().flat_map(|t| t.to_le_bytes()).collect();
                    let packed = miniz_oxide::deflate::compress_to_vec_zlib(&bytes, 6);
                    out.push(b'l');
                    [t.len(), 1, packed.len()].iter().for_each(|n| out.extend((*n as u32).to_le_bytes()));
                    out.extend(packed);
                }
                Value::Floats(f) => {
                    out.push(b'f');
                    [f.len(), 0, f.len() * 4].iter().for_each(|n| out.extend((*n as u32).to_le_bytes()));
                    f.iter().for_each(|f| out.extend(f.to_le_bytes()));
                }
            }
        }
        let size = out.len() - first;
        if !children.is_empty() {
            fbx_binary(children, out);
            out.extend([0; 13]);
        }
        for (i, n) in [out.len(), values.len(), size].into_iter().enumerate() {
            out[start + i * 4..][..4].copy_from_slice(&(n as u32).to_le_bytes());
        }
    }
}

fn fbx_binary_file(joints: &[Joint]) -> Vec<u8> {
    let mut out = b"Kaydara FBX Binary  \0\x1A\0".to_vec();
    out.extend(7400u32.to_le_bytes());
    fbx_binary(&fbx(joints), &mut out);
    out.extend([0; 13]);
    out
}

/// A glTF file in meters below a node that turns it from Z up to Y up.
fn gltf_file(joints: &[Joint]) -> Vec<u8> {
    use oxivrm::glam::FloatExt;
    use serde_json::json;
    let (mut bin, mut views, mut accessors) = (Vec::<u8>::new(), Vec::new(), Vec::new());
    let mut numbers = |values: Vec<f32>, kind: &str, width: usize| {
        views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": values.len() * 4 }));
        accessors.push(json!({ "bufferView": views.len() - 1, "componentType": 5126,
            "count": values.len() / width, "type": kind }));
        values.iter().for_each(|v| bin.extend(v.to_le_bytes()));
        accessors.len() - 1
    };
    // As the other formats mix angles, not rotations, write what they get at 30 frames per second.
    let time = |i: usize| i as f32 / 30.0;
    let times = numbers((0..=30).map(time).collect(), "SCALAR", 1);
    let (mut nodes, mut samplers, mut channels) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (name, _, offset, turns)) in joints.iter().enumerate() {
        let children: Vec<_> = (0..joints.len()).filter(|c| joints[*c].1 == Some(i)).collect();
        let mut node = json!({ "name": name, "translation": offset });
        if !children.is_empty() {
            node["children"] = json!(children);
        }
        nodes.push(node);
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn(|k| a[k].lerp(b[k], t));
        let turns = (0..=30).flat_map(|i| turn(mix(turns[0], turns[1], time(i))).to_array()).collect();
        let mut tracks = vec![("rotation", numbers(turns, "VEC4", 4))];
        if i == 0 {
            let path = (0..=30).flat_map(|i| mix(*offset, END, time(i))).collect();
            tracks.push(("translation", numbers(path, "VEC3", 3)));
        }
        for (path, output) in tracks {
            channels.push(json!({ "sampler": samplers.len(), "target": { "node": i, "path": path } }));
            samplers.push(json!({ "input": times, "output": output }));
        }
    }
    // The skeleton lies on its back inside this node, which stands it up again.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let mut lying = nodes.len();
    nodes.push(json!({ "name": "Armature", "children": [0], "rotation": [half, 0.0, 0.0, half] }));
    nodes.push(
        json!({ "scale": [0.01, 0.01, 0.01], "children": [lying], "rotation": [-half, 0.0, 0.0, half] }),
    );
    lying += 1;
    let mut json = serde_json::to_vec(&json!({
        "nodes": nodes, "scenes": [{ "nodes": [lying] }], "accessors": accessors, "bufferViews": views,
        "buffers": [{ "byteLength": bin.len() }], "animations": [{ "name": "Walk", "samplers": samplers, "channels": channels }],
    }))
    .unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut out = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
    for (kind, chunk) in [(b"JSON", &json), (b"BIN\0", &bin)] {
        out.extend((chunk.len() as u32).to_le_bytes());
        out.extend(kind);
        out.extend(chunk);
    }
    out
}

/// The last key of each bone, and the hips' positions.
fn read(motion: &Motion) -> (HashMap<Bone, Quat>, Vec<Vec3>) {
    motion.animation().unwrap();
    let gltf = Gltf::from_slice(&motion.vrma).unwrap();
    let (mut turns, mut hips) = (HashMap::new(), Vec::new());
    let animation = &gltf.json.animations[0];
    for channel in &animation.channels {
        let values = gltf.read_f32(animation.samplers[channel.sampler].output).unwrap();
        let name = gltf.json.nodes[channel.target.node.unwrap()].name.as_deref().unwrap();
        if channel.target.path == "rotation" {
            let last = values.chunks_exact(4).next_back().unwrap();
            turns.insert(Bone::from_name(name).unwrap(), Quat::from_slice(last));
        } else {
            hips = values.chunks_exact(3).map(Vec3::from_slice).collect();
        }
    }
    (turns, hips)
}

fn assert_walks(motion: &Motion, what: &str) {
    assert!((motion.duration - 1.0).abs() < 1e-3, "{what}: {} s", motion.duration);
    let (turns, hips) = read(motion);
    let expected = [
        (Bone::Hips, [0.0, 30.0, 0.0]),
        (Bone::Spine, [10.0, 0.0, 0.0]),
        (Bone::Head, [0.0; 3]),
        (Bone::LeftUpperArm, [0.0, 0.0, -90.0]),
        (Bone::RightUpperArm, [0.0; 3]),
        (Bone::LeftUpperLeg, [-40.0, 0.0, 0.0]),
        (Bone::LeftLowerLeg, [60.0, 0.0, 0.0]),
    ];
    for (bone, angles) in expected {
        let off = turns[&bone].angle_between(turn(angles)).to_degrees();
        assert!(off < 0.2, "{what}: {bone:?} is off by {off} degrees");
    }
    // The floor is 100 cm below the hips, so the hips are 1 m up and everything keeps its size.
    let (first, last) = (hips[0], hips[hips.len() - 1]);
    assert!(first.distance(Vec3::Y) < 2e-3, "{what}: starts at {first}");
    assert!(last.distance(Vec3::from(END) / 100.0) < 2e-3, "{what}: ends at {last}");
}

#[test]
fn every_format_gives_the_same_animation() {
    for lowered in [0.0, 45.0, 80.0] {
        let person = person(lowered);
        for (what, file) in [
            ("BVH", bvh_file(&person)),
            ("binary FBX", fbx_binary_file(&person)),
            ("text FBX", fbx_text_file(&person)),
            ("glTF", gltf_file(&person)),
        ] {
            let motions = convert(&file).unwrap();
            assert_eq!(motions.len(), 1);
            assert_eq!(motions[0].warnings, [""; 0], "{what}");
            assert_walks(&motions[0], &format!("{what}, arms {lowered} degrees down"));
        }
    }
}

#[test]
fn elbows_keep_their_axis_when_the_arm_is_straightened() {
    for lowered in [0.0f32, 45.0, 80.0] {
        // The forearm turns around the X axis of the rest pose, which the T-pose lifts with the arm.
        let axis = Quat::from_rotation_z(lowered.to_radians()) * Vec3::X;
        let expected = Quat::from_axis_angle(axis, -45f32.to_radians());
        let (turns, _) = read(&convert(&bvh_file(&person(lowered))).unwrap()[0]);
        let off = turns[&Bone::LeftLowerArm].angle_between(expected).to_degrees();
        assert!(off < 0.2, "{lowered}: off by {off}");
    }
}

#[test]
fn in_place_takes_out_the_walk_but_not_the_crouch() {
    let converter = Converter { in_place: true, ..Converter::default() };
    let (_, hips) = read(&converter.convert(&bvh_file(&person(0.0))).unwrap()[0]);
    assert!(hips.iter().all(|h| h.with_y(0.0).length() < 1e-3), "{hips:?}");
    assert!((hips[hips.len() - 1].y - 0.95).abs() < 2e-3);
}

#[test]
fn motion_capture_with_z_up_stands() {
    let mut person = person(0.0);
    let swap = |[x, y, z]: [f32; 3]| [x, -z, y];
    person.iter_mut().for_each(|j| (j.2, j.3) = (swap(j.2), STILL));
    let text = String::from_utf8(bvh_file(&person)).unwrap();
    let text = text.replace("0 95 100 ", "0 -100 95 ");
    let (turns, hips) = read(&convert(text.as_bytes()).unwrap()[0]);
    assert!(turns.values().all(|t| t.angle_between(Quat::IDENTITY) < 0.01));
    assert!(hips[1].distance(Vec3::from(END) / 100.0) < 2e-3, "{hips:?}");
}

// Shift JIS names, as VMD files have them.
const CENTER: &[u8] = b"\x83\x5A\x83\x93\x83\x5E\x81\x5B";
const LEFT_ARM: &[u8] = b"\x8D\xB6\x98\x72";
const LEFT_KNEE: &[u8] = b"\x8D\xB6\x82\xD0\x82\xB4";
const LEFT_FOOT_GOAL: &[u8] = b"\x8D\xB6\x91\xAB\x82\x68\x82\x6A";
const MOUTH_A: &[u8] = b"\x82\xA0";
const BLINK: &[u8] = b"\x82\xDC\x82\xCE\x82\xBD\x82\xAB";
const SMILE: &[u8] = b"\x8F\xCE\x82\xA2";

/// Bones with frame, position and rotation, faces with frame and weight, and
/// goals that are off from the start.
fn vmd(bones: &[(&[u8], u32, [f32; 3], Quat)], faces: &[(&[u8], u32, f32)], off: &[&[u8]]) -> Vec<u8> {
    let name = |name: &[u8], size| (0..size).map(|i| *name.get(i).unwrap_or(&0)).collect::<Vec<u8>>();
    let mut out = name(b"Vocaloid Motion Data 0002", 50);
    out.extend((bones.len() as u32).to_le_bytes());
    for (bone, frame, place, turn) in bones {
        out.extend(name(bone, 15));
        out.extend(frame.to_le_bytes());
        place.iter().chain(&turn.to_array()).for_each(|v| out.extend(v.to_le_bytes()));
        out.extend([20; 8]);
        out.extend([107; 8]);
        out.extend([20; 48]);
    }
    out.extend((faces.len() as u32).to_le_bytes());
    for (face, frame, weight) in faces {
        out.extend(name(face, 15));
        out.extend(frame.to_le_bytes());
        out.extend(weight.to_le_bytes());
    }
    if off.is_empty() {
        return out;
    }
    // No cameras, lights or shadows, and one switch.
    [0, 0, 0, 1, 0].iter().for_each(|n: &u32| out.extend(n.to_le_bytes()));
    out.push(1);
    out.extend((off.len() as u32).to_le_bytes());
    for goal in off {
        out.extend(name(goal, 20));
        out.push(0);
    }
    out
}

/// Where a bone is at the end of an animation, in meters.
fn end_of(motion: &Motion, bone: Bone) -> Vec3 {
    let (turns, hips) = read(motion);
    let gltf = Gltf::from_slice(&motion.vrma).unwrap();
    let offset = |bone: Bone| {
        let node = gltf.json.nodes.iter().find(|n| n.name.as_deref() == Some(bone.name())).unwrap();
        Vec3::from(node.translation.unwrap())
    };
    let mut place = Vec3::ZERO;
    let mut at = bone;
    while let Some(above) = at.parent() {
        place = turns.get(&above).copied().unwrap_or_default() * (offset(at) + place);
        at = above;
    }
    place + hips[hips.len() - 1]
}

#[test]
fn vmd_feet_stay_on_their_goals() {
    let still = Quat::IDENTITY;
    let start = (CENTER, 0, [0.0; 3], still);
    let crouch = convert(&vmd(&[start, (CENTER, 30, [1.0, -3.0, 0.0], still)], &[], &[])).unwrap();
    let step = [start, (LEFT_FOOT_GOAL, 0, [0.0; 3], still), (LEFT_FOOT_GOAL, 30, [0.0, 1.0, -2.0], still)];
    let step = convert(&vmd(&step, &[], &[])).unwrap();
    assert_eq!((crouch[0].duration, &crouch[0].warnings[..]), (1.0, &[][..]));
    // The hips are 11.2 units up, which is 1 m here.
    let (ankle, unit) = (Vec3::new(1.0, 0.78, 0.0) / 11.2, 1.0 / 11.2);
    let stays = end_of(&crouch[0], Bone::LeftFoot);
    assert!(stays.distance(ankle) < 2e-3, "{stays} instead of {ankle}");
    assert!(end_of(&crouch[0], Bone::LeftLowerLeg).z > 0.1, "the knee bends forward");
    // VMD models look along -Z, and VRM along +Z.
    let (moved, goal) = (end_of(&step[0], Bone::LeftFoot), ankle + Vec3::new(0.0, 1.0, 2.0) * unit);
    assert!(moved.distance(goal) < 2e-3, "{moved} instead of {goal}");
}

#[test]
fn vmd_legs_without_goals_follow_their_keys() {
    let bend = Quat::from_rotation_x(-1.0);
    let bones = [(LEFT_KNEE, 0, [0.0; 3], Quat::IDENTITY), (LEFT_KNEE, 30, [0.0; 3], bend)];
    for off in [&[LEFT_FOOT_GOAL][..], &[]] {
        let (turns, _) = read(&convert(&vmd(&bones, &[], off)).unwrap()[0]);
        assert!(turns[&Bone::LeftLowerLeg].angle_between(Quat::from_rotation_x(1.0)) < 0.01);
    }
}

#[test]
fn vmd_arms_start_35_degrees_down() {
    let up = Quat::from_rotation_z(35f32.to_radians());
    let bones = [(LEFT_ARM, 0, [0.0; 3], Quat::IDENTITY), (LEFT_ARM, 30, [0.0; 3], up)];
    let (turns, _) = read(&convert(&vmd(&bones, &[], &[])).unwrap()[0]);
    assert!(turns[&Bone::LeftUpperArm].angle_between(Quat::IDENTITY) < 0.01, "a T-pose at the end");
    let down = Quat::from_rotation_z(-35f32.to_radians());
    assert!(turns[&Bone::RightUpperArm].angle_between(down.inverse()) < 0.01, "at rest");
}

#[test]
fn vmd_faces_become_expressions() {
    let faces = [(MOUTH_A, 0, 0.0), (MOUTH_A, 30, 1.0), (BLINK, 0, 0.2), (BLINK, 30, 0.2), (SMILE, 30, 0.7)];
    let motions = convert(&vmd(&[], &faces, &[])).unwrap();
    motions[0].animation().unwrap();
    let gltf = Gltf::from_slice(&motions[0].vrma).unwrap();
    let animation = &gltf.json.animations[0];
    let mut ends = HashMap::new();
    for channel in &animation.channels {
        let node = channel.target.node.unwrap();
        let weights = gltf.read_f32(animation.samplers[channel.sampler].output).unwrap();
        ends.insert(gltf.json.nodes[node].name.clone().unwrap(), weights[weights.len() - 3]);
    }
    // Smiling eyes are closed, and lip sync alone must not touch the body.
    assert_eq!(ends, HashMap::from([("aa".to_owned(), 1.0), ("blink".to_owned(), 0.7)]));
    let named = &gltf.json.extensions["VRMC_vrm_animation"]["expressions"]["preset"];
    assert!(named["aa"]["node"].is_u64() && named["blink"]["node"].is_u64());
}

/// Changes a file made by `gltf_file`.
fn edit(file: &[u8], change: impl FnOnce(&mut serde_json::Value, &mut Vec<u8>)) -> Vec<u8> {
    let length = u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
    let mut json = serde_json::from_slice(&file[20..20 + length]).unwrap();
    let mut bin = file[28 + length..].to_vec();
    change(&mut json, &mut bin);
    let mut json = json.to_string().into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut out = file[..12].to_vec();
    for (kind, chunk) in [(b"JSON", &json), (b"BIN\0", &bin)] {
        out.extend((chunk.len() as u32).to_le_bytes());
        out.extend(kind);
        out.extend(chunk);
    }
    out
}

#[test]
fn sudden_changes_are_kept() {
    // The times come first in the file. Two keys at the same time are a jump.
    let file = edit(&gltf_file(&person(0.0)), |_, bin| bin.copy_within(15 * 4..16 * 4, 16 * 4));
    let motion = &convert(&file).unwrap()[0];
    assert_eq!(motion.warnings, Vec::<String>::new());
    assert_walks(motion, "with a jump");
}

#[test]
fn a_foot_that_falls_forever_gives_no_broken_file() {
    let file = edit(&gltf_file(&person(0.0)), |json, bin| {
        let nodes = json["nodes"].as_array_mut().unwrap();
        let foot = nodes.iter().position(|n| n["name"] == "LeftFoot").unwrap();
        // A person 17 cm tall, for whom the fall is even deeper.
        nodes.last_mut().unwrap()["scale"] = serde_json::json!([1, 1, 1]);
        for value in nodes.iter_mut().filter_map(|n| n.get_mut("translation")?.as_array_mut()).flatten() {
            *value = (value.as_f64().unwrap() * 0.001).into();
        }
        let animation = &mut json["animations"][0];
        let channels = animation["channels"].as_array_mut().unwrap();
        let walk = channels.iter_mut().find(|c| c["target"]["path"] == "translation").unwrap();
        walk["target"]["node"] = foot.into();
        let sampler = walk["sampler"].as_u64().unwrap() as usize;
        let output = animation["samplers"][sampler]["output"].clone();
        let start = json["bufferViews"][output.as_u64().unwrap() as usize]["byteOffset"].as_u64().unwrap();
        // The height of the last key.
        let at = start as usize + (30 * 3 + 1) * 4;
        bin[at..at + 4].copy_from_slice(&(-1e38f32).to_le_bytes());
    });
    for motion in convert(&file).unwrap_or_default() {
        motion.animation().unwrap();
    }
}

#[test]
fn a_bone_without_a_place_gives_no_broken_file() {
    let file = edit(&gltf_file(&person(0.0)), |json, _| {
        let nodes = json["nodes"].as_array_mut().unwrap();
        let hand = nodes.iter_mut().find(|n| n["name"] == "LeftHand").unwrap();
        hand["translation"] = serde_json::json!([1e39, 0, 0]);
    });
    for motion in convert(&file).unwrap_or_default() {
        motion.animation().unwrap();
    }
}

#[test]
fn unknown_bones_can_be_named() {
    let text = String::from_utf8(bvh_file(&person(0.0))).unwrap().replace("LeftArm", "Bone.007");
    let Err(Error::UnknownSkeleton { missing, names }) = convert(text.as_bytes()) else { panic!() };
    assert_eq!(missing, [Bone::LeftUpperArm]);
    assert!(names.contains(&"Bone.007".to_owned()));
    let bones = vec![("Bone.007".to_owned(), Bone::LeftUpperArm)];
    let motions = Converter { bones, ..Converter::default() }.convert(text.as_bytes()).unwrap();
    assert_walks(&motions[0], "a named bone");
}

#[test]
fn other_files_are_refused() {
    assert!(matches!(convert(b""), Err(Error::UnknownFormat)));
    assert!(matches!(convert(b"\x89PNG and so on"), Err(Error::UnknownFormat)));
    let mut old = b"Kaydara FBX Binary  \0\x1A\0".to_vec();
    old.extend(6100u32.to_le_bytes());
    assert!(matches!(convert(&old), Err(Error::OldFbx(6100))));
}

#[test]
fn damaged_files_do_not_panic() {
    let person = person(45.0);
    let dance = [(CENTER, 0, [0.0; 3], Quat::IDENTITY), (CENTER, 30, [0.0, -3.0, 0.0], Quat::IDENTITY)];
    let files = [
        bvh_file(&person),
        fbx_binary_file(&person),
        fbx_text_file(&person),
        gltf_file(&person),
        vmd(&dance, &[(MOUTH_A, 0, 1.0)], &[LEFT_FOOT_GOAL]),
    ];
    // A plain random generator, so that a failure comes back.
    let mut state = 1u64;
    let mut random = |below: usize| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 33) as usize % below
    };
    for file in files {
        for _ in 0..300 {
            let mut broken = file.clone();
            for _ in 0..=random(4) {
                let at = random(broken.len());
                broken[at] = [random(256) as u8, 0, 255, b'9', b'-', b'}'][random(6)];
            }
            if random(4) == 0 {
                broken.truncate(random(broken.len()));
            }
            if let Ok(motions) = convert(&broken) {
                motions.iter().for_each(|m| drop(m.animation().unwrap()));
            }
        }
    }
}

#[test]
fn small_files_cannot_ask_for_endless_work() {
    // Thousands of long animations that share their keys.
    let file = edit(&gltf_file(&person(0.0)), |json, bin| {
        let key = json["animations"][0]["samplers"][0]["input"].as_u64().unwrap() as usize;
        assert_eq!((json["accessors"][key]["type"].as_str(), key), (Some("SCALAR"), 0));
        // The last key comes an hour later.
        let count = json["accessors"][key]["count"].as_u64().unwrap() as usize;
        bin[count * 4 - 4..count * 4].copy_from_slice(&3600f32.to_le_bytes());
        let animation = json["animations"][0].clone();
        json["animations"] = vec![animation; 5000].into();
    });
    assert!(matches!(convert(&file), Err(Error::Malformed(..))));

    // Compressed zeros take almost no room. Each of these lists has 128 MB of them.
    let zeros = miniz_oxide::deflate::compress_to_vec_zlib(&vec![0; 1 << 24], 9);
    let mut list = vec![b'b'];
    [1 << 24, 1, zeros.len() as u32].iter().for_each(|n| list.extend(n.to_le_bytes()));
    list.extend(&zeros);
    let mut fbx = b"Kaydara FBX Binary  \0\x1A\0".to_vec();
    fbx.extend(7400u32.to_le_bytes());
    for _ in 0..100 {
        let end = fbx.len() as u32 + 14 + list.len() as u32;
        [end, 1, list.len() as u32].iter().for_each(|n| fbx.extend(n.to_le_bytes()));
        fbx.extend(b"\x01V");
        fbx.extend(&list);
    }
    fbx.extend([0; 13]);
    assert!(matches!(convert(&fbx), Err(Error::Malformed(_, text)) if text.contains("lists")));
}
