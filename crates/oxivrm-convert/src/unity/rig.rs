//! The hierarchy of one avatar, and its pose.

use std::collections::{BTreeMap, HashMap};

use oxivrm::{
    Bone,
    glam::{Mat3, Mat4, Quat, Vec3},
};
use serde_json::Value;

use super::project::{
    ANIMATOR, GAME_OBJECT, Objects, Project, SCRIPT, TRANSFORM, float, is_on, list, local, reference,
    rotation, vector,
};
use crate::{
    names::{self, Bones},
    scene::{Local, Node},
};

/// One thing in the hierarchy. Parents come before children.
pub struct Item {
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub local: Local,
    /// Whether it and all above it are switched on.
    pub shown: bool,
    /// What it has, by number.
    pub parts: Vec<i64>,
}

pub struct Rig<'a> {
    pub project: &'a Project,
    pub objects: &'a Objects,
    pub items: Vec<Item>,
    /// Items by the numbers of their GameObjects and of everything that these have.
    pub index: HashMap<i64, usize>,
    pub bones: Bones,
    /// Where everything is in the pose that the avatar was saved in, with its scale.
    pub worlds: Vec<Mat4>,
    /// Where everything goes: without scale, and in a T-pose.
    pub rest: Vec<(Vec3, Quat)>,
}

/// Which GameObjects are below which, for one file.
pub struct Tree {
    /// For each GameObject, its Transform.
    transforms: HashMap<i64, i64>,
    owners: HashMap<i64, i64>,
    children: BTreeMap<i64, Vec<i64>>,
    parts: HashMap<i64, Vec<i64>>,
    /// Transforms at the top.
    pub tops: Vec<i64>,
}

impl Tree {
    pub fn new(objects: &Objects) -> Self {
        let mut out = Self {
            transforms: HashMap::new(),
            owners: HashMap::new(),
            children: BTreeMap::new(),
            parts: HashMap::new(),
            tops: Vec::new(),
        };
        for (id, object) in objects {
            let Some(owner) = local(&object.value["m_GameObject"]) else { continue };
            out.parts.entry(owner).or_default().push(*id);
            if object.class == TRANSFORM {
                out.transforms.insert(owner, *id);
                out.owners.insert(*id, owner);
                let parent = local(&object.value["m_Father"]).filter(|p| objects.contains_key(p));
                match parent {
                    Some(parent) => out.children.entry(parent).or_default().push(*id),
                    None => out.tops.push(*id),
                }
            }
        }
        out
    }

    /// The GameObject that a component belongs to.
    pub fn owner(&self, transform: i64) -> Option<i64> {
        self.owners.get(&transform).copied()
    }

    pub fn transform(&self, owner: i64) -> Option<i64> {
        self.transforms.get(&owner).copied()
    }
}

impl<'a> Rig<'a> {
    /// Everything below a Transform.
    pub fn new(project: &'a Project, objects: &'a Objects, tree: &Tree, top: i64) -> Self {
        let mut items: Vec<Item> = Vec::new();
        let mut index = HashMap::new();
        let mut open = vec![(top, None)];
        while let Some((transform, parent)) = open.pop() {
            let Some(owner) = tree.owner(transform) else { continue };
            if index.contains_key(&transform) {
                continue;
            }
            let object = objects.get(&owner).filter(|o| o.class == GAME_OBJECT).map(|o| &o.value);
            let empty = Value::Null;
            let object = object.unwrap_or(&empty);
            let value = &objects[&transform].value;
            let scale = &value["m_LocalScale"];
            let placed = Local {
                translation: vector(&value["m_LocalPosition"]),
                rotation: rotation(&value["m_LocalRotation"]),
                scale: Vec3::new(float(&scale["x"], 1.0), float(&scale["y"], 1.0), float(&scale["z"], 1.0)),
            };
            let on = object.get("m_IsActive").is_none_or(is_on) && object["m_TagString"] != "EditorOnly";
            let own = items.len();
            index.insert(transform, own);
            index.insert(owner, own);
            index.extend(tree.parts.get(&owner).into_iter().flatten().map(|part| (*part, own)));
            items.push(Item {
                name: object["m_Name"].as_str().unwrap_or_default().to_owned(),
                parent,
                children: Vec::new(),
                local: placed,
                shown: parent.is_none_or(|p: usize| on && items[p].shown),
                parts: tree.parts.get(&owner).cloned().unwrap_or_default(),
            });
            if let Some(parent) = parent {
                items[parent].children.push(own);
            }
            let children = tree.children.get(&transform).into_iter().flatten();
            open.extend(children.rev().map(|c| (*c, Some(own))));
        }
        // Where the avatar stands in its scene does not matter.
        if let Some(root) = items.first_mut() {
            (root.local.translation, root.local.rotation) = (Vec3::ZERO, Quat::IDENTITY);
        }
        let worlds = worlds(&items, |i| items[i].local);
        let mut rig = Self { project, objects, items, index, bones: Bones::new(), worlds, rest: Vec::new() };
        rig.bones = rig.find_bones();
        rig.pose();
        rig
    }

