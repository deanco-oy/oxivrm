//! 3D models: the skeleton and meshes of an FBX file, as the editor imports them.

use std::collections::HashMap;

use oxivrm::glam::{Mat3, Mat4, Quat, Vec2, Vec3};

use crate::{
    Error,
    fbx::{Model as Placing, Properties, euler, matrix},
    fbx_file::{Element, parse},
    scene::Local,
};

/// A part of the hierarchy. Lengths are in meters.
pub struct Part {
    pub name: String,
    pub parent: Option<usize>,
    pub local: Local,
    pub mesh: Option<usize>,
    /// The materials of the mesh, only those that it uses.
    pub materials: Vec<String>,
}

pub struct Bone {
    pub name: String,
    /// Where it is in [`Model::parts`].
    pub part: usize,
    /// From the mesh to the bone.
    pub bind: Mat4,
}

/// A way in which a mesh can change, such as a closed eye.
pub struct Shape {
    pub name: String,
    /// The points that move, and how far.
    pub moves: Vec<(u32, Vec3, Vec3)>,
}

#[derive(Default)]
pub struct Mesh {
    pub points: Vec<Vec3>,
    /// For each corner of each triangle.
    pub corners: Vec<Corner>,
    /// For each triangle, which of the materials it has.
    pub slots: Vec<u32>,
    pub bones: Vec<Bone>,
    /// For each point, bones and how strongly they pull.
    pub weights: Vec<Vec<(u32, f32)>>,
    pub shapes: Vec<Shape>,
}

#[derive(Debug, Clone, Copy)]
pub struct Corner {
    pub point: u32,
    pub normal: Vec3,
    pub uv: Vec2,
}

/// A material as the model describes it, for those that have no file of their own.
#[derive(Debug, Clone)]
pub struct Paint {
    pub color: Vec3,
    pub opacity: f32,
    /// Name of the picture, without folders.
    pub picture: Option<String>,
}

pub struct Model {
    /// Parents come before children. The first one is the root.
    pub parts: Vec<Part>,
    pub meshes: Vec<Mesh>,
    pub paints: HashMap<String, Paint>,
}

/// How the editor was told to read the file.
pub struct Scaling {
    pub factor: f32,
    /// Whether to follow the units in the file.
    pub units: bool,
}

const SKIPPED: &[&str] = &["Video", "Thumbnail", "Takes", "AnimationCurve"];

/// Corners of triangles and points of shapes, in all meshes of a file.
const MAX_POINTS: usize = 1 << 26;

fn bad(what: &str) -> Error {
    Error::Malformed("FBX", what.to_owned())
}

fn name(element: &Element) -> String {
    let name = element.text(1).split('\0').next().unwrap_or_default();
    name.rsplit_once("::").map_or(name, |(_, name)| name).to_owned()
}

fn vectors(list: &[f64]) -> Vec<Vec3> {
    list.chunks_exact(3).map(|v| Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32)).collect()
}

/// The rotation that makes the file's up +Y and its front +Z.
fn upright(settings: &Properties) -> Quat {
    let axis = |name: &str, standard: usize| {
        let axis = settings.number(&format!("{name}Axis")).unwrap_or(standard as f64) as usize;
        let sign = settings.number(&format!("{name}AxisSign")).unwrap_or(1.0) as f32;
        Vec3::AXES.get(axis).map_or(Vec3::AXES[standard], |a| *a * sign.signum())
    };
    let (up, front) = (axis("Up", 1), axis("Front", 2));
    let right = up.cross(front);
    if right.length_squared() < 0.5 || up == Vec3::Y {
        return Quat::IDENTITY;
    }
    Quat::from_mat3(&Mat3::from_cols(right, up, front)).inverse()
}

