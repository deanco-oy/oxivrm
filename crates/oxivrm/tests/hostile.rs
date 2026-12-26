//! Files that are made to do harm: small, but with enough work or memory in them to stop a program.
//! A test that takes minutes or runs out of memory has failed.

use oxivrm::{Animation, Body, Error, Gltf, Prop, Vrm};
use serde_json::{Value, json};

fn glb(json: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json = json.to_string().into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut glb = b"glTF".to_vec();
    glb.extend(2u32.to_le_bytes());
    glb.extend((28 + json.len() as u32 + bin.len() as u32).to_le_bytes());
    for (kind, chunk) in [(b"JSON", &json[..]), (b"BIN\0", bin)] {
        glb.extend((chunk.len() as u32).to_le_bytes());
        glb.extend(kind);
        glb.extend(chunk);
    }
    glb
}

/// An avatar whose hips are node 0. The nodes come after it.
fn avatar(more: Vec<Value>, children: Vec<usize>) -> Value {
    let mut nodes = vec![json!({ "children": children })];
    nodes.extend(more);
    json!({
        "asset": { "version": "2.0" },
        "nodes": nodes,
        "extensions": { "VRMC_vrm": { "specVersion": "1.0",
            "humanoid": { "humanBones": { "hips": { "node": 0 } } } } },
    })
}

/// Views and accessors of keys at 60 a second: the times, then rotations.
fn keys(file: &mut Value, count: usize) -> Vec<u8> {
    let times = (0..count).flat_map(|i| (i as f32 / 60.0).to_le_bytes());
    let turns = (0..count).flat_map(|_| [0.0f32, 0.0, 0.0, 1.0]).flat_map(f32::to_le_bytes);
    file["buffers"] = json!([{ "byteLength": count * 20 }]);
    file["bufferViews"] = json!([{ "buffer": 0, "byteLength": count * 4 },
        { "buffer": 0, "byteOffset": count * 4, "byteLength": count * 16 }]);
    file["accessors"] = json!([
        { "bufferView": 0, "componentType": 5126, "type": "SCALAR", "count": count },
        { "bufferView": 1, "componentType": 5126, "type": "VEC4", "count": count }]);
    times.chain(turns).collect()
}

#[test]
fn a_very_long_chain_of_nodes_loads() {
    const LENGTH: usize = 200_000;
    let mut nodes: Vec<Value> = (0..LENGTH).map(|i| json!({ "children": [i + 2] })).collect();
    // The last one closes a loop, which is cut.
    nodes[LENGTH - 1] = json!({ "children": [1] });
    let file = avatar(nodes, vec![1]);
    let mut vrm = Vrm::from_slice(&glb(&file, &[])).unwrap();
    vrm.update(0.1);
    assert!(vrm.nodes.is_ancestor(0, LENGTH) && vrm.nodes.is_ancestor(7, 7));
    assert!(!vrm.nodes.is_ancestor(LENGTH, 0));
    assert_eq!(vrm.nodes[1].parent(), Some(0));
    Body::new(&Gltf::from_slice(&glb(&file, &[])).unwrap(), &vrm);
}

#[test]
fn channels_that_share_their_keys_do_not_fill_the_memory() {
    const NODES: usize = 3000;
    let channel = |node: usize| json!({ "sampler": 0, "target": { "node": node, "path": "rotation" } });
    let mut file = json!({ "asset": { "version": "2.0" }, "nodes": vec![json!({}); NODES],
        "extensions": { "VRMC_vrm_animation": { "specVersion": "1.0",
            "humanoid": { "humanBones": { "hips": { "node": 0 } } } } } });
    let bin = keys(&mut file, 100_000);
    let mut with = |channels: Vec<Value>| {
        file["animations"] = json!([{ "samplers": [{ "input": 0, "output": 1 }], "channels": channels }]);
        glb(&file, &bin)
    };
    let shared = Animation::from_slice(&with(vec![channel(0); NODES]));
    assert!(matches!(shared, Err(Error::Malformed(_))), "{shared:?}");
    // Sharing them a few times is fine.
    assert!(Animation::from_slice(&with(vec![channel(0); 3])).is_ok());
    // A room without its animation is better than none.
    let room = Gltf::from_slice(&with((0..NODES).map(channel).collect())).unwrap();
    assert!(!Prop::from_gltf(&room).unwrap().warnings.is_empty());
}

#[test]
fn a_mesh_that_repeats_does_not_fill_the_memory() {
    const VERTICES: usize = 300_000;
    let bin: Vec<u8> = (0..VERTICES * 3).flat_map(|i| (i as f32 * 1e-6).to_le_bytes()).collect();
    let mut file = avatar(vec![json!({ "mesh": 0 }); 1000], vec![]);
    file["buffers"] = json!([{ "byteLength": bin.len() }]);
    file["bufferViews"] = json!([{ "buffer": 0, "byteLength": bin.len() }]);
    file["accessors"] =
        json!([{ "bufferView": 0, "componentType": 5126, "type": "VEC3", "count": VERTICES }]);
    file["meshes"] = json!([{ "primitives": [{ "attributes": { "POSITION": 0 } }] }]);
    let gltf = Gltf::from_slice(&glb(&file, &bin)).unwrap();
    Body::new(&gltf, &Vrm::from_gltf(&gltf).unwrap());
}

#[test]
fn joints_do_not_look_at_endless_colliders() {
    let mut nodes = Vec::new();
    for i in 0..3000 {
        nodes.push(json!({ "translation": [0.0, -0.1, 0.0], "children": [2 * i + 2] }));
        nodes.push(json!({ "translation": [0.0, -0.1, 0.0] }));
    }
    let mut file = avatar(nodes, (0..3000).map(|i| 2 * i + 1).collect());
    let shape = json!({ "sphere": { "offset": [0.0, 0.0, 0.0], "radius": 0.1 } });
    file["extensions"]["VRMC_springBone"] = json!({ "specVersion": "1.0",
        "colliders": vec![json!({ "node": 0, "shape": shape }); 3000],
        "colliderGroups": [{ "colliders": (0..3000).collect::<Vec<_>>() }],
        "springs": (0..3000).map(|i| json!({ "colliderGroups": [0],
            "joints": [{ "node": 2 * i + 1 }, { "node": 2 * i + 2 }] })).collect::<Vec<_>>() });
    let mut vrm = Vrm::from_slice(&glb(&file, &[])).unwrap();
    assert_eq!(vrm.warnings.iter().filter(|w| w.contains("too many colliders")).count(), 1);
    vrm.update(0.1);
}
