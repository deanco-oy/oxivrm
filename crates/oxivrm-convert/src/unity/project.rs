//! Puts scenes and prefabs together from the files that they are made of.
//!
//! A prefab can stand for another prefab or a 3D model with a list of changes.
//! Models are turned into the same kind of objects here, so that all of this
//! works the same for them.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
};

use oxivrm::glam::{Quat, Vec3, Vec4};
use serde_json::{Map, Value, json};

use super::{
    id::hashed,
    model::{self, Model, Scaling},
    package::Asset,
    yaml::{Document, documents, parse},
};

pub const GAME_OBJECT: u32 = 1;
pub const TRANSFORM: u32 = 4;
pub const RENDERER: u32 = 23;
pub const FILTER: u32 = 33;
pub const ANIMATOR: u32 = 95;
pub const SCRIPT: u32 = 114;
pub const SKINNED: u32 = 137;
/// Transforms of menus and texts.
const RECT_TRANSFORM: u32 = 224;
const PREFAB: u32 = 1001;

/// Prefabs in prefabs. More only appears in files made to do harm.
const MAX_DEPTH: usize = 24;
/// Values in all scenes and prefabs together, with those that prefabs bring into others.
const MAX_VALUES: usize = 1 << 25;
/// Bytes of a scene, prefab or other asset that is text, as reading it takes much more.
const MAX_TEXT: usize = 1 << 27;
/// The names of parts with everything above them, in all.
const MAX_PATHS: usize = 1 << 26;
/// Lists in changes are not longer than this.
const MAX_LIST: usize = 1 << 16;

pub fn number(value: &Value) -> Option<f32> {
    value.as_str()?.trim().parse().ok().filter(|v: &f32| v.is_finite())
}

pub fn float(value: &Value, standard: f32) -> f32 {
    number(value).unwrap_or(standard)
}

pub fn is_on(value: &Value) -> bool {
    float(value, 0.0) != 0.0
}

pub fn vector(value: &Value) -> Vec3 {
    let at = |key: &str| float(&value[key], 0.0);
    // The editor counts x to the right of the viewer, everybody else to the left.
    Vec3::new(-at("x"), at("y"), at("z"))
}

pub fn rotation(value: &Value) -> Quat {
    let at = |key: &str| float(&value[key], 0.0);
    let v = Vec4::new(at("x"), -at("y"), -at("z"), at("w"));
    Quat::from_vec4(v.try_normalize().unwrap_or(Vec4::W))
}

pub fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// What a value refers to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Reference {
    /// The file, or empty for the same one.
    pub file: String,
    pub id: i64,
}

pub fn reference(value: &Value) -> Option<Reference> {
    let id = value["fileID"].as_str()?.parse().ok().filter(|id| *id != 0)?;
    Some(Reference { file: value["guid"].as_str().unwrap_or_default().to_owned(), id })
}

/// What a value refers to in the same file.
pub fn local(value: &Value) -> Option<i64> {
    reference(value).filter(|r| r.file.is_empty()).map(|r| r.id)
}

#[derive(Debug, Clone)]
pub struct Object {
    pub class: u32,
    pub value: Value,
}

pub type Objects = BTreeMap<i64, Object>;

/// Gives the number of a part for a class, and an older one that means the same.
type Numbers = dyn Fn(u32) -> (i64, Option<i64>);

/// A model with the numbers of its parts.
pub struct Import {
    pub model: Model,
    /// By number and by name.
    pub meshes: HashMap<i64, usize>,
    pub materials: HashMap<i64, String>,
    pub objects: Objects,
}

pub struct Project {
    pub assets: HashMap<String, Asset>,
    metas: RefCell<HashMap<String, Rc<Value>>>,
    files: RefCell<HashMap<String, Rc<Objects>>>,
    imports: RefCell<HashMap<String, Option<Rc<Import>>>>,
    /// How many more values there may be.
    room: Cell<usize>,
    pub notes: RefCell<Vec<String>>,
}