pub fn read(bytes: &[u8], scaling: &Scaling) -> Result<Model, Error> {
    let (root, _) = parse(bytes, SKIPPED)?;
    let empty = Element::default();
    let settings = root.child("GlobalSettings").map_or(Properties(None), Properties::of);
    let unit = settings.number("UnitScaleFactor").filter(|u| *u > 0.0).unwrap_or(1.0) as f32;
    let scale = scaling.factor * if scaling.units { unit / 100.0 } else { 1.0 };
    let objects = &root.child("Objects").unwrap_or(&empty).children;
    let by_id: HashMap<i64, &Element> = objects.iter().filter_map(|o| Some((o.int(0)?, o))).collect();
    let mut below: HashMap<i64, Vec<(&Element, &str)>> = HashMap::new();
    let mut above: HashMap<i64, i64> = HashMap::new();
    for connection in &root.child("Connections").unwrap_or(&empty).children {
        let (Some(child), Some(parent)) = (connection.int(1), connection.int(2)) else { continue };
        let Some(element) = by_id.get(&child) else { continue };
        below.entry(parent).or_default().push((*element, connection.text(3)));
        if element.name == "Model" && (parent == 0 || by_id.get(&parent).is_some_and(|p| p.name == "Model")) {
            above.insert(child, parent);
        }
    }
    let below = |id: i64, kind: &'static str| {
        below.get(&id).into_iter().flatten().filter(move |c| c.0.name == kind).copied()
    };

    let mut paints = HashMap::new();
    for object in objects.iter().filter(|o| o.name == "Material") {
        let p = Properties::of(object);
        let picture = below(object.int(0).unwrap_or_default(), "Texture")
            .filter(|(_, at)| at.starts_with("Diffuse"))
            .find_map(|(t, _)| t.child("FileName").or(t.child("RelativeFilename")))
            .map(|f| f.text(0).rsplit(['/', '\\']).next().unwrap_or_default().to_owned());
        let color = p.vector("DiffuseColor").or_else(|| p.vector("Diffuse")).unwrap_or(Vec3::ONE);
        let opacity = p.number("Opacity").unwrap_or(1.0) as f32;
        paints.insert(name(object), Paint { color, opacity, picture });
    }

    let turn = upright(&settings);
    let mut parts = vec![Part {
        name: String::new(),
        parent: None,
        local: Local::IDENTITY,
        mesh: None,
        materials: Vec::new(),
    }];
    let tops: Vec<i64> = objects
        .iter()
        .filter(|o| o.name == "Model")
        .filter_map(|o| o.int(0))
        .filter(|id| above.get(id).is_none_or(|p| *p == 0))
        .collect();
    let mut index: HashMap<i64, usize> = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    // A single part at the top takes the place of the root.
    let alone = tops.len() == 1;
    let mut open: Vec<(i64, Option<usize>)> =
        tops.iter().rev().map(|id| (*id, (!alone).then_some(0))).collect();
    let mut geometric = Vec::new();
    while let Some((id, parent)) = open.pop() {
        if !seen.insert(id) {
            continue;
        }
        let element = by_id[&id];
        let p = Properties::of(element);
        let mut local = Placing::new(&p).rest();
        local.translation *= scale;
        if parent.is_none_or(|p| p == 0) && tops.contains(&id) {
            local.translation = turn * local.translation;
            local.rotation = turn * local.rotation;
        }
        let part = Part {
            name: name(element),
            parent,
            local,
            mesh: None,
            materials: below(id, "Material").map(|(m, _)| name(m)).collect(),
        };
        let own = match parent {
            Some(_) => {
                parts.push(part);
                parts.len() - 1
            }
            None => {
                parts[0] = part;
                0
            }
        };
        index.insert(id, own);
        if let Some((geometry, _)) = below(id, "Geometry").find(|(g, _)| g.child("Vertices").is_some()) {
            let vector = |name| p.vector(name).unwrap_or_default();
            // Moves the mesh without moving what hangs below.
            let offset = Mat4::from_scale_rotation_translation(
                p.vector("GeometricScaling").unwrap_or(Vec3::ONE),
                euler(vector("GeometricRotation"), [0, 1, 2]),
                vector("GeometricTranslation") * scale,
            );
            geometric.push((own, geometry, offset));
        }
        let children: Vec<_> = below(id, "Model").filter_map(|(m, _)| m.int(0)).collect();
        open.extend(children.into_iter().rev().map(|child| (child, Some(own))));
    }

    let mut worlds: Vec<Mat4> = Vec::with_capacity(parts.len());
    for part in &parts {
        let l = part.local;
        let own = Mat4::from_scale_rotation_translation(l.scale, l.rotation, l.translation);
        worlds.push(part.parent.map_or(Mat4::IDENTITY, |p| worlds[p]) * own);
    }
    let mut meshes = Vec::new();
    // Several parts can show the same mesh, and each gets its own here.
    let mut left = MAX_POINTS;
    let mut count = |points: usize| -> Result<(), Error> {
        left = left.checked_sub(points).ok_or_else(|| bad("its meshes have too many points"))?;
        Ok(())
    };
    for (part, geometry, offset) in geometric {
        let mut mesh = triangles(geometry, scale)?;
        count(mesh.corners.len() + mesh.points.len())?;
        let used: Vec<u32> = {
            let mut used = mesh.slots.clone();
            used.sort_unstable();
            used.dedup();
            used
        };
        let slot = |slot: u32| used.binary_search(&slot).unwrap_or_default() as u32;
        mesh.slots.iter_mut().for_each(|s| *s = slot(*s));
        let names = &parts[part].materials;
        parts[part].materials =
            used.iter().map(|s| names.get(*s as usize).cloned().unwrap_or_default()).collect();

        mesh.weights = vec![Vec::new(); mesh.points.len()];
        let id = geometry.int(0).unwrap_or_default();
        for (deformer, _) in below(id, "Deformer") {
            let deformer = deformer.int(0).unwrap_or_default();
            for (channel, _) in below(deformer, "Deformer") {
                let own = channel.int(0).unwrap_or_default();
                if channel.text(2) == "BlendShapeChannel" {
                    // Of several steps on the way, the last one is the full shape.
                    let Some((shape, _)) = below(own, "Geometry").last() else { continue };
                    let shape = self::shape(name(channel), shape, mesh.points.len(), scale);
                    count(1 + shape.moves.len())?;
                    mesh.shapes.push(shape);
                    continue;
                }
                let bone = below(own, "Model").find_map(|(m, _)| index.get(&m.int(0)?).copied());
                let Some(bone) = bone else { continue };
                let list = |name| channel.child(name).map(Element::list).unwrap_or_default();
                let link = || {
                    let link = matrix(channel.child("TransformLink")).filter(|m| m.determinant() != 0.0)?;
                    Some(meters(link, scale).inverse() * worlds[part])
                };
                let bind = matrix(channel.child("Transform")).map(|m| meters(m, scale)).or_else(link);
                let bind = bind.unwrap_or_else(|| worlds[bone].inverse() * worlds[part]) * offset;
                count(1 + list("Indexes").len())?;
                let number = mesh.bones.len() as u32;
                mesh.bones.push(Bone { name: parts[bone].name.clone(), part: bone, bind });
                for (point, weight) in list("Indexes").iter().zip(list("Weights")) {
                    let weight = *weight as f32;
                    let usable = weight > 0.0 && weight < 1e6;
                    if let Some(weights) = mesh.weights.get_mut(*point as usize).filter(|_| usable) {
                        weights.push((number, weight));
                    }
                }
            }
        }
        if mesh.bones.is_empty() && offset != Mat4::IDENTITY {
            let turn = Mat3::from_mat4(offset).inverse().transpose();
            mesh.points.iter_mut().for_each(|p| *p = offset.transform_point3(*p));
            mesh.corners.iter_mut().for_each(|c| c.normal = (turn * c.normal).normalize_or_zero());
            for (_, by, normal) in mesh.shapes.iter_mut().flat_map(|s| &mut s.moves) {
                (*by, *normal) = (offset.transform_vector3(*by), turn * *normal);
            }
        }
        parts[part].mesh = Some(meshes.len());
        meshes.push(mesh);
    }
    Ok(Model { parts, meshes, paints })
}

