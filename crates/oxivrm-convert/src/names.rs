//! Finds the humanoid bones in a skeleton.

use std::collections::HashMap;

use oxivrm::Bone;

use crate::scene::Node;

pub type Bones = HashMap<Bone, usize>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Side {
    Left,
    Right,
}

/// A bone's name without the parts that only its program cares about.
#[derive(Debug, PartialEq)]
struct Name {
    side: Option<Side>,
    word: String,
    number: String,
}

/// Naming habits that say nothing about the bone.
const NOISE: [&str; 21] = [
    "mixamorig",
    "bip",
    "biped",
    "valve",
    "def",
    "j",
    "b",
    "c",
    "cc",
    "base",
    "bn",
    "bone",
    "jnt",
    "joint",
    "sk",
    "skel",
    "rig",
    "bend",
    "character",
    "sec",
    "adj",
];

/// Helpers beside the bones that carry the pose.
const HELPERS: [&str; 24] = [
    "twist", "roll", "ik", "fk", "pole", "target", "end", "nub", "site", "helper", "mch", "org", "ctrl",
    "ctl", "control", "tip", "top", "dummy", "pivot", "attach", "weapon", "prop", "effector", "share",
];

/// Splits `rig:LeftHandThumb1` or `upper_arm.L.001` into words.
fn words(name: &str) -> Vec<String> {
    let name = name.rsplit([':', '|']).next().unwrap_or_default();
    let chars: Vec<char> = name.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut apart = true;
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            apart = true;
            continue;
        }
        let before = i.checked_sub(1).map(|i| chars[i]).unwrap_or(' ');
        let starts_word = c.is_uppercase()
            && (before.is_lowercase()
                || before.is_uppercase() && chars.get(i + 1).is_some_and(|n| n.is_lowercase()));
        if apart || starts_word || c.is_numeric() != before.is_numeric() {
            out.push(String::new());
        }
        apart = false;
        out.last_mut().unwrap().extend(c.to_lowercase());
    }
    out
}

/// `None` for helpers.
fn name(text: &str) -> Option<Name> {
    let mut out = Name { side: None, word: String::new(), number: String::new() };
    for word in words(text) {
        match word.as_str() {
            "left" | "l" | "lft" => out.side = Some(Side::Left),
            "right" | "r" | "rgt" => out.side = Some(Side::Right),
            w if HELPERS.contains(&w) => return None,
            w if NOISE.contains(&w) => {}
            // Numbers before the first word count characters, not bones.
            w if w.starts_with(char::is_numeric) => {
                if !out.word.is_empty() && out.number.is_empty() {
                    out.number = word;
                }
            }
            w => out.word.push_str(w),
        }
    }
    for (text, side) in [("left", Side::Left), ("right", Side::Right)] {
        if out.side.is_none() && out.word.len() > text.len() {
            if let Some(word) = out.word.strip_prefix(text).or_else(|| out.word.strip_suffix(text)) {
                (out.side, out.word) = (Some(side), word.to_owned());
            }
        }
    }
    Some(out)
}

/// Bones on both sides, with their names, the clearest first. A `shoulder` is
/// the collarbone only if something else is the upper arm.
const PAIRS: [(Bone, Bone, &[&str]); 8] = [
    (
        Bone::LeftUpperArm,
        Bone::RightUpperArm,
        &["upperarm", "uparm", "armupper", "armup", "arm", "shldr", "shoulder"],
    ),
    (
        Bone::LeftLowerArm,
        Bone::RightLowerArm,
        &["lowerarm", "forearm", "lowarm", "armlower", "armlow", "elbow"],
    ),
    (Bone::LeftHand, Bone::RightHand, &["hand", "wrist", "palm"]),
    (Bone::LeftShoulder, Bone::RightShoulder, &["clavicle", "collar", "collarbone", "shoulder"]),
    (
        Bone::LeftUpperLeg,
        Bone::RightUpperLeg,
        &["upperleg", "upleg", "thigh", "legupper", "legup", "hip", "leg"],
    ),
    (
        Bone::LeftLowerLeg,
        Bone::RightLowerLeg,
        &["lowerleg", "lowleg", "calf", "shin", "leglower", "leglow", "knee", "leg"],
    ),
    (Bone::LeftFoot, Bone::RightFoot, &["foot", "ankle"]),
    (Bone::LeftToes, Bone::RightToes, &["toebase", "toes", "toe", "ball"]),
];

