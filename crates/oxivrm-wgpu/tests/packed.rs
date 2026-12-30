//! KTX2 images. `tools/packed-samples` made them with the official encoder, and the files named
//! `.rgba` with the official decoder.

use std::path::Path;

use oxivrm_wgpu::ImageJob;

const SAMPLES: [&str; 4] = ["small", "small-alpha", "fine", "fine-zstd"];
const JOB: ImageJob = ImageJob { image: 0, srgb: true, mipmaps: false, max_size: 4096, compress: None };

fn file(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/packed").join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
#[cfg(feature = "ktx2")]
fn ktx2_images_are_the_same_as_with_the_official_decoder() {
    for name in SAMPLES {
        let image = JOB.prepare(&file(&format!("{name}.ktx2"))).unwrap();
        assert_eq!((image.width, image.height, image.levels), (64, 48, 1), "{name}");
        assert!(image.data == file(&format!("{name}.rgba")), "{name} differs");
    }
}

#[test]
#[cfg(feature = "ktx2")]
fn damaged_ktx2_images_never_crash() {
    for name in SAMPLES {
        let bytes = file(&format!("{name}.ktx2"));
        let (mut random, mut failed) = (1u32, 0);
        for i in 0..400 {
            let mut damaged = bytes.clone();
            // Half of them in the head of the file, which says where everything is.
            let place = if i % 2 == 0 { 300 } else { bytes.len() };
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            damaged[12 + (random >> 8) as usize % (place - 12)] = (random >> 3) as u8;
            // Its size would only make this test slow.
            damaged[20..28].copy_from_slice(&bytes[20..28]);
            failed += usize::from(JOB.prepare(&damaged).is_err());
        }
        assert!(failed > 0, "{name}");
        for end in 0..bytes.len().min(600) {
            assert!(JOB.prepare(&bytes[..end]).is_err(), "{name}: {end}");
        }
        let mut huge = bytes;
        huge[20..28].fill(0xff);
        assert!(JOB.prepare(&huge).is_err(), "{name}");
    }
}

#[test]
#[cfg(not(feature = "ktx2"))]
fn ktx2_images_name_the_missing_feature() {
    let error = JOB.prepare(&file(&format!("{}.ktx2", SAMPLES[0]))).unwrap_err();
    assert!(error.contains("`ktx2`"), "{error}");
}