impl Project {
    pub fn new(assets: HashMap<String, Asset>) -> Self {
        Self {
            assets,
            metas: RefCell::default(),
            files: RefCell::default(),
            imports: RefCell::default(),
            room: Cell::new(MAX_VALUES),
            notes: RefCell::default(),
        }
    }

    pub fn note(&self, text: impl Into<String>) {
        let (text, mut notes) = (text.into(), self.notes.borrow_mut());
        if !notes.contains(&text) {
            notes.push(text);
        }
    }

    /// Whether there is room for more values, which are counted then.
    fn fits(&self, values: usize) -> bool {
        let left = self.room.get().checked_sub(values);
        self.room.set(left.unwrap_or(0));
        self.note_missing();
        left.is_some()
    }

    /// Says so if there was no more room.
    pub fn note_missing(&self) {
        if self.room.get() == 0 {
            self.note("it has too many objects, so some are missing");
        }
    }

    /// The settings of an asset, below the name of what reads it.
    pub fn meta(&self, file: &str) -> Rc<Value> {
        if let Some(meta) = self.metas.borrow().get(file) {
            return meta.clone();
        }
        let meta = self.assets.get(file).map(|a| parse(&a.meta)).unwrap_or_default();
        let importer = meta.as_object().and_then(|m| m.iter().find(|(k, _)| k.ends_with("Importer")));
        let meta = Rc::new(importer.map(|(_, v)| v.clone()).unwrap_or_default());
        self.metas.borrow_mut().insert(file.to_owned(), meta.clone());
        meta
    }

    pub fn import(&self, file: &str) -> Option<Rc<Import>> {
        if let Some(import) = self.imports.borrow().get(file) {
            return import.clone();
        }
        let asset = self.assets.get(file).filter(|a| a.kind() == "fbx");
        let import = asset.and_then(|asset| match self.read_model(file, asset) {
            Ok(import) => Some(Rc::new(import)),
            Err(error) => {
                self.note(format!("{}: {error}", asset.path));
                None
            }
        });
        self.imports.borrow_mut().insert(file.to_owned(), import.clone());
        import
    }