const FINGERS: [(&[&str], [Bone; 3], [Bone; 3]); 5] = [
    (
        &["thumb"],
        [Bone::LeftThumbMetacarpal, Bone::LeftThumbProximal, Bone::LeftThumbDistal],
        [Bone::RightThumbMetacarpal, Bone::RightThumbProximal, Bone::RightThumbDistal],
    ),
    (
        &["index"],
        [Bone::LeftIndexProximal, Bone::LeftIndexIntermediate, Bone::LeftIndexDistal],
        [Bone::RightIndexProximal, Bone::RightIndexIntermediate, Bone::RightIndexDistal],
    ),
    (
        &["middle", "mid"],
        [Bone::LeftMiddleProximal, Bone::LeftMiddleIntermediate, Bone::LeftMiddleDistal],
        [Bone::RightMiddleProximal, Bone::RightMiddleIntermediate, Bone::RightMiddleDistal],
    ),
    (
        &["ring"],
        [Bone::LeftRingProximal, Bone::LeftRingIntermediate, Bone::LeftRingDistal],
        [Bone::RightRingProximal, Bone::RightRingIntermediate, Bone::RightRingDistal],
    ),
    (
        &["pinky", "pinkie", "little"],
        [Bone::LeftLittleProximal, Bone::LeftLittleIntermediate, Bone::LeftLittleDistal],
        [Bone::RightLittleProximal, Bone::RightLittleIntermediate, Bone::RightLittleDistal],
    ),
];

/// Which finger a name belongs to.
fn finger(name: &Name) -> Option<usize> {
    let word = &name.word;
    if word == "finger" {
        // Names that start with `Bip01` call the joints of the second finger 1, 11 and 12.
        return name.number.chars().next()?.to_digit(10).map(|d| d as usize).filter(|d| *d < 5);
    }
    if word.contains("toe") || word.contains("foot") || word.contains("inhand") {
        return None;
    }
    let metacarpal = word.contains("metacarpal");
    let i = FINGERS.iter().position(|(names, ..)| names.iter().any(|n| word.contains(n)))?;
    (i == 0 || !metacarpal).then_some(i)
}

struct Tree<'a> {
    nodes: &'a [Node],
}

impl Tree<'_> {
    /// The node and everything above it, up to the root.
    fn above(&self, node: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(Some(node), |i| self.nodes[*i].parent)
    }

    fn is_below(&self, node: usize, top: usize) -> bool {
        self.above(node).skip(1).any(|i| i == top)
    }
}

/// Finds the bones by name and by what hangs below what. `order` has parents
/// before children.
pub fn find(nodes: &[Node], order: &[usize], given: &[(String, Bone)]) -> Bones {
    let tree = Tree { nodes };
    let names: Vec<(usize, Name)> = order.iter().filter_map(|i| Some((*i, name(&nodes[*i].name)?))).collect();
    let given: Bones = given
        .iter()
        .filter_map(|(name, bone)| Some((*bone, *order.iter().find(|i| nodes[**i].name == *name)?)))
        .collect();
    let mut tops: Vec<Option<usize>> = names
        .iter()
        .filter(|(_, n)| n.side.is_none() && ["hips", "hip", "pelvis"].contains(&n.word.as_str()))
        .map(|(i, _)| Some(*i))
        .collect();
    if let Some(hips) = given.get(&Bone::Hips) {
        tops = vec![Some(*hips)];
    }
    // A file may hold several characters, or nothing called hips.
    tops.push(None);
    let mut best = Bones::new();
    for top in tops {
        let found = find_below(&tree, &names, top, &given);
        if found.len() > best.len() {
            best = found;
        }
    }
    best
}

