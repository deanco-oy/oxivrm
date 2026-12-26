//! Things that are not avatars: rooms, furniture, and what avatars hold or wear.

use std::collections::{BTreeMap, HashSet};

use glam::{Mat3, Quat, Vec3};
use serde_json::Value;

use crate::{
    Alpha, Bone, Error, Gltf, Material, Nodes, Placement, PropAnimation, Vrm,
    gltf::Extensions,
    json::{array, float, floats},
    material, prop_animation,
};

/// A room, a piece of furniture, a hat, a cup: any glTF model without an avatar in it.
///
/// Its nodes can be moved one by one, for example to open a door. To move all of
/// it, change the placement of [`Prop::nodes`]. Call [`Prop::update`] afterwards.
///
/// ```no_run
/// use oxivrm::{Bone, Gltf, Mount, Prop, Vrm};
///
/// let mut avatar = Vrm::from_slice(&std::fs::read("avatar.vrm")?)?;
/// let mut cup = Prop::from_gltf(&Gltf::from_path("cup.glb")?)?;
/// let grip = Mount::grip(&avatar, Bone::RightHand).expect("every avatar has hands");
///
/// // Every frame, for as long as the avatar holds the cup:
/// avatar.update(1.0 / 60.0);
/// cup.follow(&avatar, &grip);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct Prop {
    /// The node hierarchy, and where the prop stands in the world.
    pub nodes: Nodes,
    /// Indices equal the glTF material indices.
    pub materials: Vec<Material>,
    /// Lamps and suns in the file.
    pub lights: Vec<PropLight>,
    /// Animations in the file, in its order. None plays until you say so.
    pub animations: Vec<PropAnimation>,
    /// Problems in the file that were worked around.
    pub warnings: Vec<String>,
    /// By node, whether it is part of the scene that the file shows.
    shown: Vec<bool>,
    /// By node, the weights of morph targets that an animation can change.
    morphs: BTreeMap<usize, Vec<f32>>,
}

/// A light in a file (`KHR_lights_punctual`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PropLight {
    /// The node that carries the light. It shines along the node's -Z axis.
    pub node: usize,
    #[allow(missing_docs)]
    pub kind: PropLightKind,
    /// Linear color.
    pub color: [f32; 3],
    /// In lux for directional lights and in candela for the others. Many programs
    /// export other units, so compare it only with other lights of the same file.
    pub intensity: f32,
}

/// The shape of a light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PropLightKind {
    /// Far away, like the sun.
    Directional,
    /// Shines to all sides.
    Point,
    /// Shines in a cone. Angles are measured from its middle, in radians.
    Spot {
        /// Where the light starts to fade.
        inner: f32,
        /// Where the light ends.
        outer: f32,
    },
}

impl Prop {
    /// Loads a prop from a parsed glTF. A renderer also needs the [`Gltf`]. After
    /// uploading the meshes and images to the GPU, drop it to free the memory.
    pub fn from_gltf(gltf: &Gltf) -> Result<Self, Error> {
        let json = &gltf.json;
        if let Some(packing) = gltf.packing() {
            return Err(Error::Unsupported(packing.into()));
        }
        let mut warnings = gltf.warnings.clone();
        let nodes = Nodes::new(gltf, false);
        let mut materials = material::load(gltf, None);
        for (material, source) in materials.iter_mut().zip(&json.materials) {
            approximate(material, &source.extensions);
        }
        warnings.extend(gltf.missing_images());
        let scene = json.scenes.get(json.scene.unwrap_or(0));
        let shown = match scene {
            Some(scene) => {
                let roots: HashSet<usize> = scene.nodes.iter().copied().collect();
                nodes.closest_above(|i| roots.contains(&i)).iter().map(Option::is_some).collect()
            }
            None => vec![true; nodes.len()],
        };
        let lights = lights(gltf).into_iter().filter(|l| shown.get(l.node) == Some(&true)).collect();
        let (animations, morphs) = prop_animation::load(gltf, &nodes, &mut warnings);
        Ok(Self { nodes, materials, lights, animations, warnings, shown, morphs })
    }

    /// Whether a node is part of the scene that the file shows. The others are
    /// leftovers, or belong to another scene in the same file.
    pub fn is_shown(&self, node: usize) -> bool {
        self.shown.get(node).copied().unwrap_or(false)
    }

