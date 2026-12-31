//! Skeletons and animations of FBX files.

use std::{collections::HashMap, rc::Rc};

use oxivrm::glam::{Mat4, Quat, Vec3};

use crate::{
    Error,
    fbx_file::{Element, NOT_MOTION, parse},
    scene::{Clip, Local, Node, Scene, rate},
};

/// FBX counts time in these.
const TICKS: f64 = 46_186_158_000.0;
/// Newer files may count in these instead.
const NEW_TICKS: f64 = 141_120_000.0;

/// The named properties of an object.
pub struct Properties<'a>(pub Option<&'a Element>);

impl Properties<'_> {
    pub fn of(element: &Element) -> Properties<'_> {
        Properties(element.child("Properties70"))
    }

    pub fn get(&self, name: &str) -> Option<&Element> {
        self.0?.children.iter().find(|p| p.text(0) == name)
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        self.get(name)?.float(4).filter(|v| v.is_finite())
    }

    pub fn vector(&self, name: &str) -> Option<Vec3> {
        let p = self.get(name)?;
        let v = Vec3::new(p.float(4)? as f32, p.float(5)? as f32, p.float(6)? as f32);
        v.is_finite().then_some(v)
    }
}

/// How FBX builds a local transform.
#[derive(Clone)]
pub struct Model {
    translation: Vec3,
    rotation: Vec3,
    scale: Vec3,
    /// Axes in the order in which they turn.
    axes: [usize; 3],
    before: Quat,
    after: Quat,
    rotation_offset: Vec3,
    rotation_pivot: Vec3,
    scale_offset: Vec3,
    scale_pivot: Vec3,
}

pub fn euler(degrees: Vec3, axes: [usize; 3]) -> Quat {
    let [a, b, c] = axes.map(|i| Quat::from_axis_angle(Vec3::AXES[i], degrees[i].to_radians()));
    c * b * a
}

impl Model {
    pub fn new(p: &Properties) -> Self {
        let vector = |name| p.vector(name).unwrap_or_default();
        // Without this switch, the extra rotations and the order do not count.
        let active = p.number("RotationActive").is_some_and(|v| v != 0.0);
        let extra = |name| if active { euler(vector(name), [0, 1, 2]) } else { Quat::IDENTITY };
        let axes = match p.number("RotationOrder").filter(|_| active).unwrap_or(0.0) as i64 {
            1 => [0, 2, 1],
            2 => [1, 2, 0],
            3 => [1, 0, 2],
            4 => [2, 0, 1],
            5 => [2, 1, 0],
            _ => [0, 1, 2],
        };
        Self {
            translation: vector("Lcl Translation"),
            rotation: vector("Lcl Rotation"),
            scale: p.vector("Lcl Scaling").unwrap_or(Vec3::ONE),
            axes,
            before: extra("PreRotation"),
            after: extra("PostRotation").inverse(),
            rotation_offset: vector("RotationOffset"),
            rotation_pivot: vector("RotationPivot"),
            scale_offset: vector("ScalingOffset"),
            scale_pivot: vector("ScalingPivot"),
        }
    }

    fn local(&self, translation: Vec3, rotation: Vec3, scale: Vec3) -> Local {
        let turn = self.before * euler(rotation, self.axes) * self.after;
        let inner = self.scale_offset + self.scale_pivot - self.rotation_pivot - scale * self.scale_pivot;
        Local {
            translation: translation + self.rotation_offset + self.rotation_pivot + turn * inner,
            rotation: turn.normalize(),
            scale,
        }
    }

    pub fn rest(&self) -> Local {
        self.local(self.translation, self.rotation, self.scale)
    }
}

/// One number over time.
struct Curve {
    times: Vec<f64>,
    values: Vec<f32>,
    /// Flags, slope leaving this key, and slope arriving at the next.
    keys: Vec<(i64, f32, f32)>,
}