fn find_below(tree: &Tree, names: &[(usize, Name)], top: Option<usize>, given: &Bones) -> Bones {
    let names: Vec<&(usize, Name)> =
        names.iter().filter(|(i, _)| top.is_none_or(|top| tree.is_below(*i, top))).collect();
    let first = |side: Option<Side>, words: &[&str], taken: &Bones| {
        words.iter().find_map(|word| {
            let mut matching = names.iter().filter(|(_, n)| n.side == side && n.word == *word);
            matching.find(|(i, _)| !taken.values().any(|t| t == i)).map(|(i, _)| *i)
        })
    };
    let mut bones = given.clone();
    for (left, right, words) in PAIRS {
        for (bone, side) in [(left, Side::Left), (right, Side::Right)] {
            if !bones.contains_key(&bone) {
                let found = first(Some(side), words, &bones);
                bones.extend(found.map(|i| (bone, i)));
            }
        }
    }
    let common = |a: Option<&usize>, b: Option<&usize>| {
        let (a, b) = (*a?, *b?);
        tree.above(a).skip(1).find(|i| tree.is_below(b, *i))
    };
    let hips = top.or_else(|| common(bones.get(&Bone::LeftUpperLeg), bones.get(&Bone::RightUpperLeg)));
    if let Some(hips) = hips {
        bones.entry(Bone::Hips).or_insert(hips);
    }
    for (bone, word) in [(Bone::Head, "head"), (Bone::Neck, "neck")] {
        if !bones.contains_key(&bone) {
            let found = first(None, &[word], &bones);
            bones.extend(found.map(|i| (bone, i)));
        }
    }

    // The spine is whatever is between the hips and the neck.
    let chest = common(bones.get(&Bone::LeftUpperArm), bones.get(&Bone::RightUpperArm));
    let end = bones.get(&Bone::Neck).or(bones.get(&Bone::Head)).copied();
    let start = end.and_then(|i| tree.nodes[i].parent).or(chest);
    if let (Some(start), Some(&hips)) = (start, bones.get(&Bone::Hips)) {
        let mut spine: Vec<usize> = tree.above(start).take_while(|i| *i != hips).collect();
        spine.reverse();
        spine.retain(|i| !bones.values().any(|b| b == i) && name(&tree.nodes[*i].name).is_some());
        let places: &[(Bone, usize)] = match spine.len() {
            0 => &[],
            1 => &[(Bone::Spine, 0)],
            2 => &[(Bone::Spine, 0), (Bone::Chest, 1)],
            n => &[(Bone::Spine, 0), (Bone::Chest, n / 2), (Bone::UpperChest, n - 1)],
        };
        if !given.keys().any(|b| matches!(b, Bone::Spine | Bone::Chest | Bone::UpperChest)) {
            bones.extend(places.iter().map(|(bone, i)| (*bone, spine[*i])));
        }
    }

    for (hand, side) in [(Bone::LeftHand, Side::Left), (Bone::RightHand, Side::Right)] {
        let Some(&hand) = bones.get(&hand) else { continue };
        for (which, (_, left, right)) in FINGERS.iter().enumerate() {
            let joints = names
                .iter()
                .filter(|(i, n)| n.side == Some(side) && finger(n) == Some(which) && tree.is_below(*i, hand));
            let mut chain: Vec<usize> = Vec::new();
            for (i, _) in joints {
                if chain.last().is_none_or(|last| tree.is_below(*i, *last)) {
                    chain.push(*i);
                }
            }
            let places = if side == Side::Left { left } else { right };
            for (bone, i) in places.iter().zip(chain) {
                bones.entry(*bone).or_insert(i);
            }
        }
    }
    bones
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Local, order};

    /// Builds a skeleton from names, each with its number of ancestors.
    fn skeleton(text: &str) -> HashMap<Bone, String> {
        let mut nodes: Vec<Node> = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let depth = line.len() - line.trim_start().len();
            while open.last().is_some_and(|i| nodes[*i].rest.scale.x as usize >= depth) {
                open.pop();
            }
            let mut rest = Local::IDENTITY;
            rest.scale.x = depth as f32;
            nodes.push(Node { name: line.trim().into(), parent: open.last().copied(), rest, bind: None });
            open.push(nodes.len() - 1);
        }
        let order = order(&mut nodes);
        find(&nodes, &order, &[]).into_iter().map(|(bone, i)| (bone, nodes[i].name.clone())).collect()
    }

    fn check(text: &str, expected: &[(Bone, &str)]) {
        let found = skeleton(text);
        for (bone, name) in expected {
            assert_eq!(found.get(bone).map(String::as_str), Some(*name), "{bone:?} in {found:?}");
        }
    }

    #[test]
    fn names_are_split() {
        for (text, side, word, number) in [
            ("mixamorig1:LeftHandThumb1", Some(Side::Left), "handthumb", "1"),
            ("mixamorigRightArm", Some(Side::Right), "arm", ""),
            ("Bip01 L UpperArm", Some(Side::Left), "upperarm", ""),
            ("J_Bip_R_UpperArm", Some(Side::Right), "upperarm", ""),
            ("DEF-upper_arm.L.001", Some(Side::Left), "upperarm", "001"),
            ("LHipJoint", Some(Side::Left), "hip", ""),
            ("lShldrBend", Some(Side::Left), "shldr", ""),
            ("thumb_01_l", Some(Side::Left), "thumb", "01"),
            ("rightupperarm", Some(Side::Right), "upperarm", ""),
        ] {
            assert_eq!(name(text), Some(Name { side, word: word.into(), number: number.into() }), "{text}");
        }
        for helper in
            ["upperarm_twist_01_l", "LeftForeArmRoll", "LeftHandThumb_End", "HeadTop_End", "ik_foot_l"]
        {
            assert_eq!(name(helper), None, "{helper}");
        }
    }

    #[test]
    fn skeletons_with_the_side_at_the_end_are_found() {
        check(
            "root
 pelvis
  spine_01
   spine_02
    spine_03
     spine_04
      spine_05
       clavicle_l
        upperarm_l
         upperarm_twist_01_l
         lowerarm_l
          hand_l
           index_metacarpal_l
            index_01_l
             index_02_l
              index_03_l
           thumb_01_l
            thumb_02_l
       clavicle_r
        upperarm_r
         lowerarm_r
          hand_r
       neck_01
        neck_02
         head
  thigh_l
   calf_l
    foot_l
     ball_l
  thigh_r
   calf_r
    foot_r
 ik_foot_root
  ik_foot_l",
            &[
                (Bone::Hips, "pelvis"),
                (Bone::Spine, "spine_01"),
                (Bone::Chest, "spine_03"),
                (Bone::UpperChest, "spine_05"),
                (Bone::Neck, "neck_01"),
                (Bone::Head, "head"),
                (Bone::LeftShoulder, "clavicle_l"),
                (Bone::LeftUpperArm, "upperarm_l"),
                (Bone::LeftIndexProximal, "index_01_l"),
                (Bone::LeftIndexDistal, "index_03_l"),
                (Bone::LeftThumbMetacarpal, "thumb_01_l"),
                (Bone::RightUpperLeg, "thigh_r"),
                (Bone::LeftToes, "ball_l"),
            ],
        );
    }

    #[test]
    fn skeletons_with_the_side_in_the_middle_are_found() {
        check(
            "Bip01
 Bip01 Pelvis
  Bip01 Spine
   Bip01 L Thigh
    Bip01 L Calf
     Bip01 L Foot
      Bip01 L Toe0
   Bip01 R Thigh
    Bip01 R Calf
     Bip01 R Foot
   Bip01 Spine1
    Bip01 Neck
     Bip01 Head
     Bip01 L Clavicle
      Bip01 L UpperArm
       Bip01 L Forearm
        Bip01 L Hand
         Bip01 L Finger0
          Bip01 L Finger01
         Bip01 L Finger1
          Bip01 L Finger11
           Bip01 L Finger12
     Bip01 R Clavicle
      Bip01 R UpperArm
       Bip01 R Forearm
        Bip01 R Hand",
            &[
                (Bone::Hips, "Bip01 Pelvis"),
                (Bone::Spine, "Bip01 Spine"),
                (Bone::Chest, "Bip01 Spine1"),
                (Bone::LeftUpperLeg, "Bip01 L Thigh"),
                (Bone::LeftShoulder, "Bip01 L Clavicle"),
                (Bone::LeftToes, "Bip01 L Toe0"),
                (Bone::LeftThumbProximal, "Bip01 L Finger01"),
                (Bone::LeftIndexDistal, "Bip01 L Finger12"),
            ],
        );
    }

    #[test]
    fn ambiguous_words_depend_on_the_rest() {
        // Body models and old motion capture: the shoulder is the upper arm.
        let found = skeleton(
            "Root
 left_hip
  left_knee
   left_ankle
 right_hip
  right_knee
 spine1
  neck
   head
  left_collar
   left_shoulder
    left_elbow
     left_wrist",
        );
        assert_eq!(found[&Bone::Hips], "Root");
        assert_eq!(found[&Bone::LeftUpperLeg], "left_hip");
        assert_eq!(found[&Bone::LeftLowerLeg], "left_knee");
        assert_eq!(found[&Bone::LeftShoulder], "left_collar");
        assert_eq!(found[&Bone::LeftUpperArm], "left_shoulder");
        assert_eq!(found[&Bone::LeftHand], "left_wrist");
        // Some motion capture has hip joints above the legs, and calls the lower leg `Leg`.
        let found = skeleton(
            "Hips
 LHipJoint
  LeftUpLeg
   LeftLeg
    LeftFoot
 LowerBack
  Spine
   Spine1
    Neck
     Neck1
      Head
    LeftShoulder
     LeftArm
      LeftForeArm",
        );
        assert_eq!(found[&Bone::LeftUpperLeg], "LeftUpLeg");
        assert_eq!(found[&Bone::LeftLowerLeg], "LeftLeg");
        assert_eq!(found[&Bone::LeftShoulder], "LeftShoulder");
        assert_eq!(found[&Bone::LeftUpperArm], "LeftArm");
        assert_eq!((&*found[&Bone::Spine], &*found[&Bone::UpperChest]), ("LowerBack", "Spine1"));
        assert_eq!(found[&Bone::Neck], "Neck");
    }
}