    /// The components of a kind, with the items that they belong to.
    pub fn parts(&self, class: u32) -> impl Iterator<Item = (usize, &'a Value)> {
        let of = move |i: usize| self.items[i].parts.iter().map(move |id| (i, &self.objects[id]));
        (0..self.items.len()).flat_map(of).filter(move |(_, o)| o.class == class).map(|(i, o)| (i, &o.value))
    }

    /// Scripts that are on. Which one it is shows in the settings that it has.
    pub fn scripts(&self, settings: &'static [&'static str]) -> impl Iterator<Item = (usize, &'a Value)> {
        let is_it = move |v: &Value| settings.iter().all(|s| v.get(s).is_some());
        self.parts(SCRIPT)
            .filter(move |(i, v)| self.items[*i].shown && v.get("m_Enabled").is_none_or(is_on) && is_it(v))
    }

    pub fn item(&self, value: &Value) -> Option<usize> {
        self.index.get(&local(value)?).copied()
    }

    /// The item and everything above it.
    pub fn above(&self, item: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(Some(item), |i| self.items[*i].parent)
    }

    /// The settings that say which bone is which.
    fn description(&self) -> Option<std::rc::Rc<Value>> {
        let models = self.parts(ANIMATOR).filter_map(|(_, v)| Some(reference(&v["m_Avatar"])?.file));
        // Otherwise from where the meshes are.
        let meshes =
            self.parts(super::project::SKINNED).filter_map(|(_, v)| Some(reference(&v["m_Mesh"])?.file));
        models.chain(meshes).find_map(|file| {
            let meta = self.project.meta(&file);
            // One model can use the bones of another.
            let source = reference(&meta["lastHumanDescriptionAvatarSource"]).filter(|s| !s.file.is_empty());
            let meta = match source {
                Some(source) if list(&meta["humanDescription"]["human"]).is_empty() => {
                    self.project.meta(&source.file)
                }
                _ => meta,
            };
            (!list(&meta["humanDescription"]["human"]).is_empty()).then_some(meta)
        })
    }

    fn find_bones(&self) -> Bones {
        let mut out = Bones::new();
        if let Some(meta) = self.description() {
            // There are fewer bones than this.
            for entry in list(&meta["humanDescription"]["human"]).iter().take(256) {
                let (Some(name), Some(bone)) = (entry["boneName"].as_str(), entry["humanName"].as_str())
                else {
                    continue;
                };
                // Clothes may have bones with the same names, further down.
                let item = self.items.iter().position(|i| i.name == name);
                if let (Some(bone), Some(item)) = (human(bone), item) {
                    out.insert(bone, item);
                }
            }
        }
        if out.len() < 15 {
            let node = |i: &Item| Node { name: i.name.clone(), parent: i.parent, rest: i.local, bind: None };
            let nodes: Vec<Node> = self.items.iter().map(node).collect();
            let found = names::find(&nodes, &(0..nodes.len()).collect::<Vec<_>>(), &[]);
            if found.len() > out.len() {
                out = found;
            }
        }
        // Each has to hang below the bone that comes before it.
        let all = out.clone();
        out.retain(|bone, item| {
            let above = std::iter::successors(bone.parent(), |b| b.parent()).find_map(|b| all.get(&b));
            above.is_none_or(|a| self.above(*item).skip(1).any(|i| i == *a))
        });
        out
    }

    /// Works out the T-pose.
    fn pose(&mut self) {
        let mut locals: Vec<Local> = self.items.iter().map(|i| i.local).collect();
        // The editor keeps a T-pose with the settings of the model.
        if let Some(meta) = self.description() {
            let skeleton: HashMap<&str, &Value> = list(&meta["humanDescription"]["skeleton"])
                .iter()
                .filter_map(|b| Some((b["name"].as_str()?, &b["rotation"])))
                .collect();
            let hips = self.bones.get(&Bone::Hips).copied();
            for item in self.bones.values().flat_map(|i| self.above(*i).take_while(|i| Some(*i) != hips)) {
                if let Some(turn) = skeleton.get(&*self.items[item].name).filter(|t| t.is_object()) {
                    locals[item].rotation = rotation(turn);
                }
            }
        }
        let mut worlds = worlds(&self.items, |i| locals[i]);
        // The editor goes by the bones to see where an avatar looks, so models can stand the
        // other way round in their files.
        let sides = [(Bone::LeftUpperLeg, Bone::RightUpperLeg), (Bone::LeftUpperArm, Bone::RightUpperArm)];
        let left = sides.iter().find_map(|(left, right)| {
            let place = |bone| self.bones.get(bone).map(|i| worlds[*i].w_axis.truncate());
            let across = (place(left)? - place(right)?) * Vec3::new(1.0, 0.0, 1.0);
            across.try_normalize()
        });
        if let Some(left) = left.filter(|l| l.x < 0.9) {
            locals[0].rotation = Quat::from_rotation_y(left.z.atan2(left.x)) * locals[0].rotation;
            worlds = self::worlds(&self.items, |i| locals[i]);
        }
        // Straighten what is still bent.
        let chains = [
            (Bone::LeftUpperArm, Bone::LeftLowerArm, Vec3::X),
            (Bone::LeftLowerArm, Bone::LeftHand, Vec3::X),
            (Bone::RightUpperArm, Bone::RightLowerArm, Vec3::NEG_X),
            (Bone::RightLowerArm, Bone::RightHand, Vec3::NEG_X),
            (Bone::LeftUpperLeg, Bone::LeftLowerLeg, Vec3::NEG_Y),
            (Bone::LeftLowerLeg, Bone::LeftFoot, Vec3::NEG_Y),
            (Bone::RightUpperLeg, Bone::RightLowerLeg, Vec3::NEG_Y),
            (Bone::RightLowerLeg, Bone::RightFoot, Vec3::NEG_Y),
        ];
        for (from, to, target) in chains {
            let (Some(&a), Some(&b)) = (self.bones.get(&from), self.bones.get(&to)) else { continue };
            let place = |i: usize| worlds[i].w_axis.truncate();
            let Some(now) = (place(b) - place(a)).try_normalize() else { continue };
            // Legs may stand a little apart.
            if now.dot(target) > 0.985 {
                continue;
            }
            let above = self.items[a].parent.map_or(Quat::IDENTITY, |p| turn(&worlds[p]));
            let turn = Quat::from_rotation_arc(now, target);
            locals[a].rotation = (above.inverse() * turn * above * locals[a].rotation).normalize();
            worlds = self::worlds(&self.items, |i| locals[i]);
        }
        self.worlds = worlds;
        self.rest = self.worlds.iter().map(|w| (w.w_axis.truncate(), turn(w))).collect();
        if let Some(root) = self.rest.first_mut() {
            root.1 = Quat::IDENTITY;
        }
    }

    /// How much an item is scaled, on average.
    pub fn scale(&self, item: usize) -> f32 {
        self.worlds[item].determinant().abs().cbrt()
    }

    /// The new place of an item as a matrix.
    pub fn new_world(&self, item: usize) -> Mat4 {
        Mat4::from_rotation_translation(self.rest[item].1, self.rest[item].0)
    }
}