    /// The index of the first node with this name.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.name.as_deref() == Some(name))
    }

    /// The index of the first animation with this name.
    pub fn find_animation(&self, name: &str) -> Option<usize> {
        self.animations.iter().position(|a| a.name.as_deref() == Some(name))
    }

    /// Moves the animations that play on by `dt` seconds, together with the world
    /// transforms of what they move. Returns whether anything moved, so that you can
    /// skip the renderer's update if not. Without a playing animation it does nothing.
    ///
    /// ```no_run
    /// # use oxivrm::{Prop, Repeat};
    /// # fn example(room: &mut Prop, dt: f32) {
    /// let door = room.find_animation("open door").unwrap();
    /// room.animations[door].play(1.0, Repeat::Hold);  // and -1.0 to close it
    ///
    /// // Every frame:
    /// if room.animate(dt) {
    ///     // update the renderer's copy
    /// }
    /// # }
    /// ```
    pub fn animate(&mut self, dt: f32) -> bool {
        prop_animation::animate(&mut self.animations, &mut self.nodes, &mut self.morphs, dt)
    }

    /// Whether an animation in the file can move this node.
    pub fn is_animated(&self, node: usize) -> bool {
        self.animations.iter().any(|a| a.moves(node))
    }

    /// The current weights of a node's morph targets, if an animation in the file can
    /// change them.
    pub fn morph_weights(&self, node: usize) -> Option<&[f32]> {
        self.morphs.get(&node).map(Vec::as_slice)
    }

    /// Brings the world transforms up to date. Call it after moving the prop or its nodes.
    pub fn update(&mut self) {
        self.nodes.update_all();
    }

    /// Moves the prop along with an avatar. Call it once per frame, after
    /// [`Vrm::update`], for as long as the avatar holds or wears it. Afterwards the
    /// prop stays where it is.
    pub fn follow(&mut self, vrm: &Vrm, mount: &Mount) {
        self.nodes.placement = mount.placement(vrm);
        self.update();
    }
}

/// Where an avatar holds or wears a prop.
///
/// The axes are those of the avatar in its T-pose, whatever axes its real bones
/// have: +X to its left, +Y up and +Z forward. A mount that fits one avatar
/// therefore points the same way on every other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mount {
    /// The bone that carries the prop.
    pub bone: Bone,
    /// From the bone to the prop's origin, in meters for an avatar at its normal size.
    pub translation: Vec3,
    /// How the prop is turned.
    pub rotation: Quat,
    /// Size of the prop. It also grows and shrinks with the avatar.
    pub scale: f32,
}

impl Mount {
    /// At the origin of a bone.
    pub fn new(bone: Bone) -> Self {
        Self { bone, translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: 1.0 }
    }

    /// Inside the closed hand, which is [`Bone::LeftHand`] or [`Bone::RightHand`].
    ///
    /// The hand closes around the prop's origin. The prop's top (+Y) points to the
    /// side of the thumb and its front (+Z) along the stretched fingers, so that a
    /// cup or a torch is upright when the forearm points forward with the thumb up.
    pub fn grip(vrm: &Vrm, hand: Bone) -> Option<Self> {
        let (elbow, knuckles) = match hand {
            Bone::LeftHand => (
                Bone::LeftLowerArm,
                [Bone::LeftMiddleProximal, Bone::LeftIndexProximal, Bone::LeftRingProximal],
            ),
            Bone::RightHand => (
                Bone::RightLowerArm,
                [Bone::RightMiddleProximal, Bone::RightIndexProximal, Bone::RightRingProximal],
            ),
            _ => return None,
        };
        let rest = |bone| vrm.humanoid.rest_position(bone);
        let wrist = rest(hand)?;
        // Without fingers, guess the size of the palm from the forearm.
        let palm = knuckles.into_iter().find_map(rest).map(|k| k - wrist);
        let palm = palm.or_else(|| Some((wrist - rest(elbow)?) * 0.35))?;
        let out = if hand == Bone::LeftHand { Vec3::X } else { Vec3::NEG_X };
        let rotation = Quat::from_mat3(&Mat3::from_cols(Vec3::Z.cross(out), Vec3::Z, out));
        Some(Self {
            translation: palm * 0.85 + Vec3::NEG_Y * palm.length() * 0.35,
            rotation,
            ..Self::new(hand)
        })
    }

    /// On top of the head. The size of the head comes from its mesh, so this needs the file.
    pub fn on_head(gltf: &Gltf, vrm: &Vrm) -> Option<Self> {
        let (low, high) = vrm.bone_box(gltf, Bone::Head)?;
        let middle = (low + high) * 0.5;
        Some(Self { translation: Vec3::new(middle.x, high.y, middle.z), ..Self::new(Bone::Head) })
    }

    /// The mount that keeps a prop where it is right now. Use it to pick something up.
    pub fn keep(vrm: &Vrm, bone: Bone, prop: &Prop) -> Option<Self> {
        let (position, rotation) = vrm.humanoid.world(&vrm.nodes, bone)?;
        let (at, back) = (prop.nodes.placement, rotation.inverse());
        let scale = vrm.nodes.placement.scale;
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { return None };
        Some(Self {
            bone,
            translation: back * (at.translation - position) / scale,
            rotation: (back * at.rotation).normalize(),
            scale: at.scale / scale,
        })
    }

    /// Where the prop is now. If the avatar lacks the bone, the nearest one above carries it.
    pub fn placement(&self, vrm: &Vrm) -> Placement {
        let size = vrm.nodes.placement.scale;
        let world = vrm.humanoid.world(&vrm.nodes, self.bone);
        let (position, rotation) =
            world.unwrap_or((vrm.nodes.placement.translation, vrm.nodes.placement.rotation));
        Placement {
            translation: position + rotation * self.translation * size,
            rotation: (rotation * self.rotation).normalize(),
            scale: self.scale * size,
        }
    }
}