    fn read_model(&self, file: &str, asset: &Asset) -> Result<Import, crate::Error> {
        let meta = self.meta(file);
        let sizes = &meta["meshes"];
        let on = |key: &str| sizes.get(key).is_none_or(is_on);
        let scaling = Scaling {
            factor: float(&sizes["globalScale"], 1.0),
            units: on("useFileScale") || !on("useFileUnits"),
        };
        let model = model::read(&asset.data, &scaling)?;

        // The numbers of parts, if the settings list them.
        let mut listed: HashMap<(u32, String), i64> = HashMap::new();
        for (id, name) in meta["fileIDToRecycleName"].as_object().into_iter().flatten() {
            if let (Ok(id), Some(name)) = (id.parse::<i64>(), name.as_str()) {
                listed.insert(((id / 100_000) as u32, name.to_owned()), id);
            }
        }
        for entry in list(&meta["internalIDToNameTable"]) {
            for (class, id) in entry["first"].as_object().into_iter().flatten() {
                let id = id.as_str().and_then(|id| id.parse().ok());
                if let (Ok(class), Some(id), Some(name)) = (class.parse(), id, entry["second"].as_str()) {
                    listed.insert((class, name.to_owned()), id);
                }
            }
        }
        let class_name = |class| match class {
            GAME_OBJECT => "GameObject",
            TRANSFORM => "Transform",
            RENDERER => "MeshRenderer",
            FILTER => "MeshFilter",
            ANIMATOR => "Animator",
            _ => "SkinnedMeshRenderer",
        };

        let mut import =
            Import { model, meshes: HashMap::new(), materials: HashMap::new(), objects: Objects::new() };
        let parts = &import.model.parts;
        let mut names: HashMap<&str, usize> = HashMap::new();
        let mut siblings: HashMap<(usize, &str), usize> = HashMap::new();
        let (mut paths, mut length): (Vec<String>, usize) = (Vec::new(), 0);
        // For each part, its number for each class, and older numbers that mean the same.
        let mut ids: Vec<Box<Numbers>> = Vec::new();
        let listed = Rc::new(listed);
        for (i, part) in parts.iter().enumerate() {
            let path = match part.parent {
                Some(parent) => {
                    let twin = siblings.entry((parent, &part.name)).or_default();
                    *twin += 1;
                    let twin = if *twin > 1 { format!(" {}", *twin - 1) } else { String::new() };
                    format!("{}/{}{twin}", paths[parent], part.name)
                }
                None => "//RootNode/root".to_owned(),
            };
            length += path.len();
            if length > MAX_PATHS {
                return Err(crate::Error::Malformed(
                    "FBX",
                    "its parts hang too deep below each other".into(),
                ));
            }
            paths.push(path.clone());
            let twin = names.entry(&part.name).or_default();
            let mut key = if *twin > 0 { format!("{} {twin}", part.name) } else { part.name.clone() };
            *twin += 1;
            if i == 0 {
                key = "//RootNode".into();
            }
            let listed = listed.clone();
            ids.push(Box::new(move |class| {
                let place = match class {
                    // Below the root, a GameObject is its path, and what it has comes after that.
                    GAME_OBJECT => format!("{path}0"),
                    _ => format!("{path}/{}0", class_name(class)),
                };
                let hash = hashed(class_name(class), &place);
                match listed.get(&(class, key.clone())) {
                    Some(id) => (*id, Some(hash)),
                    None => (hash, None),
                }
            }));
        }

        let mut same_name: HashMap<&str, usize> = HashMap::new();
        for part in parts {
            let Some(mesh) = part.mesh else { continue };
            let twin = same_name.entry(&part.name).or_default();
            import.meshes.insert(hashed("Mesh", &format!("{}{twin}", part.name)), mesh);
            *twin += 1;
            if let Some(id) = listed.get(&(43, part.name.clone())) {
                import.meshes.insert(*id, mesh);
            }
        }
        for name in parts.iter().flat_map(|p| &p.materials).chain(import.model.paints.keys()) {
            import.materials.insert(hashed("Material", &format!("{name}0")), name.clone());
            if let Some(id) = listed.get(&(21, name.clone())) {
                import.materials.insert(*id, name.clone());
            }
        }

        let mut replaced: HashMap<&str, &Value> = HashMap::new();
        for entry in list(&meta["externalObjects"]) {
            if entry["first"]["type"].as_str().is_some_and(|t| t.ends_with("Material")) {
                replaced.insert(entry["first"]["name"].as_str().unwrap_or_default(), &entry["second"]);
            }
        }
        let material = |name: &String| {
            replaced.get(name.as_str()).map(|v| (*v).clone()).unwrap_or_else(|| {
                match self.material_named(&asset.path, name) {
                    Some(guid) => json!({"fileID": "2100000", "guid": guid}),
                    None => {
                        json!({"fileID": hashed("Material", &format!("{name}0")).to_string(), "guid": file})
                    }
                }
            })
        };

        let mut objects = Objects::new();
        for (i, part) in parts.iter().enumerate() {
            let own = json!({"fileID": ids[i](GAME_OBJECT).0.to_string()});
            let mut add = |class: u32, mut value: Value| {
                if class != GAME_OBJECT {
                    value["m_GameObject"] = own.clone();
                    value["m_Enabled"] = json!("1");
                }
                objects.insert(ids[i](class).0, Object { class, value });
            };
            let name = if i == 0 { asset.stem() } else { &part.name };
            add(GAME_OBJECT, json!({"m_Name": name, "m_IsActive": "1", "m_TagString": "Untagged"}));
            let (t, r, s) = (part.local.translation, part.local.rotation, part.local.scale);
            let vector = |v: Vec3, x: f32| json!({"x": (v.x * x).to_string(), "y": v.y.to_string(), "z": v.z.to_string()});
            let above = part.parent.map_or(0, |p| ids[p](TRANSFORM).0);
            let turn = [("x", r.x), ("y", -r.y), ("z", -r.z), ("w", r.w)];
            let turn: Map<String, Value> =
                turn.iter().map(|(k, v)| (k.to_string(), json!(v.to_string()))).collect();
            add(
                TRANSFORM,
                json!({
                    "m_LocalPosition": vector(t, -1.0), "m_LocalRotation": turn, "m_LocalScale": vector(s, 1.0),
                    "m_Father": {"fileID": above.to_string()},
                }),
            );
            if i == 0 {
                add(ANIMATOR, json!({"m_Avatar": {"fileID": "9000000", "guid": file}}));
            }
            let Some(mesh) = part.mesh else { continue };
            let materials: Vec<Value> = part.materials.iter().map(material).collect();
            let id = import.meshes.iter().find(|(_, m)| **m == mesh).map_or(0, |(id, _)| *id);
            let shown = json!({"fileID": id.to_string(), "guid": file});
            let mesh = &import.model.meshes[mesh];
            if mesh.bones.is_empty() && mesh.shapes.is_empty() {
                add(FILTER, json!({"m_Mesh": shown}));
                add(RENDERER, json!({"m_Materials": materials}));
            } else {
                let bone = |b: &model::Bone| json!({"fileID": ids[b.part](TRANSFORM).0.to_string()});
                let bones: Vec<Value> = mesh.bones.iter().map(bone).collect();
                add(SKINNED, json!({"m_Mesh": shown, "m_Materials": materials, "m_Bones": bones}));
            }
        }
        // Files may use either number.
        for id in &ids {
            for class in [GAME_OBJECT, TRANSFORM, RENDERER, FILTER, SKINNED, ANIMATOR] {
                if let (main, Some(other)) = id(class) {
                    if objects.contains_key(&main) {
                        let value = json!({"same": main.to_string()});
                        objects.entry(other).or_insert(Object { class: 0, value });
                    }
                }
            }
        }
        drop(ids);
        import.objects = objects;
        Ok(import)
    }