/// The rotation in a matrix, also if it is scaled.
fn turn(matrix: &Mat4) -> Quat {
    let m = Mat3::from_mat4(*matrix);
    let x = m.x_axis.try_normalize().unwrap_or(Vec3::X);
    let y = m.y_axis.reject_from_normalized(x).try_normalize().unwrap_or_else(|| x.any_orthonormal_vector());
    Quat::from_mat3(&Mat3::from_cols(x, y, x.cross(y))).normalize()
}

fn worlds(items: &[Item], local: impl Fn(usize) -> Local) -> Vec<Mat4> {
    let mut out: Vec<Mat4> = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let l = local(i);
        let own = Mat4::from_scale_rotation_translation(l.scale, l.rotation, l.translation);
        out.push(item.parent.map_or(Mat4::IDENTITY, |p| out[p]) * own);
    }
    out
}

/// The bone with a name of the editor.
fn human(name: &str) -> Option<Bone> {
    let name: String = name.chars().filter(|c| *c != ' ').collect();
    // Thumbs have other names, and a different first joint.
    let name = name.replace("ThumbProximal", "ThumbMetacarpal").replace("ThumbIntermediate", "ThumbProximal");
    Bone::ALL.into_iter().find(|b| b.name().eq_ignore_ascii_case(&name))
}