impl Vrm {
    /// The corners of a box around the vertices that belong mostly to one bone, seen
    /// from that bone in the T-pose. Use it to size what an avatar wears. `gltf` is
    /// the avatar's file.
    pub fn bone_box(&self, gltf: &Gltf, bone: Bone) -> Option<(Vec3, Vec3)> {
        let bone_node = self.humanoid.node(bone)?;
        let turn = self.humanoid.rest_rotation(bone)?;
        // Some files keep their bones in centimeters.
        let size = self.nodes[bone_node].world().transform_vector3(Vec3::X).length();
        let size = size / self.nodes.placement.scale;
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for node in self.nodes.iter() {
            let (Some(mesh), Some(skin)) = (node.mesh, node.skin) else { continue };
            let skin = &gltf.json.skins.get(skin)?;
            let Some(joint) = skin.joints.iter().position(|j| *j == bone_node) else { continue };
            let bind = skin.inverse_bind_matrices.and_then(|a| gltf.read_f32(a).ok());
            let bind = bind.as_ref().and_then(|m| m.get(joint * 16..joint * 16 + 16));
            let bind = bind.map_or(glam::Mat4::IDENTITY, glam::Mat4::from_cols_slice);
            for primitive in &gltf.json.meshes.get(mesh)?.primitives {
                let read = |name| gltf.read_f32(*primitive.attributes.get(name)?).ok();
                let (Some(places), Some(joints), Some(weights)) =
                    (read("POSITION"), read("JOINTS_0"), read("WEIGHTS_0"))
                else {
                    continue;
                };
                // Unused vertices can lie anywhere.
                let used = primitive.indices.and_then(|i| gltf.read_u32(i).ok());
                let used: Option<HashSet<usize>> = used.map(|u| u.into_iter().map(|i| i as usize).collect());
                let vertices = places.chunks_exact(3).enumerate();
                for (i, place) in vertices.filter(|(i, _)| used.as_ref().is_none_or(|u| u.contains(i))) {
                    let range = i * 4..i * 4 + 4;
                    let (Some(joints), Some(weights)) = (joints.get(range.clone()), weights.get(range))
                    else {
                        break;
                    };
                    let pairs = joints.iter().zip(weights).filter(|(j, _)| **j as usize == joint);
                    if pairs.map(|(_, w)| w).sum::<f32>() > 0.5 {
                        let at = turn * bind.transform_point3(Vec3::from_slice(place)) * size;
                        (low, high) = (low.min(at), high.max(at));
                    }
                }
            }
        }
        (low.is_finite() && high.is_finite()).then_some((low, high))
    }
}

/// Stands in for material extensions that would need another kind of renderer.
fn approximate(material: &mut Material, extensions: &Extensions) {
    let get = |name: &str| extensions.get(name).unwrap_or(&Value::Null);
    let old = get("KHR_materials_pbrSpecularGlossiness");
    if old.is_object() {
        material.color = floats(&old["diffuseFactor"], [1.0; 4]);
        material.color_texture = material::texture_json(&old["diffuseTexture"]);
        material.metallic = 0.0;
        material.roughness = 1.0 - float(&old["glossinessFactor"], 1.0);
        material.metallic_roughness_texture = None;
        // The gloss itself is in a texture, which has no counterpart here.
        if old["specularGlossinessTexture"].is_object() {
            material.roughness = material.roughness.max(0.6);
        }
    }
    // Glass lets light through without an alpha value. Show it as see-through.
    let glass = float(&get("KHR_materials_transmission")["transmissionFactor"], 0.0).clamp(0.0, 1.0);
    if glass > 0.0 && material.alpha == Alpha::Opaque {
        material.alpha = Alpha::Blend;
        material.color[3] = 1.0 - 0.8 * glass;
    }
}

fn lights(gltf: &Gltf) -> Vec<PropLight> {
    const NAME: &str = "KHR_lights_punctual";
    let list = array(gltf.json.extensions.get(NAME).map_or(&Value::Null, |e| &e["lights"]));
    let light = |(node, source): (usize, &crate::gltf::Node)| {
        let light = list.get(source.extensions.get(NAME)?["light"].as_u64()? as usize)?;
        let kind = match light["type"].as_str()? {
            "directional" => PropLightKind::Directional,
            "point" => PropLightKind::Point,
            "spot" => PropLightKind::Spot {
                inner: float(&light["spot"]["innerConeAngle"], 0.0),
                outer: float(&light["spot"]["outerConeAngle"], std::f32::consts::FRAC_PI_4),
            },
            _ => return None,
        };
        let intensity = float(&light["intensity"], 1.0).max(0.0);
        Some(PropLight { node, kind, color: floats(&light["color"], [1.0; 3]), intensity })
    };
    gltf.json.nodes.iter().enumerate().filter_map(light).collect()
}