/// A matrix with its place in meters.
fn meters(mut matrix: Mat4, scale: f32) -> Mat4 {
    matrix.w_axis = (matrix.w_axis.truncate() * scale).extend(1.0);
    matrix
}

fn shape(name: String, element: &Element, points: usize, scale: f32) -> Shape {
    let list = |name| element.child(name).map(Element::list).unwrap_or_default();
    let (moves, normals) = (vectors(list("Vertices")), vectors(list("Normals")));
    let moves = list("Indexes").iter().zip(moves).enumerate().filter_map(|(i, (point, by))| {
        let normal = normals.get(i).copied().unwrap_or_default();
        let moved = by.is_finite() && by.length_squared() > 0.0;
        (moved && (*point as usize) < points).then_some((*point as u32, by * scale, normal))
    });
    let mut moves: Vec<_> = moves.collect();
    moves.sort_by_key(|m| m.0);
    moves.dedup_by_key(|m| m.0);
    // Channels are often called `mesh.shape`, but the editor keeps the whole name.
    Shape { name, moves }
}

/// Values that a mesh has for its corners, points or faces.
struct Layer<'a> {
    values: &'a [f64],
    indices: Option<&'a [f64]>,
    by: By,
    size: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum By {
    Corner,
    Point,
    Face,
    All,
}

impl<'a> Layer<'a> {
    fn new(geometry: &'a Element, layer: &str, values: &str, indices: &str, size: usize) -> Option<Self> {
        let layer = geometry.child(layer)?;
        let by = match layer.child("MappingInformationType").map_or("", |m| m.text(0)) {
            "ByVertice" | "ByVertex" => By::Point,
            "ByPolygon" => By::Face,
            "AllSame" => By::All,
            _ => By::Corner,
        };
        let indirect = layer.child("ReferenceInformationType").is_some_and(|r| r.text(0) != "Direct");
        let indices = layer.child(indices).map(Element::list).filter(|_| indirect);
        Some(Self { values: layer.child(values)?.list(), indices, by, size })
    }

