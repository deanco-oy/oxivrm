//! Dance motions in the VMD format.
//!
//! These say where the feet are, not how the legs bend, and do not contain
//! the skeleton. So this lays out one with the proportions of an average person, and bends
//! its legs as the program that the format comes from would.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
};

use oxivrm::{
    Bone,
    glam::{Quat, Vec3},
};

use crate::{
    Error,
    names::Bones,
    scene::{Clip, Face, Local, Node, Scene, World},
};

const MAGIC: &[u8] = b"Vocaloid Motion Data";
const FPS: f64 = 30.0;

pub fn is_vmd(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// Kanji in the names of bones and faces, with their Shift JIS codes.
const KANJI: [(char, u16); 32] = [
    ('全', 0x9153),
    ('親', 0x9065),
    ('腰', 0x8D98),
    ('上', 0x8FE3),
    ('半', 0x94BC),
    ('身', 0x9067),
    ('下', 0x89BA),
    ('首', 0x8EF1),
    ('頭', 0x93AA),
    ('肩', 0x8CA8),
    ('腕', 0x9872),
    ('捩', 0x9D80),
    ('手', 0x8EE8),
    ('足', 0x91AB),
    ('先', 0x90E6),
    ('指', 0x8E77),
    ('人', 0x906C),
    ('中', 0x9286),
    ('薬', 0x96F2),
    ('小', 0x8FAC),
    ('両', 0x97BC),
    ('目', 0x96DA),
    ('左', 0x8DB6),
    ('右', 0x8945),
    ('笑', 0x8FCE),
    ('怒', 0x937B),
    ('困', 0x8DA2),
    ('ー', 0x815B),
    ('ﾝ', 0xDD),
    ('ｳ', 0xB3),
    ('ｨ', 0xA8),
    ('ｸ', 0xB8),
];

/// Reads a Shift JIS name. Characters that no known name has become `?`.
fn name(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut bytes = bytes.iter().copied().take_while(|b| *b != 0);
    while let Some(first) = bytes.next() {
        let double = matches!(first, 0x81..=0x9F | 0xE0..=0xFC);
        let code = if double { (first as u16) << 8 | bytes.next().unwrap_or(0) as u16 } else { first.into() };
        let shifted = |from: u16, to: char| char::from_u32(to as u32 + (code - from) as u32);
        let known = match code {
            0x20..=0x7E => shifted(0x20, ' '),
            0x824F..=0x8258 => shifted(0x824F, '０'),
            0x8260..=0x8279 => shifted(0x8260, 'Ａ'),
            0x829F..=0x82F1 => shifted(0x829F, 'ぁ'),
            0x8340..=0x837E => shifted(0x8340, 'ァ'),
            0x8380..=0x8396 => shifted(0x8380, 'ム'),
            _ => KANJI.iter().find(|k| k.1 == code).map(|k| k.0),
        };
        out.push(known.unwrap_or('?'));
    }
    out
}

/// A bone of the skeleton: its name, its parent, its place in the
/// format's units, and what it is on a VRM avatar. `*` stands for the side.
type Joint = (&'static str, &'static str, [f32; 3], Option<(Bone, Bone)>);

const fn one(bone: Bone) -> Option<(Bone, Bone)> {
    Some((bone, bone))
}

/// How tall the skeleton is. The format counts in units of about 8 cm.
const HEIGHT: f32 = 20.0;

/// A place given in parts of the body's height.
const fn at(left: f32, up: f32, front: f32) -> [f32; 3] {
    [left * HEIGHT, up * HEIGHT, front * HEIGHT]
}

/// A place `along` the arm from the shoulder joint, for arms 35 degrees below a T-pose.
const fn arm(along: f32, down: f32, front: f32) -> [f32; 3] {
    at(0.129 + 0.819 * along, 0.818 - 0.574 * along - down, front)
}

/// The proportions are those of an average adult, as tables of body
/// measurements give them, with the joints of the back and fingers in between.
/// Parents come before children.
const SKELETON: [Joint; 42] = [
    ("全ての親", "", [0.0; 3], None),
    ("センター", "全ての親", at(0.0, 0.4, 0.0), None),
    ("グルーブ", "センター", at(0.0, 0.4, 0.0), None),
    ("腰", "グルーブ", at(0.0, 0.56, 0.0), None),
    ("下半身", "腰", at(0.0, 0.63, 0.0), None),
    // The lower body turns around the waist, and VRM hips are between the legs.
    ("", "下半身", at(0.0, 0.56, 0.0), one(Bone::Hips)),
    ("上半身", "腰", at(0.0, 0.63, 0.0), one(Bone::Spine)),
    ("上半身２", "上半身", at(0.0, 0.7, 0.0), one(Bone::Chest)),
    ("首", "上半身２", at(0.0, 0.83, 0.0), one(Bone::Neck)),
    ("頭", "首", at(0.0, 0.89, 0.0), one(Bone::Head)),
    ("*肩Ｐ", "上半身２", at(0.02, 0.818, 0.0), None),
    ("*肩", "*肩Ｐ", at(0.02, 0.818, 0.0), Some((Bone::LeftShoulder, Bone::RightShoulder))),
    ("*肩Ｃ", "*肩", arm(0.0, 0.0, 0.0), None),
    ("*腕", "*肩Ｃ", arm(0.0, 0.0, 0.0), None),
    ("*腕捩", "*腕", arm(0.0, 0.0, 0.0), Some((Bone::LeftUpperArm, Bone::RightUpperArm))),
    ("*ひじ", "*腕捩", arm(0.186, 0.0, 0.0), None),
    ("*手捩", "*ひじ", arm(0.186, 0.0, 0.0), Some((Bone::LeftLowerArm, Bone::RightLowerArm))),
    ("*手首", "*手捩", arm(0.332, 0.0, 0.0), Some((Bone::LeftHand, Bone::RightHand))),
    (
        "*親指０",
        "*手首",
        arm(0.345, 0.004, 0.01),
        Some((Bone::LeftThumbMetacarpal, Bone::RightThumbMetacarpal)),
    ),
    (
        "*親指１",
        "*親指０",
        arm(0.365, 0.008, 0.02),
        Some((Bone::LeftThumbProximal, Bone::RightThumbProximal)),
    ),
    ("*親指２", "*親指１", arm(0.385, 0.01, 0.03), Some((Bone::LeftThumbDistal, Bone::RightThumbDistal))),
    ("*人指１", "*手首", arm(0.388, 0.0, 0.012), Some((Bone::LeftIndexProximal, Bone::RightIndexProximal))),
    (
        "*人指２",
        "*人指１",
        arm(0.412, 0.0, 0.012),
        Some((Bone::LeftIndexIntermediate, Bone::RightIndexIntermediate)),
    ),
    ("*人指３", "*人指２", arm(0.426, 0.0, 0.012), Some((Bone::LeftIndexDistal, Bone::RightIndexDistal))),
    ("*中指１", "*手首", arm(0.388, 0.0, 0.0), Some((Bone::LeftMiddleProximal, Bone::RightMiddleProximal))),
    (
        "*中指２",
        "*中指１",
        arm(0.415, 0.0, 0.0),
        Some((Bone::LeftMiddleIntermediate, Bone::RightMiddleIntermediate)),
    ),
    ("*中指３", "*中指２", arm(0.431, 0.0, 0.0), Some((Bone::LeftMiddleDistal, Bone::RightMiddleDistal))),
    ("*薬指１", "*手首", arm(0.385, 0.0, -0.012), Some((Bone::LeftRingProximal, Bone::RightRingProximal))),
    (
        "*薬指２",
        "*薬指１",
        arm(0.41, 0.0, -0.012),
        Some((Bone::LeftRingIntermediate, Bone::RightRingIntermediate)),
    ),
    ("*薬指３", "*薬指２", arm(0.425, 0.0, -0.012), Some((Bone::LeftRingDistal, Bone::RightRingDistal))),
    ("*小指１", "*手首", arm(0.38, 0.0, -0.024), Some((Bone::LeftLittleProximal, Bone::RightLittleProximal))),
    (
        "*小指２",
        "*小指１",
        arm(0.399, 0.0, -0.024),
        Some((Bone::LeftLittleIntermediate, Bone::RightLittleIntermediate)),
    ),
    ("*小指３", "*小指２", arm(0.41, 0.0, -0.024), Some((Bone::LeftLittleDistal, Bone::RightLittleDistal))),
    ("*足", "下半身", at(0.05, 0.53, 0.0), Some((Bone::LeftUpperLeg, Bone::RightUpperLeg))),
    ("*ひざ", "*足", at(0.05, 0.285, 0.0), Some((Bone::LeftLowerLeg, Bone::RightLowerLeg))),
    ("*足首", "*ひざ", at(0.05, 0.039, 0.0), Some((Bone::LeftFoot, Bone::RightFoot))),
    ("*つま先", "*足首", at(0.05, 0.0, 0.114), None),
    ("*足ＩＫ親", "全ての親", at(0.05, 0.0, 0.0), None),
    ("*足ＩＫ", "*足ＩＫ親", at(0.05, 0.039, 0.0), None),
    ("*つま先ＩＫ", "*足ＩＫ", at(0.05, 0.0, 0.114), None),
    ("両目", "頭", at(0.0, 0.936, 0.0), None),
    ("*目", "頭", at(0.02, 0.936, 0.03), None),
];

/// The names of faces in VMD files, and the VRM expression that shows the same.
const FACES: [(&str, &str); 24] = [
    ("あ", "aa"),
    ("あ２", "aa"),
    ("い", "ih"),
    ("う", "ou"),
    ("え", "ee"),
    ("お", "oh"),
    ("まばたき", "blink"),
    // Smiling eyes are closed ones, and this leaves the mouth free to sing.
    ("笑い", "blink"),
    ("なごみ", "blink"),
    ("ウィンク", "blinkLeft"),
    ("ウィンク２", "blinkLeft"),
    ("ウィンク左", "blinkLeft"),
    ("ｳｨﾝｸ", "blinkLeft"),
    ("ｳｨﾝｸ２", "blinkLeft"),
    ("ウィンク右", "blinkRight"),
    ("ウィンク２右", "blinkRight"),
    ("ｳｨﾝｸ右", "blinkRight"),
    ("ｳｨﾝｸ２右", "blinkRight"),
    ("怒り", "angry"),
    ("困る", "sad"),
    ("びっくり", "surprised"),
    ("にこり", "relaxed"),
    ("にっこり", "happy"),
    ("ワ", "aa"),
];

/// How a value moves toward a key.
#[derive(Debug, Clone, Copy)]
struct Ease([f32; 4]);

impl Ease {
    fn at(self, x: f32) -> f32 {
        let [x1, y1, x2, y2] = self.0;
        if x1 == y1 && x2 == y2 {
            return x;
        }
        let curve = |a: f32, b: f32, t: f32| {
            let s = 1.0 - t;
            3.0 * s * s * t * a + 3.0 * s * t * t * b + t * t * t
        };
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..16 {
            let middle = (low + high) / 2.0;
            if curve(x1, x2, middle) < x { low = middle } else { high = middle }
        }
        curve(y1, y2, (low + high) / 2.0)
    }
}

#[derive(Debug, Clone, Copy)]
struct Key {
    frame: u32,
    place: Vec3,
    turn: Quat,
    /// For X, Y, Z and the rotation.
    eases: [Ease; 4],
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (out, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(out)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        let bytes = self.take(4 * N)?;
        let floats = std::array::from_fn(|i| f32::from_le_bytes(bytes[i * 4..][..4].try_into().unwrap()));
        floats.iter().all(|f: &f32| f.is_finite()).then_some(floats)
    }
}

fn key(reader: &mut Reader) -> Option<(String, Key)> {
    let name = name(reader.take(15)?);
    let frame = reader.u32()?;
    let ([x, y, z], [i, j, k, w]) = (reader.floats()?, reader.floats()?);
    let bytes = reader.take(64)?;
    // The first row has other data in two places, which the second repeats.
    let ease = |axis: usize| {
        let first = if axis >= 2 { bytes[15 + axis] } else { bytes[axis] };
        Ease([first, bytes[4 + axis], bytes[8 + axis], bytes[12 + axis]].map(|b| b.min(127) as f32 / 127.0))
    };
    // The format is left-handed and its models face -Z.
    let turn = Quat::from_xyzw(-i, -j, k, w);
    let turn = if turn.length_squared() > 1e-6 { turn.normalize() } else { Quat::IDENTITY };
    Some((name, Key { frame, place: Vec3::new(x, y, -z), turn, eases: std::array::from_fn(ease) }))
}

/// The place and rotation that keys give a bone.
fn sample(keys: &[Key], frame: f64) -> (Vec3, Quat) {
    let next = keys.partition_point(|k| k.frame as f64 <= frame);
    let Some(a) = keys.get(next.saturating_sub(1)) else { return (Vec3::ZERO, Quat::IDENTITY) };
    let Some(b) = keys.get(next).filter(|_| next > 0) else { return (a.place, a.turn) };
    let t = ((frame - a.frame as f64) / (b.frame - a.frame) as f64) as f32;
    let place =
        Vec3::from_array(std::array::from_fn(|i| a.place[i] + (b.place[i] - a.place[i]) * b.eases[i].at(t)));
    (place, a.turn.slerp(b.turn, b.eases[3].at(t)))
}

/// The nodes that bend one leg.
#[derive(Clone, Copy)]
struct Leg {
    thigh: usize,
    knee: usize,
    ankle: usize,
    toe: usize,
    foot_goal: usize,
    toe_goal: usize,
}

struct Dancer {
    nodes: Vec<Node>,
    keys: Vec<Vec<Key>>,
    legs: [Leg; 2],
    /// Frames at which goals are switched on or off, with those that are off.
    switches: BTreeMap<u32, Vec<usize>>,
    /// Shoulder helpers that undo the turn of another node.
    undo: Vec<(usize, usize)>,
}

impl Dancer {
    fn pose(&self, frame: f64) -> Vec<Local> {
        let mut pose: Vec<Local> = Vec::with_capacity(self.nodes.len());
        for (node, keys) in self.nodes.iter().zip(&self.keys) {
            let (place, rotation) = sample(keys, frame);
            pose.push(Local { translation: node.rest.translation + place, rotation, scale: Vec3::ONE });
        }
        for &(node, other) in &self.undo {
            pose[node].rotation = pose[other].rotation.inverse();
        }
        let off = self.switches.range(..=frame as u32).next_back().map(|s| &s.1[..]).unwrap_or_default();
        let worlds = self.worlds(&pose);
        for leg in self.legs.iter().filter(|l| !off.contains(&l.foot_goal)) {
            self.bend(leg, &worlds, &mut pose, off.contains(&leg.toe_goal));
        }
        pose
    }

    fn worlds(&self, pose: &[Local]) -> Vec<World> {
        let mut out: Vec<World> = Vec::with_capacity(pose.len());
        for (node, local) in self.nodes.iter().zip(pose) {
            let above =
                node.parent.map_or(World { position: Vec3::ZERO, rotation: Quat::IDENTITY }, |p| out[p]);
            out.push(World {
                position: above.position + above.rotation * local.translation,
                rotation: (above.rotation * local.rotation).normalize(),
            });
        }
        out
    }

    /// Brings the ankle to its goal, and then the toes to theirs. As the
    /// format expects, it starts from the leg's own keys and turns no more than needed.
    fn bend(&self, leg: &Leg, worlds: &[World], pose: &mut [Local], toe_off: bool) {
        let rest = |node: usize| self.nodes[node].rest.translation;
        let (upper, lower) = (rest(leg.knee), rest(leg.ankle));
        let (a, b) = (upper.length(), lower.length());
        let start = worlds[leg.thigh];
        let way = worlds[leg.foot_goal].position - start.position;
        let reach = way.length().clamp((a - b).abs() + 0.01, a + b);
        let inside = ((a * a + b * b - reach * reach) / (2.0 * a * b)).clamp(-1.0, 1.0).acos();
        let bent = Quat::from_rotation_x(std::f32::consts::PI - inside);
        let now = start.rotation * (upper + bent * lower);
        let swing = |now: Vec3, goal: Vec3| match (now.try_normalize(), goal.try_normalize()) {
            (Some(now), Some(goal)) => Quat::from_rotation_arc(now, goal),
            _ => Quat::IDENTITY,
        };
        let thigh = swing(now, way) * start.rotation;
        let above = self.nodes[leg.thigh].parent.map_or(Quat::IDENTITY, |p| worlds[p].rotation);
        pose[leg.thigh].rotation = (above.inverse() * thigh).normalize();
        pose[leg.knee].rotation = bent;
        if !toe_off {
            let shin = thigh * bent;
            let ankle = start.position + thigh * (upper + bent * lower);
            let foot = shin * pose[leg.ankle].rotation;
            let foot = swing(foot * rest(leg.toe), worlds[leg.toe_goal].position - ankle) * foot;
            pose[leg.ankle].rotation = (shin.inverse() * foot).normalize();
        }
    }
}

pub fn read(bytes: &[u8]) -> Result<Scene, Error> {
    let bad = |what: &str| Error::Malformed("VMD", what.to_owned());
    // Files from before version 0002 have a shorter model name.
    let old = bytes.get(..25).is_some_and(|b| b.ends_with(b" file"));
    let mut reader = Reader(bytes.get(if old { 40 } else { 50 }..).ok_or_else(|| bad("it is cut off"))?);

    let mut by_name: HashMap<String, Vec<Key>> = HashMap::new();
    for _ in 0..reader.u32().ok_or_else(|| bad("it is cut off"))? {
        let (name, key) = key(&mut reader).ok_or_else(|| bad("a bone key is damaged"))?;
        by_name.entry(name).or_default().push(key);
    }
    let mut morphs: HashMap<String, Vec<(u32, f32)>> = HashMap::new();
    // The rest may be missing, as in files with only a dance.
    for _ in 0..reader.u32().unwrap_or(0) {
        let name = name(reader.take(15).ok_or_else(|| bad("a face key is damaged"))?);
        let (frame, weight) = (reader.u32(), reader.floats::<1>());
        let (Some(frame), Some([weight])) = (frame, weight) else { return Err(bad("a face key is damaged")) };
        morphs.entry(name).or_default().push((frame, weight.clamp(0.0, 1.0)));
    }

    let mut nodes: Vec<Node> = Vec::new();
    let mut places: Vec<Vec3> = Vec::new();
    let mut bones = Bones::new();
    for (side, right) in [("左", false), ("右", true)] {
        for (name, parent, place, bone) in SKELETON {
            // What is in the middle is there once.
            if right && !name.starts_with('*') {
                continue;
            }
            let parent = parent.replace('*', side);
            let parent = nodes.iter().position(|n| n.name == parent);
            let place = Vec3::from(place) * if right { Vec3::new(-1.0, 1.0, 1.0) } else { Vec3::ONE };
            let offset = place - parent.map_or(Vec3::ZERO, |p| places[p]);
            if let Some((l, r)) = bone {
                bones.insert(if right { r } else { l }, nodes.len());
            }
            let rest = Local { translation: offset, ..Local::IDENTITY };
            nodes.push(Node { name: name.replace('*', side), parent, rest, bind: None });
            places.push(place);
        }
    }
    let node = |name: &str| nodes.iter().position(|n| n.name == name).expect("a name in the skeleton");
    let legs = ["左", "右"].map(|side| {
        let node = |name: &str| node(&format!("{side}{name}"));
        Leg {
            thigh: node("足"),
            knee: node("ひざ"),
            ankle: node("足首"),
            toe: node("つま先"),
            foot_goal: node("足ＩＫ"),
            toe_goal: node("つま先ＩＫ"),
        }
    });
    let undo = ["左", "右"].map(|side| (node(&format!("{side}肩Ｃ")), node(&format!("{side}肩Ｐ")))).to_vec();
    let mut keys: Vec<Vec<Key>> = nodes.iter().map(|n| by_name.remove(&n.name).unwrap_or_default()).collect();
    for keys in &mut keys {
        keys.sort_by_key(|k| k.frame);
        keys.dedup_by_key(|k| k.frame);
    }

    let mut switches = switches(&mut reader, &nodes);
    // Motions from cameras have bent knees and no goals for the feet.
    let moves = |i: usize| keys[i].len() > 1;
    let by_goals = legs.iter().any(|l| moves(l.foot_goal) || moves(l.toe_goal));
    if switches.is_empty() && !by_goals && legs.iter().any(|l| moves(l.knee)) {
        switches.insert(0, legs.iter().map(|l| l.foot_goal).collect());
    }

    let faces = faces(&morphs);
    let last = keys.iter().flat_map(|k| k.last()).map(|k| k.frame).max();
    let last_face = faces.iter().flat_map(|f| f.keys.last()).map(|k| (k.0 * FPS).round() as u32).max();
    let end = last.max(last_face).ok_or(Error::NoAnimation)?;

    let mut keyed: Vec<bool> = keys.iter().map(|k| !k.is_empty()).collect();
    if last.is_some() {
        for leg in legs {
            [leg.thigh, leg.knee, leg.ankle].iter().for_each(|i| keyed[*i] = true);
        }
    }
    let dancer = Dancer { nodes: nodes.clone(), keys, legs, switches, undo };
    let pose = RefCell::new((f64::NAN, Vec::new()));
    let clip = Clip {
        name: String::new(),
        duration: end as f64 / FPS,
        rate: FPS,
        keyed,
        faces,
        sample: Box::new(move |node, time| {
            let mut pose = pose.borrow_mut();
            if pose.0 != time {
                *pose = (time, dancer.pose(time * FPS));
            }
            pose.1[node]
        }),
        warnings: Vec::new(),
    };
    Ok(Scene { nodes, bones: Some(bones), up: Some(Vec3::Y), clips: vec![clip] })
}

/// Skips cameras, lights and shadows, and reads when the legs follow goals.
/// Older files end before this.
fn switches(reader: &mut Reader, nodes: &[Node]) -> BTreeMap<u32, Vec<usize>> {
    let mut out = BTreeMap::new();
    let mut read = || {
        for size in [61, 28, 9] {
            let count = reader.u32()? as usize;
            reader.take(count.checked_mul(size)?)?;
        }
        for _ in 0..reader.u32()? {
            let frame = reader.u32()?;
            reader.take(1)?;
            let mut off = Vec::new();
            for _ in 0..reader.u32()? {
                let name = name(reader.take(20)?);
                if reader.take(1)?[0] == 0 {
                    off.extend(nodes.iter().position(|n| n.name == name));
                }
            }
            out.insert(frame, off);
        }
        Some(())
    };
    read();
    out
}

/// Several faces may show as the same expression. The strongest counts.
fn faces(morphs: &HashMap<String, Vec<(u32, f32)>>) -> Vec<Face> {
    let mut found: BTreeMap<&'static str, Vec<Vec<(u32, f32)>>> = BTreeMap::new();
    for (name, expression) in FACES {
        if let Some(keys) = morphs.get(name) {
            let mut keys = keys.clone();
            keys.sort_by_key(|k| k.0);
            keys.dedup_by_key(|k| k.0);
            // Files often have one empty key for every face.
            if keys.iter().any(|k| k.1 > 0.0) {
                found.entry(expression).or_default().push(keys);
            }
        }
    }
    let at = |keys: &[(u32, f32)], frame: u32| {
        let next = keys.partition_point(|k| k.0 <= frame);
        let (a, b) = (keys[next.saturating_sub(1)], keys[next.min(keys.len() - 1)]);
        if a.0 >= b.0 { a.1 } else { a.1 + (b.1 - a.1) * (frame - a.0) as f32 / (b.0 - a.0) as f32 }
    };
    let strongest = |tracks: Vec<Vec<(u32, f32)>>| {
        let mut frames: Vec<u32> = tracks.iter().flatten().map(|k| k.0).collect();
        frames.sort();
        frames.dedup();
        let strongest = |frame| tracks.iter().map(|k| at(k, frame)).fold(0.0, f32::max);
        frames.iter().map(|f| (*f as f64 / FPS, strongest(*f))).collect()
    };
    found.into_iter().map(|(expression, tracks)| Face { expression, keys: strongest(tracks) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_read() {
        assert_eq!(name(b"\x8D\xB6\x91\xAB\x82\x68\x82\x6A\0\xFD"), "左足ＩＫ");
        assert_eq!(name(b"\x83\x5A\x83\x93\x83\x5E\x81\x5B\0"), "センター");
        assert_eq!(name(b"\x82\xDC\x82\xCE\x82\xBD\x82\xAB\0"), "まばたき");
        assert_eq!(name(b"\xB3\xA8\xDD\xB8\x82\x51\x89\x45"), "ｳｨﾝｸ２右");
        // Every name in the tables can be read.
        let known = |c: char| {
            matches!(c, '*' | '０'..='９' | 'Ａ'..='Ｚ' | 'ぁ'..='ん' | 'ァ'..='ヶ')
                || KANJI.iter().any(|k| k.0 == c)
        };
        let names = SKELETON.iter().map(|j| j.0).chain(FACES.iter().map(|f| f.0));
        names.for_each(|n| assert!(n.chars().all(known), "{n}"));
    }

    #[test]
    fn keys_ease() {
        let straight = Ease([0.2, 0.2, 0.8, 0.8]);
        assert_eq!(straight.at(0.3), 0.3);
        let slow_start = Ease([0.9, 0.0, 1.0, 0.5]);
        assert!(slow_start.at(0.5) < 0.2);
        assert!(slow_start.at(0.0) < 1e-3 && slow_start.at(1.0) > 0.999);
    }
}