    /// A material with this name, the closest to the model.
    fn material_named(&self, model: &str, name: &str) -> Option<&str> {
        let folder = |path: &str| path.rfind('/').unwrap_or(0);
        let common = |path: &str| path.bytes().zip(model.bytes()).take_while(|(a, b)| a == b).count();
        self.assets
            .iter()
            .filter(|(_, a)| a.kind() == "mat" && a.stem().eq_ignore_ascii_case(name))
            .max_by_key(|(id, a)| (common(&a.path).min(folder(model)), std::cmp::Reverse(*id)))
            .map(|(id, _)| id.as_str())
    }

    /// The objects of a file, with everything that it takes from other files.
    pub fn objects(&self, file: &str) -> Rc<Objects> {
        self.objects_at(file, 0)
    }

    fn objects_at(&self, file: &str, depth: usize) -> Rc<Objects> {
        if let Some(objects) = self.files.borrow().get(file) {
            return objects.clone();
        }
        if depth > MAX_DEPTH {
            return Rc::default();
        }
        // A file that contains itself finds nothing there.
        self.files.borrow_mut().insert(file.to_owned(), Rc::default());
        let objects = match self.assets.get(file) {
            Some(asset) if asset.kind() == "fbx" => {
                self.import(file).map(|i| i.objects.clone()).unwrap_or_default()
            }
            Some(asset) => {
                let full = self.room.get() == 0;
                let read = if full { Vec::new() } else { self.documents(asset) };
                let unread = read.is_empty() && !full && asset.data.len() <= MAX_TEXT;
                if unread && ["prefab", "unity"].contains(&&*asset.kind()) {
                    self.note(format!("{} is not saved as text, so it can't be read", asset.path));
                }
                let fits = self.fits(read.iter().map(|d| weight(&d.value)).sum());
                if fits { self.assemble(read, depth) } else { Objects::new() }
            }
            None => Objects::new(),
        };
        let objects = Rc::new(objects);
        self.files.borrow_mut().insert(file.to_owned(), objects.clone());
        objects
    }