    fn at(&self, corner: usize, point: usize, face: usize) -> Option<&[f64]> {
        let i = match self.by {
            By::Corner => corner,
            By::Point => point,
            By::Face => face,
            By::All => 0,
        };
        let i = match self.indices {
            Some(indices) => *indices.get(i).filter(|i| **i >= 0.0)? as usize,
            None => i,
        };
        self.values.get(i.checked_mul(self.size)?..)?.get(..self.size)
    }
}

fn triangles(geometry: &Element, scale: f32) -> Result<Mesh, Error> {
    let list = |name| geometry.child(name).map(Element::list).unwrap_or_default();
    let points: Vec<Vec3> = vectors(list("Vertices")).into_iter().map(|p| p * scale).collect();
    if !points.iter().all(|p| p.is_finite()) {
        return Err(bad("a mesh has points that are not numbers"));
    }
    let normals = Layer::new(geometry, "LayerElementNormal", "Normals", "NormalsIndex", 3);
    let uvs = Layer::new(geometry, "LayerElementUV", "UV", "UVIndex", 2);
    let slots = Layer::new(geometry, "LayerElementMaterial", "Materials", "", 1);
    let mut mesh = Mesh { points, ..Mesh::default() };
    let mut face: Vec<Corner> = Vec::new();
    let mut number = 0;
    for (i, point) in list("PolygonVertexIndex").iter().enumerate() {
        // The last corner of a face is stored as a negative number.
        let point = *point as i64;
        let (point, last) = if point < 0 { (!point, true) } else { (point, false) };
        let point = usize::try_from(point).ok().filter(|p| *p < mesh.points.len());
        let point = point.ok_or_else(|| bad("a mesh has a face without points"))?;
        let normal = normals.as_ref().and_then(|l| l.at(i, point, number));
        let normal = normal.map_or(Vec3::ZERO, |n| Vec3::new(n[0] as f32, n[1] as f32, n[2] as f32));
        let uv = uvs.as_ref().and_then(|l| l.at(i, point, number));
        let uv = uv.map_or(Vec2::ZERO, |uv| Vec2::new(uv[0] as f32, uv[1] as f32));
        face.push(Corner {
            point: point as u32,
            normal: if normal.is_finite() { normal.normalize_or_zero() } else { Vec3::ZERO },
            uv: if uv.is_finite() { uv } else { Vec2::ZERO },
        });
        if last {
            let slot =
                slots.as_ref().and_then(|l| l.at(i, point, number)).map_or(0, |s| s[0].max(0.0) as u32);
            cut(&mesh.points, &face, |corners| {
                mesh.corners.extend(corners);
                mesh.slots.push(slot);
            });
            face.clear();
            number += 1;
        }
    }
    smooth(&mut mesh);
    Ok(mesh)
}

/// Cuts a face into triangles, also if it has dents.
fn cut(points: &[Vec3], face: &[Corner], mut out: impl FnMut([Corner; 3])) {
    let at = |c: &Corner| points[c.point as usize];
    let mut left: Vec<Corner> = face.to_vec();
    let ring = || face.iter().zip(face.iter().cycle().skip(1));
    let normal: Vec3 = ring().map(|(a, b)| (at(a) - at(&face[0])).cross(at(b) - at(&face[0]))).sum();
    // Faces with very many corners are flat caps, for which a fan is good enough.
    while left.len() > 3 && left.len() < 256 {
        let count = left.len();
        let ear = (0..count).find(|i| {
            let [a, b, c] = [0, 1, 2].map(|k| at(&left[(i + k) % count]));
            let inside = |p: Vec3| {
                let side = |a: Vec3, b: Vec3| (b - a).cross(p - a).dot(normal) >= 0.0;
                p != a && p != b && p != c && side(a, b) && side(b, c) && side(c, a)
            };
            (b - a).cross(c - a).dot(normal) > 0.0 && !left.iter().any(|p| inside(at(p)))
        });
        let Some(i) = ear else { break };
        out([left[i], left[(i + 1) % count], left[(i + 2) % count]]);
        left.remove((i + 1) % count);
    }
    for i in 1..left.len().saturating_sub(1) {
        out([left[0], left[i], left[i + 1]]);
    }
}

/// Makes up normals where there are none.
fn smooth(mesh: &mut Mesh) {
    if mesh.corners.iter().all(|c| c.normal != Vec3::ZERO) {
        return;
    }
    let mut sums = vec![Vec3::ZERO; mesh.points.len()];
    for face in mesh.corners.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|i| mesh.points[face[i].point as usize]);
        face.iter().for_each(|corner| sums[corner.point as usize] += (b - a).cross(c - a));
    }
    for corner in mesh.corners.iter_mut().filter(|c| c.normal == Vec3::ZERO) {
        corner.normal = sums[corner.point as usize].normalize_or(Vec3::Y);
    }
}
