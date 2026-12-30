//! KTX2 images, which hold pictures as Basis Universal packs them. They become ordinary pixels first,
//! so that everything else works with them as with any other image.

/// How each file begins.
const START: [u8; 12] = *b"\xABKTX 20\xBB\r\n\x1A\n";

/// The size of a picture, if the file is of this kind.
pub(crate) fn size(file: &[u8]) -> Option<(u32, u32)> {
    let size = file.strip_prefix(&START)?.get(8..16)?;
    let number = |at: usize| Some(u32::from_le_bytes(size.get(at..at + 4)?.try_into().ok()?));
    Some((number(0)?, number(4)?))
}

/// Reads the largest version of the picture as red, green, blue and alpha.
#[cfg(feature = "ktx2")]
pub(crate) fn decode(file: &[u8]) -> Result<Vec<u8>, String> {
    let problem = |error| format!("the KTX2 image is damaged or of another kind: {error:?}");
    let picture = basisu::Transcoder::new(file).map_err(problem)?;
    picture.transcode(0, basisu::TargetFormat::Rgba32, basisu::DecodeFlags::NONE).map_err(problem)
}

#[cfg(not(feature = "ktx2"))]
pub(crate) fn decode(_: &[u8]) -> Result<Vec<u8>, String> {
    Err("KTX2 images need the feature `ktx2` of oxivrm-wgpu".into())
}
