//! Hair and clothes that swing. Two kinds of scripts for it are common, and both work
//! differently from the springs of VRM, so the numbers are chosen to move alike.

use std::collections::{HashMap, HashSet};

use oxivrm::glam::{Mat4, Vec3};
use serde_json::{Value, json};

use super::{
    project::{float, is_on, list, local, rotation, vector},
    rig::Rig,
};

/// Frames per second that the scripts count in.
const RATE: f32 = 60.0;

/// The end of a chain that has no item of its own: where it hangs, and how far away.
pub struct End {
    pub parent: usize,
    pub offset: Vec3,
}

#[derive(Default)]
pub struct Swing {
    /// The items that are needed.
    pub used: HashSet<usize>,
    pub ends: Vec<End>,
    pub colliders: Vec<(usize, Value)>,
    pub springs: Vec<Spring>,
}

pub struct Spring {
    pub name: String,
    pub joints: Vec<Joint>,
    /// Numbers of colliders.
    pub hits: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum At {
    Item(usize),
    End(usize),
}

pub struct Joint {
    pub at: At,
    pub settings: Value,
}

/// How a chain swings. All but the angle are shares from 0 to 1.
struct Feel<'a> {
    /// How much of the way back it goes in each frame.
    pull: f32,
    /// How much of its speed it keeps.
    keep: f32,
    /// How far down it hangs in the end.
    hang: f32,
    /// Its thickness in meters.
    radius: f32,
    /// The furthest it bends, in degrees.
    angle: Option<f32>,
    /// How the numbers change along the chain, if they do.
    curves: [&'a Value; 3],
}

pub fn read(rig: &Rig) -> Swing {
    let mut out = Swing::default();
    let mut known: HashMap<i64, usize> = HashMap::new();
    let bones: HashSet<usize> = rig.bones.values().copied().collect();
    let mut taken: HashSet<usize> = HashSet::new();
    for (own, s) in rig.scripts(&["pull", "spring", "multiChildType"]) {
        let root =
            if local(&s["rootTransform"]).is_some() { rig.item(&s["rootTransform"]) } else { Some(own) };
        let Some(root) = root else { continue };
        let left_out: HashSet<usize> =
            list(&s["ignoreTransforms"]).iter().filter_map(|t| rig.item(t)).collect();
        let pull = float(&s["pull"], 0.2).clamp(0.0, 1.0);
        let feel = Feel {
            pull,
            keep: float(&s["spring"], 0.2).clamp(0.0, 1.0),
            hang: float(&s["gravity"], 0.0) * (1.0 - float(&s["gravityFalloff"], 0.0).clamp(0.0, 1.0)),
            radius: float(&s["radius"], 0.0) * rig.scale(root),
            angle: (float(&s["limitType"], 0.0) != 0.0).then(|| float(&s["maxAngleX"], 45.0)),
            curves: [&s["pullCurve"], &s["springCurve"], &s["radiusCurve"]],
        };
        let hits = colliders(rig, &s["colliders"], &mut known, &mut out);
        // Several chains below one item each swing on their own.
        let apart = float(&s["multiChildType"], 0.0) == 0.0;
        let end = vector(&s["endpointPosition"]);
        chains(rig, root, &left_out, &bones, apart, end, &feel, &hits, &mut taken, &mut out);
    }
    for (own, s) in rig.scripts(&["m_Damping", "m_Elasticity"]) {
        let mut roots: Vec<usize> = rig.item(&s["m_Root"]).into_iter().collect();
        roots.extend(list(&s["m_Roots"]).iter().filter_map(|t| rig.item(t)));
        let left_out: HashSet<usize> = list(&s["m_Exclusions"]).iter().filter_map(|t| rig.item(t)).collect();
        let hits = colliders(rig, &s["m_Colliders"], &mut known, &mut out);
        for root in roots {
            let gravity = vector(&s["m_Gravity"]) + vector(&s["m_Force"]);
            let pull = float(&s["m_Elasticity"], 0.1).clamp(0.0, 1.0);
            // Gravity is a distance here, as if the chain was 10 cm long.
            let down = (-gravity.y).max(0.0) / 0.1;
            let feel = Feel {
                pull,
                keep: 1.0 - float(&s["m_Damping"], 0.1).clamp(0.0, 1.0),
                hang: down / (down + pull.max(1e-3)),
                radius: float(&s["m_Radius"], 0.0) * rig.scale(own),
                angle: None,
                curves: [&s["m_ElasticityDistrib"], &Value::Null, &s["m_RadiusDistrib"]],
            };
            let mut end = vector(&s["m_EndOffset"]);
            let length = float(&s["m_EndLength"], 0.0);
            if end == Vec3::ZERO && length > 0.0 {
                end = Vec3::splat(f32::NAN).with_x(length);
            }
            chains(rig, root, &left_out, &bones, false, end, &feel, &hits, &mut taken, &mut out);
        }
    }
    out
}

/// Makes springs of a tree of items: one that follows the first child, and one for each branch.
#[allow(clippy::too_many_arguments)]
fn chains(
    rig: &Rig,
    root: usize,
    left_out: &HashSet<usize>,
    bones: &HashSet<usize>,
    apart: bool,
    end: Vec3,
    feel: &Feel,
    hits: &[usize],
    taken: &mut HashSet<usize>,
    out: &mut Swing,
) {
    let children = |item: usize| {
        let fits = |c: &usize| !left_out.contains(c) && !bones.contains(c);
        rig.items[item].children.iter().copied().filter(fits).collect::<Vec<_>>()
    };
    let below = children(root);
    let mut starts = vec![root];
    if below.len() > 1 && apart || bones.contains(&root) {
        starts = below;
    }
    starts.reverse();
    while let Some(start) = starts.pop() {
        let mut chain = vec![start];
        loop {
            let below = children(chain[chain.len() - 1]);
            let Some((next, others)) = below.split_first() else { break };
            starts.extend(others.iter().rev());
            chain.push(*next);
        }
        // Two scripts can't move the same item.
        if chain.iter().any(|i| taken.contains(i)) {
            continue;
        }
        let mut places: Vec<(At, Vec3)> = chain.iter().map(|i| (At::Item(*i), rig.rest[*i].0)).collect();
        let last = chain[chain.len() - 1];
        if end != Vec3::ZERO {
            let place = if end.y.is_nan() {
                // As long as the last part, times a number.
                let before = rig.items[last].parent.map_or(places[0].1, |p| rig.rest[p].0);
                places[places.len() - 1].1 + (places[places.len() - 1].1 - before) * end.x
            } else {
                rig.worlds[last].transform_point3(end)
            };
            let offset = rig.new_world(last).inverse().transform_point3(place);
            out.ends.push(End { parent: last, offset });
            places.push((At::End(out.ends.len() - 1), place));
        }
        // Ends in the same place as their parents have no direction to swing in.
        while places.len() > 1 && places[places.len() - 1].1.distance(places[places.len() - 2].1) < 1e-4 {
            places.pop();
        }
        if places.len() < 2 {
            continue;
        }
        let count = (places.len() - 1) as f32;
        let joint = |i: usize| {
            let length = places.get(i + 1).map_or(0.0, |next| places[i].1.distance(next.1));
            let [pull, keep, radius] = feel.curves.map(|c| along(c, i as f32 / count));
            // Moving by this much in a frame turns the joint by that share of the way back.
            let stiffness = (feel.pull * pull).clamp(0.0, 1.0) * length * RATE;
            let hang = feel.hang.clamp(-0.9, 0.9);
            let mut settings = json!({
                "hitRadius": feel.radius * radius,
                "stiffness": stiffness,
                "gravityPower": stiffness * hang.abs() / (1.0 - hang.abs()),
                "gravityDir": [0.0, if hang < 0.0 { 1.0 } else { -1.0 }, 0.0],
                "dragForce": 1.0 - (feel.keep * keep).clamp(0.0, 0.98),
            });
            if let Some(angle) = feel.angle.filter(|a| *a < 179.0) {
                let cone = json!({"cone": {"angle": angle.max(0.0).to_radians()}});
                settings["extensions"] =
                    json!({"VRMC_springBone_limit": {"specVersion": "1.0-draft", "limit": cone}});
            }
            settings
        };
        let joints = (0..places.len()).map(|i| Joint { at: places[i].0, settings: joint(i) }).collect();
        taken.extend(&chain);
        out.used.extend(&chain);
        out.springs.push(Spring { name: rig.items[start].name.clone(), joints, hits: hits.to_vec() });
    }
}

/// A curve at a place from 0 to 1. Without points it changes nothing.
fn along(curve: &Value, at: f32) -> f32 {
    let keys = list(&curve["m_Curve"]);
    let key = |k: &Value| (float(&k["time"], 0.0), float(&k["value"], 1.0));
    let (Some(first), Some(last)) = (keys.first().map(key), keys.last().map(key)) else { return 1.0 };
    if at <= first.0 {
        return first.1;
    }
    for pair in keys.windows(2) {
        let (a, b) = (key(&pair[0]), key(&pair[1]));
        if at <= b.0 {
            return a.1 + (b.1 - a.1) * (at - a.0) / (b.0 - a.0).max(1e-6);
        }
    }
    last.1
}

/// The numbers of the colliders in a list.
fn colliders(rig: &Rig, value: &Value, known: &mut HashMap<i64, usize>, out: &mut Swing) -> Vec<usize> {
    let mut hits = Vec::new();
    for id in list(value).iter().filter_map(local) {
        if let Some(number) = known.get(&id) {
            hits.push(*number);
            continue;
        }
        let Some(object) = rig.objects.get(&id) else { continue };
        let s = &object.value;
        let Some(own) = rig.item(&s["m_GameObject"]).filter(|i| rig.items[*i].shown) else { continue };
        if s.get("m_Enabled").is_some_and(|e| !is_on(e)) {
            continue;
        }
        let found = if s.get("shapeType").is_some() {
            let item = rig.item(&s["rootTransform"]).unwrap_or(own);
            let kind = float(&s["shapeType"], 0.0) as i64;
            let axis = rotation(&s["rotation"]) * Vec3::Y;
            let (radius, height) = (float(&s["radius"], 0.0), float(&s["height"], 0.0));
            let center = vector(&s["position"]);
            Some((item, shape(rig, item, kind, center, axis, radius, height, is_on(&s["insideBounds"]))))
        } else if s.get("m_Bound").is_some() && s.get("m_Radius").is_some() {
            let axis = Vec3::AXES[(float(&s["m_Direction"], 1.0) as usize).min(2)];
            let (radius, height) = (float(&s["m_Radius"], 0.0), float(&s["m_Height"], 0.0));
            let center = vector(&s["m_Center"]);
            let kind = i64::from(height > radius * 2.0);
            Some((own, shape(rig, own, kind, center, axis, radius, height, is_on(&s["m_Bound"]))))
        } else {
            None
        };
        if let Some((item, shape)) = found {
            out.used.insert(item);
            out.colliders.push((item, shape));
            known.insert(id, out.colliders.len() - 1);
            hits.push(out.colliders.len() - 1);
        }
    }
    hits
}

/// A ball (0), a capsule (1) or a plane (2), as the file format has it.
#[allow(clippy::too_many_arguments)]
fn shape(
    rig: &Rig,
    item: usize,
    kind: i64,
    center: Vec3,
    axis: Vec3,
    radius: f32,
    height: f32,
    inside: bool,
) -> Value {
    let to: Mat4 = rig.new_world(item).inverse() * rig.worlds[item];
    let at = |p: Vec3| to.transform_point3(p).to_array();
    let size = radius * rig.scale(item);
    let half = axis * (height / 2.0 - radius).max(0.0);
    let extended = |shape: Value, simple: Value| {
        json!({
            "shape": simple,
            "extensions": {"VRMC_springBone_extended_collider": {"specVersion": "1.0", "shape": shape}},
        })
    };
    match kind {
        2 => {
            let normal = to.transform_vector3(axis).normalize_or(Vec3::Y);
            let place = Vec3::from_array(at(center));
            // Programs that don't know planes get a very large ball.
            let ball = json!({"sphere": {"offset": (place - normal * 10.0).to_array(), "radius": 10.0}});
            extended(json!({"plane": {"offset": place.to_array(), "normal": normal.to_array()}}), ball)
        }
        1 if half != Vec3::ZERO => {
            let (a, b) = (at(center - half), at(center + half));
            let capsule = |inside: bool| match inside {
                true => json!({"capsule": {"offset": a, "tail": b, "radius": size, "inside": true}}),
                false => json!({"capsule": {"offset": a, "tail": b, "radius": size}}),
            };
            if inside { extended(capsule(true), far()) } else { json!({"shape": capsule(false)}) }
        }
        _ => {
            let ball = json!({"offset": at(center), "radius": size});
            if inside {
                let mut inner = ball;
                inner["inside"] = json!(true);
                extended(json!({"sphere": inner}), far())
            } else {
                json!({"shape": {"sphere": ball}})
            }
        }
    }
}

/// A collider that nothing reaches, for programs that don't know the real one.
fn far() -> Value {
    json!({"sphere": {"offset": [0.0, -10000.0, 0.0], "radius": 0.0}})
}