impl Curve {
    fn new(element: &Element, ticks: f64) -> Option<Self> {
        let list = |name| element.child(name).map(Element::list).unwrap_or_default();
        let times: Vec<f64> = list("KeyTime").iter().map(|t| t / ticks).collect();
        let values: Vec<f32> = list("KeyValueFloat").iter().map(|v| *v as f32).collect();
        let sorted = times.windows(2).all(|t| t[0] <= t[1]) && times.iter().all(|t| t.is_finite());
        if times.is_empty() || times.len() != values.len() || !sorted || !values.iter().all(|v| v.is_finite())
        {
            return None;
        }
        // Keys with the same settings share them.
        let (flags, data) = (list("KeyAttrFlags"), list("KeyAttrDataFloat"));
        let mut keys = Vec::with_capacity(times.len());
        for (i, count) in list("KeyAttrRefCount").iter().enumerate() {
            let slope =
                |k| data.get(i * 4 + k).map(|v| *v as f32).filter(|v| v.is_finite()).unwrap_or_default();
            let key = (flags.get(i).map_or(4, |f| *f as i64), slope(0), slope(1));
            keys.extend(std::iter::repeat_n(key, (*count as usize).min(times.len() - keys.len())));
        }
        keys.resize(times.len(), (4, 0.0, 0.0));
        Some(Self { times, values, keys })
    }

    fn sample(&self, time: f64) -> f32 {
        let next = self.times.partition_point(|t| *t <= time);
        if next == 0 {
            return self.values[0];
        }
        let last = next - 1;
        let (a, (flags, leave, arrive)) = (self.values[last], self.keys[last]);
        if next == self.times.len() {
            return a;
        }
        let (b, span) = (self.values[next], self.times[next] - self.times[last]);
        let t = ((time - self.times[last]) / span) as f32;
        if flags & 2 != 0 {
            return if flags & 0x100 != 0 { b } else { a };
        }
        if flags & 8 == 0 {
            return a + (b - a) * t;
        }
        let (span, t2, t3) = (span as f32, t * t, t * t * t);
        a * (2.0 * t3 - 3.0 * t2 + 1.0)
            + leave * span * (t3 - 2.0 * t2 + t)
            + b * (3.0 * t2 - 2.0 * t3)
            + arrive * span * (t3 - t2)
    }
}

/// Up to three curves, and the values where there is none.
type Channel = (Vec3, [Option<Rc<Curve>>; 3]);

fn sample(channel: &Channel, time: f64) -> Vec3 {
    Vec3::from_array(std::array::from_fn(|i| {
        channel.1[i].as_ref().map_or(channel.0[i], |curve| curve.sample(time))
    }))
}

fn ticks(root: &Element, version: u32) -> f64 {
    let flags = root.child("FBXHeaderExtension").and_then(|h| h.child("OtherFlags"));
    let definition = flags.and_then(|f| f.child("TCDefinition")).and_then(|d| d.int(0));
    match definition {
        Some(127) => TICKS,
        Some(_) => NEW_TICKS,
        None if version >= 8000 => NEW_TICKS,
        None => TICKS,
    }
}

pub fn matrix(element: Option<&Element>) -> Option<Mat4> {
    let list: [f64; 16] = element?.list().try_into().ok()?;
    let matrix = Mat4::from_cols_array(&list.map(|v| v as f32));
    matrix.is_finite().then_some(matrix)
}

