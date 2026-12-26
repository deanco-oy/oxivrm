//! Checks the VRM part of a file: bones, expressions, springs and the license.

use std::collections::{HashMap, HashSet};

use oxivrm::{Bone, Gltf, Vrm};
use serde_json::{Map, Value, json};

use crate::{
    Facts, Finding, count,
    file::{Document, list, number},
    names,
    refs::each,
};

/// Sizes of the lists that VRM data points into.
struct Lengths {
    nodes: usize,
    meshes: usize,
    materials: usize,
    /// Number of shapes that each mesh can take.
    shapes: Vec<usize>,
    /// The mesh at each node.
    node_meshes: Vec<Option<usize>>,
}

/// Counts references that lead nowhere, by what they belong to.
#[derive(Default)]
struct Broken(Vec<(&'static str, Vec<String>)>);

impl Broken {
    fn add(&mut self, what: &'static str, name: impl Into<String>) {
        match self.0.iter_mut().find(|(other, _)| *other == what) {
            Some((_, names)) => names.push(name.into()),
            None => self.0.push((what, vec![name.into()])),
        }
    }

    fn report(self, findings: &mut Vec<Finding>) {
        for (what, list) in self.0 {
            findings
                .push(Finding::error(format!("{what}: {}", names(&list))).repair("remove those references"));
        }
    }
}

pub(crate) fn examine(document: &mut Document, findings: &mut Vec<Finding>, facts: &mut Facts) {
    let has = |name: &str| document.json["extensions"][name].is_object();
    let old = match (has("VRMC_vrm"), has("VRM")) {
        (true, _) => false,
        (false, true) => true,
        (false, false) => {
            let message = "there is no avatar in this file. It is another kind of 3D model or an animation";
            return findings.push(Finding::note(message));
        }
    };
    facts.format = if old { "VRM 0.x" } else { "VRM 1.0" };
    let shapes = |mesh: &Value| list(mesh, "primitives").iter().map(|p| list(p, "targets").len()).max();
    let lengths = Lengths {
        nodes: document.list("nodes").len(),
        meshes: document.list("meshes").len(),
        materials: document.list("materials").len(),
        shapes: document.list("meshes").iter().map(|m| shapes(m).unwrap_or(0)).collect(),
        node_meshes: document.list("nodes").iter().map(|n| number(&n["mesh"])).collect(),
    };
    let material_names: HashSet<String> =
        document.list("materials").iter().filter_map(|m| Some(m["name"].as_str()?.to_owned())).collect();
    let mut broken = Broken::default();
    let name = if old { "VRM" } else { "VRMC_vrm" };
    let Some(mut vrm) = document.json["extensions"].get_mut(name).map(Value::take) else { return };
    let mut bones = bones(&mut vrm["humanoid"], old, &lengths, findings);
    skeleton(document, &mut vrm["humanoid"], &mut bones, old, findings);
    if old {
        expressions0(&mut vrm, &lengths, &material_names, &mut broken);
        springs0(&mut vrm, &lengths, &mut broken, findings);
        materials0(&mut vrm, &lengths, findings);
    } else {
        expressions1(&mut vrm, &lengths, &mut broken, findings);
        constraints(document, &lengths, &mut broken);
        if let Some(springs) = document.json["extensions"].get_mut("VRMC_springBone") {
            springs1(springs, &lengths, &mut broken, findings);
        }
    }
    broken.report(findings);
    license(&vrm["meta"], old, findings, facts);
    // Reading a missing part above has left an empty value behind.
    if let Some(vrm) = vrm.as_object_mut() {
        vrm.retain(|_, value| !value.is_null());
    }
    document.json["extensions"][name] = vrm;
    behavior(document, findings);
}

/// Removes entries from a list that do not pass, and says how many went.
fn retain(json: &mut Value, key: &str, mut test: impl FnMut(&Value) -> bool) -> usize {
    let Some(list) = json.get_mut(key).and_then(Value::as_array_mut) else { return 0 };
    let before = list.len();
    list.retain(&mut test);
    before - list.len()
}

fn below(value: &Value, length: usize) -> bool {
    number(value).is_some_and(|i| i < length)
}

/// VRM 1.0 names thumb bones differently from 0.x.
const THUMBS: [(&str, &str); 4] = [
    ("leftThumbProximal", "leftThumbMetacarpal"),
    ("leftThumbIntermediate", "leftThumbProximal"),
    ("rightThumbProximal", "rightThumbMetacarpal"),
    ("rightThumbIntermediate", "rightThumbProximal"),
];

fn find_bone(name: &str, old: bool) -> Option<Bone> {
    let new = THUMBS.iter().find(|(o, _)| old && *o == name).map_or(name, |(_, new)| new);
    Bone::from_name(new)
}

/// Reads the bones, and removes those that cannot be used.
fn bones(
    humanoid: &mut Value,
    old: bool,
    lengths: &Lengths,
    findings: &mut Vec<Finding>,
) -> HashMap<Bone, usize> {
    let (mut found, mut lost, mut twice) = (HashMap::new(), Vec::new(), Vec::new());
    let mut accept = |name: &str, node: &Value| {
        let Some(bone) = find_bone(name, old) else { return true };
        let Some(node) = number(node).filter(|n| *n < lengths.nodes) else {
            lost.push(name.to_owned());
            return false;
        };
        if found.contains_key(&bone) {
            twice.push(name.to_owned());
            return false;
        }
        found.insert(bone, node);
        true
    };
    if old {
        retain(humanoid, "humanBones", |b| accept(b["bone"].as_str().unwrap_or_default(), &b["node"]));
    } else if let Some(bones) = humanoid.get_mut("humanBones").and_then(Value::as_object_mut) {
        let mut renamed = false;
        for side in ["left", "right"] {
            let name = |part: &str| format!("{side}Thumb{part}");
            if bones.contains_key(&name("Metacarpal")) {
                continue;
            }
            let Some(middle) = bones.shift_remove(&name("Intermediate")) else { continue };
            if let Some(first) = bones.insert(name("Proximal"), middle) {
                bones.insert(name("Metacarpal"), first);
            }
            renamed = true;
        }
        if renamed {
            let message =
                "the thumbs have the bone names of an early test version of VRM 1.0, so they bend wrong";
            findings.push(Finding::error(message).repair("give them their final names"));
        }
        bones.retain(|name, bone| accept(name, &bone["node"]));
    }
    if !lost.is_empty() {
        let message = format!("bones without a place in the skeleton: {}", names(&lost));
        findings.push(Finding::error(message).repair("remove them from the list"));
    }
    if !twice.is_empty() {
        let message = format!("bones listed twice: {}", names(&twice));
        findings.push(Finding::error(message).repair("keep the first of each"));
    }
    found
}

/// Checks how the bones hang together, and finds missing ones where only one can be meant.
fn skeleton(
    document: &Document,
    humanoid: &mut Value,
    bones: &mut HashMap<Bone, usize>,
    old: bool,
    findings: &mut Vec<Finding>,
) {
    let nodes = document.list("nodes");
    let mut parents = vec![None; nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        for child in list(node, "children") {
            if let Some(slot) = number(child).and_then(|c| parents.get_mut(c)) {
                *slot = Some(i);
            }
        }
    }
    let above = |node: usize| std::iter::successors(parents[node], |n| parents[*n]);
    let ancestors = |bone: Bone| std::iter::successors(bone.parent(), |b| b.parent());
    let (mut guessed, mut missing) = (Vec::new(), Vec::new());
    for bone in Bone::REQUIRED {
        if bones.contains_key(&bone) {
            continue;
        }
        let top = ancestors(bone).find_map(|b| bones.get(&b).copied());
        let bottoms = bones.iter().filter(|(b, _)| ancestors(**b).any(|a| a == bone)).map(|(_, node)| *node);
        // The nodes on the way down to every bone below, that are not bones yet.
        let mut between: Option<Vec<usize>> = None;
        for bottom in bottoms {
            let path: Vec<usize> = above(bottom).take_while(|n| Some(*n) != top).collect();
            between = Some(match between {
                Some(found) => found.into_iter().filter(|n| path.contains(n)).collect(),
                None => path,
            });
        }
        let mut free = between.unwrap_or_default();
        free.retain(|n| !bones.values().any(|taken| taken == n));
        match free[..] {
            [node] if top.is_some() => {
                bones.insert(bone, node);
                let node_name = nodes[node]["name"].as_str().unwrap_or("a node without a name");
                guessed.push(format!("{} (as {node_name:?})", bone.name()));
                // Required bones have the same names in both versions.
                match old {
                    true => {
                        if let Some(list) = humanoid.get_mut("humanBones").and_then(Value::as_array_mut) {
                            list.push(json!({ "bone": bone.name(), "node": node, "useDefaultValues": true }));
                        }
                    }
                    false => humanoid["humanBones"][bone.name()] = json!({ "node": node }),
                }
            }
            _ => missing.push(bone.name()),
        }
    }
    if !guessed.is_empty() {
        let message = format!("required bones not listed, but found in the skeleton: {}", names(&guessed));
        findings.push(Finding::error(message).repair("list them"));
    }
    if !missing.is_empty() {
        let message =
            format!("required bones are missing, so some programs refuse the avatar: {}", names(&missing));
        findings.push(Finding::error(message));
    }
    let mut nodes_taken: HashMap<usize, Bone> = HashMap::new();
    let (mut loose, mut shared) = (Vec::new(), Vec::new());
    for bone in Bone::ALL {
        let Some(node) = bones.get(&bone) else { continue };
        if let Some(other) = nodes_taken.insert(*node, bone) {
            shared.push(format!("{} and {}", other.name(), bone.name()));
            continue;
        }
        if let Some((parent, at)) = ancestors(bone).find_map(|b| Some((b, bones.get(&b)?)))
            && !above(*node).any(|n| n == *at)
        {
            loose.push(format!("{} (to {})", bone.name(), parent.name()));
        }
    }
    let flat = |node: &usize| list(&nodes[*node], "scale").iter().any(|s| s.as_f64() == Some(0.0));
    let flat: Vec<&str> =
        Bone::ALL.iter().filter(|b| bones.get(b).is_some_and(flat)).map(|b| b.name()).collect();
    if !flat.is_empty() {
        let message = format!("body parts shrunk to nothing, which can upset animations: {}", names(&flat));
        findings.push(Finding::warning(message));
    }
    if !shared.is_empty() {
        findings.push(Finding::error(format!("two bones in one place: {}", names(&shared))));
    }
    if !loose.is_empty() {
        let message =
            format!("bones that are not attached to the body part they belong to: {}", names(&loose));
        findings.push(Finding::error(message));
    }
}

fn expression_name(json: &Value) -> String {
    let (name, preset) = (json["name"].as_str().unwrap_or_default(), json["presetName"].as_str());
    let name = if name.is_empty() { preset.unwrap_or("without a name") } else { name };
    format!("{name:?}")
}

fn expressions0(vrm: &mut Value, lengths: &Lengths, material_names: &HashSet<String>, broken: &mut Broken) {
    if let Some(master) = vrm.get_mut("blendShapeMaster") {
        for group in each(master, "blendShapeGroups") {
            let shape = |b: &Value| {
                let mesh = number(&b["mesh"]).and_then(|m| lengths.shapes.get(m));
                mesh.is_some_and(|count| below(&b["index"], *count))
            };
            if retain(group, "binds", shape) > 0 {
                broken.add("expressions that use shapes that do not exist", expression_name(group));
            }
            let material =
                |v: &Value| v["materialName"].as_str().is_some_and(|name| material_names.contains(name));
            if retain(group, "materialValues", material) > 0 {
                broken.add("expressions that use materials that do not exist", expression_name(group));
            }
        }
    }
    if let Some(view) = vrm.get_mut("firstPerson")
        && retain(view, "meshAnnotations", |a| below(&a["mesh"], lengths.meshes)) > 0
    {
        broken.add("first person settings for meshes that do not exist", "meshAnnotations");
    }
}

fn expressions1(vrm: &mut Value, lengths: &Lengths, broken: &mut Broken, findings: &mut Vec<Finding>) {
    let mut misplaced = Vec::new();
    let all = vrm.get_mut("expressions").and_then(Value::as_object_mut);
    if let Some(all) = all {
        if let Some(custom) = all.get_mut("custom").and_then(Value::as_object_mut) {
            let wrong = custom.keys().filter(|name| oxivrm::Preset::from_name(name).is_some());
            let wrong: Vec<String> = wrong.cloned().collect();
            misplaced = wrong.into_iter().filter_map(|name| custom.shift_remove_entry(&name)).collect();
        }
        for (name, expression) in &misplaced {
            let has = all.get("preset").is_some_and(|p| p.get(name).is_some());
            let (list, name) =
                if has { ("custom", format!("{name} (custom)")) } else { ("preset", name.clone()) };
            let list = all.entry(list).or_insert_with(|| Map::new().into());
            if let Some(list) = list.as_object_mut() {
                list.insert(name, expression.clone());
            }
        }
        for (name, e) in all.values_mut().filter_map(Value::as_object_mut).flatten() {
            let shape = |b: &Value| {
                let mesh = number(&b["node"]).and_then(|n| *lengths.node_meshes.get(n)?);
                mesh.is_some_and(|mesh| below(&b["index"], lengths.shapes[mesh]))
            };
            if retain(e, "morphTargetBinds", shape) > 0 {
                broken.add("expressions that use shapes that do not exist", name);
            }
            let mut lost = 0;
            for key in ["materialColorBinds", "textureTransformBinds"] {
                lost += retain(e, key, |b| below(&b["material"], lengths.materials));
            }
            if lost > 0 {
                broken.add("expressions that use materials that do not exist", name);
            }
        }
    }
    if !misplaced.is_empty() {
        let misplaced: Vec<_> = misplaced.into_iter().map(|(name, _)| name).collect();
        let message = format!("standard expressions in the list for custom ones: {}", names(&misplaced));
        findings.push(
            Finding::error(message).repair("move them to their own list, or rename them if they are there"),
        );
    }
    if let Some(view) = vrm.get_mut("firstPerson")
        && retain(view, "meshAnnotations", |a| below(&a["node"], lengths.nodes)) > 0
    {
        broken.add("first person settings for meshes that do not exist", "meshAnnotations");
    }
}

/// Turns numbers that were written as text into numbers.
fn numbers_from_text(json: &mut Value, keys: &[&str]) -> usize {
    let mut changed = 0;
    for key in keys {
        let Some(value) = json.get_mut(*key) else { continue };
        if let Some(number) =
            value.as_str().and_then(|s| s.trim().parse::<f64>().ok()).filter(|n| n.is_finite())
        {
            *value = number.into();
            changed += 1;
        }
    }
    changed
}

fn report_text_numbers(changed: usize, findings: &mut Vec<Finding>) {
    if changed > 0 {
        let message = format!("{} of springs written as text", count(changed, "number"));
        findings.push(Finding::error(message).repair("write them as numbers"));
    }
}

/// Removes entries of a list that do not pass, and returns the new index of each entry.
fn renumber(json: &mut Value, key: &str, test: impl Fn(&Value) -> bool) -> Vec<Option<usize>> {
    let (mut new, mut next) = (Vec::new(), 0);
    retain(json, key, |entry| {
        let kept = test(entry);
        new.push(kept.then_some(next));
        next += usize::from(kept);
        kept
    });
    new
}

/// Follows a [`renumber`]. Says how many references had led nowhere before it.
fn follow(json: &mut Value, key: &str, new: &[Option<usize>]) -> usize {
    let Some(list) = json.get_mut(key).and_then(Value::as_array_mut) else { return 0 };
    let nowhere = list.iter().filter(|i| !below(i, new.len())).count();
    list.retain_mut(|i| {
        let to = number(i).and_then(|i| *new.get(i)?);
        *i = to.into();
        to.is_some()
    });
    nowhere
}

fn springs0(vrm: &mut Value, lengths: &Lengths, broken: &mut Broken, findings: &mut Vec<Finding>) {
    let Some(springs) = vrm.get_mut("secondaryAnimation") else { return };
    let new = renumber(springs, "colliderGroups", |g| below(&g["node"], lengths.nodes));
    if new.contains(&None) {
        broken.add("obstacles for springs without a bone", "colliderGroups");
    }
    let mut text = 0;
    for (i, group) in each(springs, "boneGroups").enumerate() {
        let name = match group["comment"].as_str() {
            Some(comment) if !comment.is_empty() => format!("{comment:?}"),
            _ => format!("number {i}"),
        };
        text += numbers_from_text(group, &["stiffiness", "gravityPower", "dragForce", "hitRadius"]);
        if retain(group, "bones", |b| below(b, lengths.nodes)) > 0 {
            broken.add("springs with bones that do not exist", &name);
        }
        if follow(group, "colliderGroups", &new) > 0 {
            broken.add("springs with obstacles that do not exist", &name);
        }
        // -1 stands for "none" here.
        if group.get("center").is_some_and(|c| *c != -1 && !below(c, lengths.nodes)) {
            group["center"] = (-1).into();
            broken.add("springs with a center that does not exist", &name);
        }
    }
    report_text_numbers(text, findings);
}

fn springs1(json: &mut Value, lengths: &Lengths, broken: &mut Broken, findings: &mut Vec<Finding>) {
    let colliders = renumber(json, "colliders", |c| below(&c["node"], lengths.nodes));
    if colliders.contains(&None) {
        broken.add("obstacles for springs without a bone", "colliders");
    }
    for group in each(json, "colliderGroups") {
        if follow(group, "colliders", &colliders) > 0 {
            broken.add("groups of obstacles with some that do not exist", "colliderGroups");
        }
    }
    let groups: Vec<_> = (0..list(json, "colliderGroups").len()).map(Some).collect();
    let (mut text, mut seen, mut repeated) = (0, HashSet::<usize>::new(), Vec::new());
    for (i, spring) in each(json, "springs").enumerate() {
        let name = spring["name"].as_str().map_or(format!("number {i}"), |name| format!("{name:?}"));
        for joint in each(spring, "joints") {
            text += numbers_from_text(joint, &["stiffness", "gravityPower", "dragForce", "hitRadius"]);
        }
        if retain(spring, "joints", |j| below(&j["node"], lengths.nodes)) > 0 {
            broken.add("springs with bones that do not exist", &name);
        }
        if follow(spring, "colliderGroups", &groups) > 0 {
            broken.add("springs with obstacles that do not exist", &name);
        }
        if let Some(spring) = spring.as_object_mut()
            && spring.get("center").is_some_and(|c| !below(c, lengths.nodes))
        {
            spring.shift_remove("center");
            broken.add("springs with a center that does not exist", &name);
        }
        // The last joint only marks the end, and may start another chain.
        let nodes: Vec<_> = list(spring, "joints").iter().filter_map(|j| number(&j["node"])).collect();
        let moved = &nodes[..nodes.len().saturating_sub(1)];
        if !moved.is_empty() && moved.iter().all(|n| seen.contains(n)) {
            repeated.push(name);
            spring["joints"] = json!([]);
        }
        seen.extend(moved);
    }
    let gone = retain(json, "springs", |s| !list(s, "joints").is_empty()) - repeated.len();
    if !repeated.is_empty() {
        let message = format!("springs for bones that already have one: {}", names(&repeated));
        findings.push(Finding::error(message).repair("keep the first"));
    }
    if gone > 0 {
        findings
            .push(Finding::error(format!("{} without bones", count(gone, "spring"))).repair("remove them"));
    }
    report_text_numbers(text, findings);
}

fn constraints(document: &mut Document, lengths: &Lengths, broken: &mut Broken) {
    const NAME: &str = "VRMC_node_constraint";
    for (i, node) in each(&mut document.json, "nodes").enumerate() {
        let kinds = ["roll", "aim", "rotation"];
        let Some(kind) =
            kinds.iter().map(|k| &node["extensions"][NAME]["constraint"][k]).find(|k| k.is_object())
        else {
            continue;
        };
        if number(&kind["source"]).is_some_and(|source| source < lengths.nodes && source != i) {
            continue;
        }
        broken.add(
            "bones that copy the movement of one that does not exist",
            node["name"].as_str().unwrap_or("?"),
        );
        let Some(extensions) = node.get_mut("extensions").and_then(Value::as_object_mut) else { continue };
        extensions.shift_remove(NAME);
        let empty = extensions.is_empty();
        if let Some(node) = node.as_object_mut().filter(|_| empty) {
            node.shift_remove("extensions");
        }
    }
}

/// VRM 0.x describes each material a second time, in the same order.
fn materials0(vrm: &mut Value, lengths: &Lengths, findings: &mut Vec<Finding>) {
    let described = list(vrm, "materialProperties").len();
    if described > lengths.materials {
        let mut next = 0;
        retain(vrm, "materialProperties", |_| {
            next += 1;
            next <= lengths.materials
        });
        let message = format!("the file describes {described} materials, but has only {}", lengths.materials);
        findings.push(Finding::error(message).repair("remove the extra descriptions"));
    } else if described < lengths.materials {
        let missing = count(lengths.materials - described, "material");
        findings.push(Finding::warning(format!("{missing} without toon settings, so they may look plain")));
    }
}

fn license(meta: &Value, old: bool, findings: &mut Vec<Finding>, facts: &mut Facts) {
    let text = |key: &str| meta[key].as_str().unwrap_or_default().trim().to_owned();
    if !meta.is_object() {
        let message = "the title, author and license are missing. Only the author can say what is allowed";
        return findings.push(Finding::error(message));
    }
    if old {
        facts.name = text("title");
        facts.authors = Some(text("author")).filter(|a| !a.is_empty()).into_iter().collect();
        facts.license = text("licenseName");
        if matches!(facts.license.as_str(), "" | "Other") && !text("otherLicenseUrl").is_empty() {
            facts.license = text("otherLicenseUrl");
        }
        facts.allows_changes = match facts.license.as_str() {
            "CC0" | "CC_BY" | "CC_BY_NC" | "CC_BY_SA" | "CC_BY_NC_SA" => Some(true),
            "CC_BY_ND" | "CC_BY_NC_ND" => Some(false),
            _ => None,
        };
    } else {
        facts.name = text("name");
        let authors = list(meta, "authors").iter().filter_map(Value::as_str);
        facts.authors = authors.filter(|a| !a.is_empty()).map(str::to_owned).collect();
        facts.license = text("licenseUrl");
        facts.allows_changes = Some(matches!(
            meta["modification"].as_str(),
            Some("allowModification" | "allowModificationRedistribution")
        ));
    }
    let missing = [("title", &facts.name), ("license", &facts.license)];
    let mut missing: Vec<_> =
        missing.iter().filter(|(_, text)| text.is_empty()).map(|(what, _)| *what).collect();
    if facts.authors.is_empty() {
        missing.push("author");
    }
    if !missing.is_empty() {
        findings.push(Finding::warning(format!("the avatar does not state its {}", missing.join(", "))));
    }
}

/// Loads the avatar as an app would, and looks at what it can do.
fn behavior(document: &Document, findings: &mut Vec<Finding>) {
    let load = |file| Vrm::from_gltf(&Gltf::from_vec(file)?);
    let loaded = document.write().map_err(|e| e.to_string()).and_then(|f| load(f).map_err(|e| e.to_string()));
    let avatar = match loaded {
        Ok(avatar) => avatar,
        Err(error) => return findings.push(Finding::error(format!("the avatar cannot be loaded: {error}"))),
    };
    // Those are explained better above.
    let known = ["required bones are missing", "the file "];
    for warning in avatar.warnings.iter().filter(|w| !known.iter().any(|k| w.starts_with(k))) {
        findings.push(Finding::warning(warning.clone()));
    }
    use oxivrm::Preset;
    let lacks = |preset: Preset| {
        let expression = avatar.expressions.list().iter().find(|e| e.preset == Some(preset));
        expression.is_none_or(|e| e.morphs.is_empty() && e.colors.is_empty() && e.textures.is_empty())
    };
    let groups = [
        ("the mouth cannot form", vec![Preset::Aa, Preset::Ih, Preset::Ou, Preset::Ee, Preset::Oh]),
        ("the face cannot show", vec![Preset::Happy, Preset::Angry, Preset::Sad, Preset::Relaxed]),
    ];
    for (what, presets) in groups {
        let missing: Vec<_> = presets.into_iter().filter(|p| lacks(*p)).map(|p| p.name()).collect();
        if !missing.is_empty() {
            findings.push(Finding::note(format!("{what}: {}", names(&missing))));
        }
    }
    if lacks(Preset::Blink) && (lacks(Preset::BlinkLeft) || lacks(Preset::BlinkRight)) {
        findings.push(Finding::note("the eyes cannot blink"));
    }
    let place = |bone: Bone| avatar.humanoid.rest_position(bone);
    if let (Some(head), Some(foot)) = (place(Bone::Head), place(Bone::LeftFoot)) {
        let height = (head.y - foot.y).abs();
        if !(0.1..=10.0).contains(&height) {
            let message =
                format!("the avatar is {height:.2} m tall from foot to head. Sizes should be in meters");
            findings.push(Finding::warning(message));
        }
    }
    let arm = |shoulder: Bone, hand: Bone| Some((place(hand)? - place(shoulder)?).normalize_or_zero());
    let left = arm(Bone::LeftUpperArm, Bone::LeftHand);
    let right = arm(Bone::RightUpperArm, Bone::RightHand);
    if let (Some(left), Some(right)) = (left, right) {
        if left.x < 0.0 && right.x > 0.0 {
            findings.push(Finding::error("left and right are swapped, or the avatar faces backward"));
        } else if left.x < 0.85 || right.x > -0.85 {
            let message = "the arms are not stretched out to the sides, so animations will look off";
            findings.push(Finding::warning(message));
        }
    }
}
