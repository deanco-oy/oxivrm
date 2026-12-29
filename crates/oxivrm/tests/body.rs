//! Clicks and touches on the avatar's body.

mod common;

use common::*;
use oxivrm::{glam::*, *};

fn load(name: &str) -> Option<(Vrm, Body)> {
    let gltf = Gltf::from_vec(avatar(name)?).unwrap();
    let vrm = Vrm::from_gltf(&gltf).unwrap();
    let body = Body::new(&gltf, &vrm);
    Some((vrm, body))
}

fn place(vrm: &Vrm, bone: Bone) -> Vec3 {
    vrm.nodes[vrm.humanoid.node(bone).unwrap()].world().w_axis.truncate()
}

#[test]
fn a_click_finds_the_body_part() {
    for name in [SAMPLE_A, SAMPLE_B, SAMPLE_0X] {
        let Some((mut vrm, body)) = load(name) else { return };
        for (scale, turn) in [(1.0, 0.0), (0.3, 2.0), (2.5, -1.0)] {
            let rotation = Quat::from_rotation_y(turn);
            vrm.nodes.placement = Placement { translation: Vec3::new(3.0, 1.0, -2.0), rotation, scale };
            vrm.humanoid.set_rotation(Bone::RightUpperArm, Quat::from_rotation_z(0.7));
            vrm.reset_springs();
            let size = place(&vrm, Bone::Head).distance(place(&vrm, Bone::Hips));
            let front = rotation * Vec3::Z;
            let halfway = |a, b| (place(&vrm, a) + place(&vrm, b)) * 0.5;
            let eyes = place(&vrm, Bone::Head) + Vec3::Y * size * 0.15;
            let targets = [
                (Bone::Head, eyes, front),
                (Bone::RightLowerArm, halfway(Bone::RightLowerArm, Bone::RightHand), front),
                (Bone::LeftLowerLeg, halfway(Bone::LeftLowerLeg, Bone::LeftFoot), front),
                (Bone::LeftUpperArm, halfway(Bone::LeftUpperArm, Bone::LeftLowerArm), Vec3::Y),
            ];
            for (bone, target, side) in targets {
                let hit = body.hit(&vrm.nodes, target + side * size * 4.0, side * -7.0).unwrap();
                assert_eq!(hit.bone, Some(bone), "{name} x{scale}");
                assert!(hit.position.distance(target) < size * 0.5, "{name} x{scale}: {hit:?}, {target}");
                assert!(
                    (hit.distance + hit.position.dot(side) - (target.dot(side) + size * 4.0)).abs()
                        < 1e-3 * size.max(1.0)
                );
                assert!(hit.normal.dot(side) > 0.0 && hit.normal.is_normalized());
                assert!(vrm.nodes[hit.mesh].mesh.is_some());
            }
            let away = body.hit(&vrm.nodes, eyes + front * size * 4.0, front);
            assert_eq!((away, body.hit(&vrm.nodes, eyes + Vec3::Y * size * 3.0, Vec3::X)), (None, None));
        }
    }
}

#[test]
fn hair_counts_as_the_head_and_names_its_joint() {
    let Some((vrm, body)) = load(SAMPLE_B) else { return };
    let head = place(&vrm, Bone::Head);
    // All around the head, some rays meet a swinging strand.
    let hits = (0..200).filter_map(|i| {
        let side = Quat::from_rotation_y(i as f32 * 0.7) * Vec3::Z;
        let target = head + Vec3::Y * (0.2 - i as f32 * 0.001);
        body.hit(&vrm.nodes, target + side * 2.0, -side)
    });
    let strands = hits.filter(|h| vrm.springs.joints().iter().any(|j| j.node == h.node));
    let bones: Vec<_> = strands.map(|h| h.bone).collect();
    assert!(!bones.is_empty() && bones.contains(&Some(Bone::Head)), "{bones:?}");
}

#[test]
fn hidden_meshes_and_broken_rays_are_not_hit() {
    let Some((mut vrm, mut body)) = load(SAMPLE_A) else { return };
    let head = place(&vrm, Bone::Head) + Vec3::Y * 0.05;
    let ray = (head + Vec3::Z * 2.0, Vec3::NEG_Z);
    let first = body.hit(&vrm.nodes, ray.0, ray.1).unwrap();
    for node in 0..vrm.nodes.len() {
        body.set_visible(node, false);
    }
    assert_eq!(body.hit(&vrm.nodes, ray.0, ray.1), None);
    body.set_visible(first.mesh, true);
    assert_eq!(body.hit(&vrm.nodes, ray.0, ray.1), Some(first));
    for (origin, direction) in [(ray.0, Vec3::ZERO), (ray.0, Vec3::NAN), (Vec3::INFINITY, ray.1)] {
        assert_eq!(body.hit(&vrm.nodes, origin, direction), None);
    }
    vrm.nodes.placement.scale = 0.0;
    vrm.nodes.update_all();
    assert_eq!(body.hit(&vrm.nodes, ray.0, ray.1), None);
    vrm.nodes.placement.scale = f32::NAN;
    vrm.nodes.update_all();
    assert_eq!(body.hit(&vrm.nodes, ray.0, ray.1), None);
}