pub fn read(bytes: &[u8]) -> Result<Scene, Error> {
    let (root, version) = parse(bytes, NOT_MOTION)?;
    let ticks = ticks(&root, version);
    let empty = Element::default();
    let objects = &root.child("Objects").unwrap_or(&empty).children;

    let (mut nodes, mut models, mut index) = (Vec::new(), Vec::new(), HashMap::new());
    let mut by_id: HashMap<i64, &Element> = HashMap::new();
    for object in objects {
        let Some(id) = object.int(0) else { continue };
        by_id.insert(id, object);
        if object.name == "Model" {
            let model = Model::new(&Properties::of(object));
            let name = object.text(1).split('\0').next().unwrap_or_default();
            let name = name.strip_prefix("Model::").unwrap_or(name).to_owned();
            index.insert(id, nodes.len());
            nodes.push(Node { name, parent: None, rest: model.rest(), bind: None });
            models.push(model);
        }
    }

    // What hangs below each object, and at which property.
    let mut below: HashMap<i64, Vec<(i64, &str)>> = HashMap::new();
    // The models each curve node moves, and whether it moves, turns or scales them.
    let mut targets: HashMap<i64, Vec<(usize, usize)>> = HashMap::new();
    for connection in &root.child("Connections").unwrap_or(&empty).children {
        let (Some(child), Some(parent)) = (connection.int(1), connection.int(2)) else { continue };
        below.entry(parent).or_default().push((child, connection.text(3)));
        if let (Some(child), Some(parent)) = (index.get(&child), index.get(&parent)) {
            nodes[*child].parent = Some(*parent);
        }
        let kinds = ["Lcl Translation", "Lcl Rotation", "Lcl Scaling"];
        let kind = kinds.iter().position(|k| *k == connection.text(3));
        if let (Some(node), Some(kind)) = (index.get(&parent), kind) {
            targets.entry(child).or_default().push((*node, kind));
        }
    }
    let below = |id: i64, kind: &'static str| {
        let list = below.get(&id).map(Vec::as_slice).unwrap_or_default();
        list.iter().filter_map(|(id, at)| Some((*id, *at, *by_id.get(id)?))).filter(move |c| c.2.name == kind)
    };

    for object in objects {
        if object.name == "Pose" && object.text(2) == "BindPose" {
            for part in object.children.iter().filter(|c| c.name == "PoseNode") {
                let node = part.child("Node").and_then(|n| n.int(0)).and_then(|id| index.get(&id));
                if let Some(node) = node {
                    nodes[*node].bind = matrix(part.child("Matrix"));
                }
            }
        }
    }
    for object in objects.iter().filter(|o| o.name == "Deformer") {
        for (bone, ..) in below(object.int(0).unwrap_or_default(), "Model") {
            let node = &mut nodes[index[&bone]];
            node.bind = node.bind.or_else(|| matrix(object.child("TransformLink")));
        }
    }

    let models = Rc::new(models);
    let mut curves: HashMap<i64, Option<Rc<Curve>>> = HashMap::new();
    let mut clips = Vec::new();
    for stack in objects.iter().filter(|o| o.name == "AnimationStack") {
        // For each model: translation, rotation and scale.
        let mut channels: Vec<[Option<Channel>; 3]> = models.iter().map(|_| [const { None }; 3]).collect();
        let mut warnings = Vec::new();
        for (layer, (layer_id, ..)) in below(stack.int(0).unwrap_or_default(), "AnimationLayer").enumerate() {
            for (curve_node, _, element) in below(layer_id, "AnimationCurveNode") {
                let properties = Properties::of(element);
                let mut parts = [None, None, None];
                for (id, at, element) in below(curve_node, "AnimationCurve") {
                    let axis = ["d|X", "d|Y", "d|Z"].iter().position(|a| *a == at);
                    let curve = curves.entry(id).or_insert_with(|| Curve::new(element, ticks).map(Rc::new));
                    if let Some(axis) = axis {
                        parts[axis] = curve.clone();
                    }
                }
                if parts.iter().all(Option::is_none) {
                    continue;
                }
                for (node, kind) in targets.get(&curve_node).into_iter().flatten().copied() {
                    let model = &models[node];
                    let rest = [model.translation, model.rotation, model.scale][kind];
                    let fixed = ["d|X", "d|Y", "d|Z"].map(|name| properties.number(name));
                    let fixed = std::array::from_fn(|i| fixed[i].map_or(rest[i], |v| v as f32));
                    if channels[node][kind].is_none() {
                        channels[node][kind] = Some((Vec3::from_array(fixed), parts.clone()));
                    } else if layer > 0 && warnings.is_empty() {
                        warnings.push("only the first animation layer was used".to_owned());
                    }
                }
            }
        }
        let all = || channels.iter().flatten().flatten().flat_map(|c| &c.1).flatten();
        let mut start = all().map(|c| c.times[0]).fold(f64::INFINITY, f64::min);
        let mut end = all().map(|c| c.times[c.times.len() - 1]).fold(f64::NEG_INFINITY, f64::max);
        let properties = Properties::of(stack);
        let limits = ["LocalStart", "LocalStop"].map(|n| properties.number(n).unwrap_or(0.0) / ticks);
        if limits[1] > limits[0] && limits[0] < end && limits[1] > start {
            (start, end) = (start.max(limits[0]), end.min(limits[1]));
        }
        if end < start {
            continue;
        }
        let name = stack.text(1).split('\0').next().unwrap_or_default();
        let rate = rate(all().map(|c| &c.times[..]));
        let keyed = channels.iter().map(|c| c.iter().any(Option::is_some)).collect();
        let models = models.clone();
        clips.push(Clip {
            name: name.strip_prefix("AnimStack::").unwrap_or(name).to_owned(),
            duration: end - start,
            rate,
            keyed,
            faces: Vec::new(),
            warnings,
            sample: Box::new(move |node, time| {
                let (model, [t, r, s]) = (&models[node], &channels[node]);
                let at = |c: &Option<Channel>, rest| c.as_ref().map_or(rest, |c| sample(c, start + time));
                model.local(at(t, model.translation), at(r, model.rotation), at(s, model.scale))
            }),
        });
    }

    let settings = root.child("GlobalSettings").map_or(Properties(None), Properties::of);
    let axis = settings.number("UpAxis").unwrap_or(1.0) as usize;
    let sign = settings.number("UpAxisSign").unwrap_or(1.0) as f32;
    let up = Vec3::AXES.get(axis).map_or(Vec3::Y, |a| *a * sign.signum());
    Ok(Scene { nodes, bones: None, up: Some(up), clips })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_follow_the_fbx_order() {
        let half = std::f32::consts::FRAC_PI_2;
        let mut model = Model::new(&Properties(None));
        model.before = Quat::from_rotation_x(half);
        model.after = Quat::from_rotation_y(half).inverse();
        let turned = model.local(Vec3::ZERO, Vec3::new(0.0, 0.0, 90.0), Vec3::ONE).rotation;
        let expected =
            Quat::from_rotation_x(half) * Quat::from_rotation_z(half) * Quat::from_rotation_y(-half);
        assert!(turned.angle_between(expected) < 1e-3);
        // XYZ means that X turns first.
        let xyz = euler(Vec3::new(90.0, 90.0, 0.0), [0, 1, 2]);
        assert!((xyz * Vec3::Y).distance(Vec3::X) < 1e-6);
        // A half turn around a pivot 1 m up moves the origin 2 m up.
        let mut model = Model::new(&Properties(None));
        model.rotation_pivot = Vec3::Y;
        let local = model.local(Vec3::ZERO, Vec3::Z * 180.0, Vec3::ONE);
        assert!(local.translation.distance(Vec3::Y * 2.0) < 1e-6);
    }

    #[test]
    fn curves_interpolate() {
        let curve = |flags, slope| Curve {
            times: vec![1.0, 3.0],
            values: vec![0.0, 4.0],
            keys: vec![(flags, slope, slope); 2],
        };
        assert_eq!([0.0, 1.5, 9.0].map(|t| curve(4, 0.0).sample(t)), [0.0, 1.0, 4.0]);
        assert_eq!([2.0, 3.0].map(|t| curve(2, 0.0).sample(t)), [0.0, 4.0]);
        assert_eq!(curve(0x102, 0.0).sample(2.0), 4.0);
        // Slopes equal to the straight line give a straight line, and flat ones ease.
        assert!((curve(8, 2.0).sample(1.5) - 1.0).abs() < 1e-6);
        assert!((curve(8, 0.0).sample(1.5) - 0.625).abs() < 1e-6);
    }
}