    fn assemble(&self, documents: Vec<Document>, depth: usize) -> Objects {
        let mut out = Objects::new();
        // For each prefab in this one, its objects that are mentioned here.
        let mut mentioned: HashMap<i64, HashMap<i64, i64>> = HashMap::new();
        let either =
            |value: &Value, new: &str, old: &str| reference(&value[new]).or_else(|| reference(&value[old]));
        let mut placed = Vec::new();
        for d in documents {
            if d.class == PREFAB {
                placed.push((d.id, d.value));
            } else if d.stripped {
                let source = either(&d.value, "m_CorrespondingSourceObject", "m_PrefabParentObject");
                let prefab = either(&d.value, "m_PrefabInstance", "m_PrefabInternal");
                if let (Some(source), Some(prefab)) = (source, prefab) {
                    mentioned.entry(prefab.id).or_default().insert(source.id, d.id);
                }
            } else {
                out.insert(d.id, Object { class: d.class, value: d.value });
            }
        }
        for (instance, value) in placed {
            let source = either(&value, "m_SourcePrefab", "m_ParentPrefab").filter(|s| !s.file.is_empty());
            let Some(source) = source else { continue };
            let objects = self.objects_at(&source.file, depth + 1);
            if objects.is_empty() {
                continue;
            }
            if !self.fits(objects.values().map(|o| weight(&o.value)).sum()) {
                break;
            }
            let mentioned = mentioned.remove(&instance).unwrap_or_default();
            // Numbers that mean the same as others.
            let main = |id: i64| match objects.get(&id) {
                Some(Object { class: 0, value }) => {
                    value["same"].as_str().and_then(|id| id.parse().ok()).unwrap_or(id)
                }
                _ => id,
            };
            let mentioned: HashMap<i64, i64> = mentioned.iter().map(|(s, own)| (main(*s), *own)).collect();
            let moved = |id: i64| {
                let id = main(id);
                mentioned.get(&id).copied().unwrap_or((id ^ instance) & i64::MAX)
            };
            let changes = &value["m_Modification"];
            let mut gone: HashSet<i64> = HashSet::new();
            for key in ["m_RemovedComponents", "m_RemovedGameObjects"] {
                gone.extend(list(&changes[key]).iter().filter_map(reference).map(|r| moved(r.id)));
            }
            let parent = &changes["m_TransformParent"];
            for (id, object) in objects.iter() {
                let id = moved(*id);
                if object.class == 0 || gone.contains(&id) {
                    continue;
                }
                let mut object = object.clone();
                renumber(&mut object.value, &moved, 0);
                let is_transform = [TRANSFORM, RECT_TRANSFORM].contains(&object.class);
                if is_transform && local(&object.value["m_Father"]).is_none() {
                    object.value["m_Father"] = parent.clone();
                }
                out.insert(id, object);
            }
            for change in list(&changes["m_Modifications"]) {
                let Some(target) = reference(&change["target"]) else { continue };
                let Some(object) = out.get_mut(&moved(target.id)) else { continue };
                let Some(path) = change["propertyPath"].as_str() else { continue };
                if !set(&mut object.value, path, &change["value"], &change["objectReference"], |n| {
                    self.fits(n)
                }) {
                    break;
                }
            }
        }
        out
    }

    /// What is in an asset, if it is text and not too large.
    pub fn documents(&self, asset: &Asset) -> Vec<Document> {
        if asset.data.len() > MAX_TEXT {
            self.note(format!("{} is too large to be read", asset.path));
            return Vec::new();
        }
        documents(&asset.data)
    }

    /// The name and values of an asset with one object, such as a material.
    pub fn main_object(&self, file: &str, class: u32) -> Option<Value> {
        let asset = self.assets.get(file)?;
        self.documents(asset).into_iter().find(|d| d.class == class).map(|d| d.value)
    }
}

