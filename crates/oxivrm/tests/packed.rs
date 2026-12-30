//! Files packed with Draco and meshopt. `tools/packed-samples` made them with the official encoders,
//! and the files named `.plain.glb` with the official decoders.

use std::path::Path;

use oxivrm::{Gltf, Prop};

fn file(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/packed").join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The packed file and the plain one.
fn pair(name: &str) -> (Gltf, Gltf) {
    let packed = Gltf::from_vec(file(&format!("{name}.glb"))).unwrap();
    let plain = Gltf::from_vec(file(&format!("{name}.plain.glb"))).unwrap();
    (packed, plain)
}

/// The accessors of the mesh in both, with a name for each.
fn parts(packed: &Gltf, plain: &Gltf) -> Vec<(String, usize, usize)> {
    let [a, b] = [packed, plain].map(|gltf| &gltf.json.meshes[0].primitives[0]);
    let mut parts = vec![("indices".to_owned(), a.indices.unwrap(), b.indices.unwrap())];
    parts.extend(a.attributes.iter().map(|(name, accessor)| (name.clone(), *accessor, b.attributes[name])));
    for (a, b) in a.targets.iter().zip(&b.targets) {
        parts.push(("target".into(), a["POSITION"], b["POSITION"]));
    }
    parts
}

fn assert_same(name: &str, packed: &Gltf, plain: &Gltf) {
    let parts = parts(packed, plain);
    assert!(parts.len() >= 7, "{name}: {parts:?}");
    for (part, a, b) in parts {
        let (a, b) = match part.as_str() {
            "indices" => (
                packed.read_u32(a).unwrap().into_iter().map(|i| i as f32).collect(),
                plain.read_u32(b).unwrap().into_iter().map(|i| i as f32).collect(),
            ),
            _ => (packed.read_f32(a).unwrap(), plain.read_f32(b).unwrap()),
        };
        assert!(!b.is_empty() && b.iter().any(|v| *v != 0.0), "{name} {part}: nothing to compare");
        assert!(a == b, "{name}: {part} differs");
    }
}

const DRACO: [&str; 3] = ["draco", "draco-small", "draco-in-order"];
const MESHOPT: [&str; 2] = ["meshopt", "meshopt-old"];

/// The samples that this build can read.
fn readable() -> impl Iterator<Item = &'static str> {
    let draco = DRACO.into_iter().filter(|_| cfg!(feature = "draco"));
    draco.chain(MESHOPT.into_iter().filter(|_| cfg!(feature = "meshopt")))
}

#[test]
fn packed_meshes_are_the_same_as_with_the_official_decoder() {
    for name in readable() {
        let (packed, plain) = pair(name);
        assert_same(name, &packed, &plain);
        let prop = Prop::from_gltf(&packed).unwrap();
        assert!(prop.warnings.is_empty(), "{name}: {:?}", prop.warnings);
    }
}

#[test]
#[cfg(feature = "meshopt")]
fn every_filter_and_mode_of_meshopt_gives_the_same_bytes() {
    for name in MESHOPT {
        let (packed, plain) = pair(name);
        let count = plain.json.buffer_views.len();
        assert!(count >= 14, "{name}: {count}");
        for view in 0..count {
            let (a, b) = (packed.buffer_view(view).unwrap(), plain.buffer_view(view).unwrap());
            assert!(a == b, "{name}: buffer view {view} differs");
        }
    }
}

#[test]
fn files_that_stay_elsewhere_can_be_packed_too() {
    for name in readable() {
        let bytes = file(&format!("{name}.glb"));
        let read = {
            let bytes = bytes.clone();
            move |at: usize, part: &mut [u8]| part.copy_from_slice(&bytes[at..at + part.len()])
        };
        let packed = Gltf::from_parts(bytes.len(), read).unwrap();
        assert_same(name, &packed, &Gltf::from_vec(file(&format!("{name}.plain.glb"))).unwrap());
    }
}

#[test]
#[cfg(any(feature = "draco", feature = "meshopt"))]
fn a_file_can_be_unpacked_for_programs_that_cannot_do_it() {
    for name in readable() {
        let unpacked = oxivrm::unpack(&file(&format!("{name}.glb"))).unwrap();
        let text = String::from_utf8_lossy(&unpacked);
        assert!(!text.contains("compression"), "{name}: {}", &text[..2000]);
        assert_same(
            name,
            &Gltf::from_vec(unpacked).unwrap(),
            &Gltf::from_vec(file(&format!("{name}.plain.glb"))).unwrap(),
        );
    }
}

#[test]
fn files_that_this_build_cannot_unpack_name_the_feature() {
    for (names, feature, is_on) in
        [(&DRACO[..], "draco", cfg!(feature = "draco")), (&MESHOPT[..], "meshopt", cfg!(feature = "meshopt"))]
    {
        for name in names.iter().filter(|_| !is_on) {
            let gltf = Gltf::from_vec(file(&format!("{name}.glb"))).unwrap();
            let error = Prop::from_gltf(&gltf).unwrap_err().to_string();
            assert!(error.contains(&format!("`{feature}`")), "{error}");
        }
    }
}

#[test]
fn damaged_packed_files_are_reported_and_never_crash() {
    for name in readable() {
        let bytes = file(&format!("{name}.glb"));
        let binary = 20 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize + 8;
        let mut reported = 0;
        let mut random = 1u32;
        for _ in 0..300 {
            let mut damaged = bytes.clone();
            for _ in 0..3 {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = binary + (random >> 8) as usize % (bytes.len() - binary);
                damaged[at] = (random >> 3) as u8;
            }
            #[cfg(any(feature = "draco", feature = "meshopt"))]
            let passed_on = oxivrm::unpack(&damaged);
            let gltf = Gltf::from_vec(damaged).unwrap();
            #[cfg(any(feature = "draco", feature = "meshopt"))]
            assert_eq!(passed_on.is_err(), !gltf.warnings.is_empty(), "{name}: {:?}", gltf.warnings);
            reported += usize::from(!gltf.warnings.is_empty());
            for accessor in 0..gltf.json.accessors.len() {
                let _ = gltf.read_f32(accessor);
            }
        }
        assert!(reported > 5, "{name}: {reported}");
        // Every length up to the end.
        for end in (binary..bytes.len()).step_by(397) {
            let gltf = Gltf::from_vec(bytes[..end].to_vec()).unwrap();
            assert!(!gltf.warnings.is_empty(), "{name}");
        }
    }
}

#[test]
fn a_small_file_cannot_fill_all_memory() {
    // Meshopt needs almost nothing for equal numbers, and the file says how many there are.
    let count = u32::MAX as usize;
    let mut data = vec![0xa1];
    data.resize(4096, 0xaa);
    let json = serde_json::json!({
        "buffers": [{"uri": data_uri(&data)}, {}],
        "bufferViews": [{"buffer": 1, "byteLength": count * 4, "extensions": {"KHR_meshopt_compression":
            {"buffer": 0, "byteLength": data.len(), "byteStride": 4, "count": count, "mode": "ATTRIBUTES"}}}],
    });
    let gltf = Gltf::from_slice(json.to_string().as_bytes()).unwrap();
    assert!(gltf.binary_size() < 1 << 24);
    assert_eq!(gltf.warnings.is_empty(), !cfg!(feature = "meshopt"), "{:?}", gltf.warnings);
}

fn data_uri(bytes: &[u8]) -> String {
    use base64::Engine;
    let text = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:application/octet-stream;base64,{text}")
}