/// Changes the numbers of objects in the same file.
fn renumber(value: &mut Value, moved: &impl Fn(i64) -> i64, depth: usize) {
    if depth > 100 {
        return;
    }
    match value {
        Value::Object(map) => {
            if let Some(id) = map.get_mut("fileID") {
                let number = id.as_str().and_then(|id| id.parse().ok()).filter(|id| *id != 0);
                if let (Some(number), false) = (number, map.contains_key("guid")) {
                    map.insert("fileID".into(), Value::String(moved(number).to_string()));
                }
                return;
            }
            map.values_mut().for_each(|v| renumber(v, moved, depth + 1));
        }
        Value::Array(list) => list.iter_mut().for_each(|v| renumber(v, moved, depth + 1)),
        _ => {}
    }
}

/// How many values are in a value. Long texts count as several.
fn weight(value: &Value) -> usize {
    1 + match value {
        Value::Object(map) => map.values().map(weight).sum(),
        Value::Array(list) => list.iter().map(weight).sum(),
        Value::String(text) => text.len() / 64,
        _ => 0,
    }
}

/// Changes one property, such as `m_Materials.Array.data[2]`. Tells `fits` how many values
/// that adds, and returns `false` if those are too many.
fn set(value: &mut Value, path: &str, new: &Value, object: &Value, fits: impl Fn(usize) -> bool) -> bool {
    let mut at = value;
    let mut steps = path.split('.').peekable();
    while let Some(step) = steps.next() {
        if step == "Array" && steps.peek().is_some_and(|s| *s == "size" || s.starts_with("data[")) {
            let step = steps.next().unwrap_or_default();
            if !at.is_array() {
                *at = Value::Array(Vec::new());
            }
            let Value::Array(items) = at else { return true };
            let number = |text: &str| text.parse::<usize>().ok().filter(|n| *n < MAX_LIST);
            if step == "size" {
                if let Some(size) = new.as_str().and_then(number) {
                    // New items start as copies of the last one.
                    let last = items.last().cloned().unwrap_or_default();
                    if !fits(size.saturating_sub(items.len()).saturating_mul(weight(&last))) {
                        return false;
                    }
                    items.resize(size, last);
                }
                return true;
            }
            let Some(i) = step.strip_prefix("data[").and_then(|s| s.strip_suffix(']')).and_then(number)
            else {
                return true;
            };
            if items.len() <= i {
                if !fits(i + 1 - items.len()) {
                    return false;
                }
                items.resize(i + 1, Value::Null);
            }
            at = &mut items[i];
        } else {
            if !at.is_object() {
                *at = Value::Object(Map::new());
            }
            at = &mut at[step];
        }
    }
    let refers = reference(object).is_some() || at.get("fileID").is_some();
    let new = if refers { object } else { new };
    let room = fits(path.len() / 16 + weight(new));
    if room {
        *at = new.clone();
    }
    room
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_are_changed_by_their_path() {
        let mut value = json!({"a": {"x": "1"}, "list": ["1"], "material": {"fileID": "3"}});
        let none = json!({"fileID": "0"});
        set(&mut value, "a.x", &json!("2"), &none, |_| true);
        set(&mut value, "list.Array.size", &json!("3"), &none, |_| true);
        set(&mut value, "list.Array.data[2]", &json!("9"), &none, |_| true);
        set(&mut value, "list.Array.data[99999999]", &json!("9"), &none, |_| true);
        set(&mut value, "material", &json!(""), &none, |_| true);
        set(&mut value, "new.Array.data[0]", &json!(""), &json!({"fileID": "7", "guid": "x"}), |_| true);
        assert!(!set(&mut value, "list.Array.size", &json!("60000"), &none, |n| n < 1000));
        let expected = json!({
            "a": {"x": "2"}, "list": ["1", "1", "9"], "material": {"fileID": "0"},
            "new": [{"fileID": "7", "guid": "x"}],
        });
        assert_eq!(value, expected);
    }
}
