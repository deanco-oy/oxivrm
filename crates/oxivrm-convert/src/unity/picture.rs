//! Pictures: PNG and JPEG stay as they are, others become PNG.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::project::{Project, Reference, float};

/// Pixels along one side. The editor has the same limit.
const MAX_SIDE: usize = 16384;
/// Pixels of all pictures of an avatar that are written anew: 16 with 4096 on each side.
const MAX_PIXELS: usize = 1 << 28;

pub struct Pictures<'a> {
    project: &'a Project,
    known: HashMap<String, Option<usize>>,
    /// How many more pixels may be written.
    left: usize,
    /// Name, type and content of each picture.
    pub images: Vec<(String, &'static str, Vec<u8>)>,
    pub samplers: Vec<Value>,
}

impl<'a> Pictures<'a> {
    pub fn new(project: &'a Project) -> Self {
        Self { project, known: HashMap::new(), left: MAX_PIXELS, images: Vec::new(), samplers: Vec::new() }
    }

    /// The number of the texture for an asset. Each has a picture and a sampler of its own.
    pub fn texture(&mut self, at: &Reference) -> Option<usize> {
        if let Some(known) = self.known.get(&at.file) {
            return *known;
        }
        let number = self.load(&at.file);
        self.known.insert(at.file.clone(), number);
        number
    }

    /// The picture with a file name, for materials that know no more.
    pub fn named(&mut self, name: &str) -> Option<usize> {
        let mut found: Vec<_> = self
            .project
            .assets
            .iter()
            .filter(|(_, a)| a.path.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case(name)))
            .map(|(id, a)| (&a.path, id))
            .collect();
        found.sort();
        let file = (*found.first()?.1).clone();
        self.texture(&Reference { file, id: 1 })
    }

    fn load(&mut self, file: &str) -> Option<usize> {
        let Some(asset) = self.project.assets.get(file) else {
            // Those of the editor and of shaders are not part of packages.
            self.project.note("some pictures are not in the package, such as those that belong to shaders");
            return None;
        };
        let bytes = &asset.data;
        let (kind, content) = if bytes.starts_with(b"\x89PNG") {
            ("image/png", bytes.clone())
        } else if bytes.starts_with(&[0xff, 0xd8]) {
            ("image/jpeg", bytes.clone())
        } else {
            let pixels = match &*asset.kind() {
                "psd" | "psb" => layered(bytes, self.left),
                "tga" => targa(bytes, self.left),
                _ => None,
            };
            let Some((width, height, pixels)) = pixels else {
                self.project.note(format!("{} is of a kind that can't be read", asset.path));
                return None;
            };
            self.left -= width * height;
            ("image/png", png(width, height, &pixels))
        };
        let meta = self.project.meta(file);
        let settings = &meta["textureSettings"];
        let wrap = |new: &str, old: &str| {
            let value = settings.get(new).or(settings.get(old)).unwrap_or(&Value::Null);
            match float(value, 0.0) as i64 {
                1 => 33071,
                2 | 3 => 33648,
                _ => 10497,
            }
        };
        let sharp = float(&settings["filterMode"], 1.0) == 0.0;
        self.samplers.push(json!({
            "wrapS": wrap("wrapU", "wrapMode"), "wrapT": wrap("wrapV", "wrapMode"),
            "magFilter": if sharp { 9728 } else { 9729 }, "minFilter": if sharp { 9984 } else { 9987 },
        }));
        self.images.push((asset.stem().to_owned(), kind, content));
        Some(self.images.len() - 1)
    }
}

type Pixels = (usize, usize, Vec<u8>);

/// The number of pixels, if there are no more than `most`.
fn sides(width: usize, height: usize, most: usize) -> Option<usize> {
    let fits = (1..=MAX_SIDE).contains(&width) && (1..=MAX_SIDE).contains(&height);
    fits.then(|| width * height).filter(|count| *count <= most)
}

/// TGA pictures, 24 or 32 bits or gray, plain or packed.
fn targa(bytes: &[u8], most: usize) -> Option<Pixels> {
    let header = bytes.get(..18)?;
    let short = |i: usize| usize::from(u16::from_le_bytes([header[i], header[i + 1]]));
    let (width, height, size) = (short(12), short(14), usize::from(header[16]) / 8);
    let count = sides(width, height, most)?;
    let (packed, colors) = match header[2] {
        2 => (false, 3..=4),
        3 => (false, 1..=1),
        10 => (true, 3..=4),
        11 => (true, 1..=1),
        _ => return None,
    };
    if !colors.contains(&size) {
        return None;
    }
    let mut data =
        bytes.get(18 + usize::from(header[0]) + short(5) * usize::from(header[7]).div_ceil(8)..)?;
    let mut raw = Vec::new();
    if packed {
        while raw.len() < count * size {
            let (head, rest) = data.split_first()?;
            let run = usize::from(head & 0x7f) + 1;
            let length = if head & 0x80 != 0 { size } else { run * size };
            let part = rest.get(..length)?;
            (0..if head & 0x80 != 0 { run } else { 1 }).for_each(|_| raw.extend_from_slice(part));
            data = &rest[length..];
        }
    } else {
        raw.extend_from_slice(data.get(..count * size)?);
    }
    let mut out = vec![255; count * 4];
    // Rows go from the bottom to the top, unless a flag says otherwise.
    let down = header[17] & 0x20 != 0;
    for (i, pixel) in raw.chunks_exact(size).take(count).enumerate() {
        let (x, y) = (i % width, i / width);
        let to = (if down { y } else { height - 1 - y } * width + x) * 4;
        match *pixel {
            [v] => out[to..to + 3].fill(v),
            [b, g, r] => out[to..to + 3].copy_from_slice(&[r, g, b]),
            [b, g, r, a] => out[to..to + 4].copy_from_slice(&[r, g, b, a]),
            _ => {}
        }
    }
    Some((width, height, out))
}

/// The finished picture that PSD files keep besides their layers.
fn layered(bytes: &[u8], most: usize) -> Option<Pixels> {
    let long = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
    let short = |at: usize| Some(usize::from(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?)));
    if !bytes.starts_with(b"8BPS") {
        return None;
    }
    let large = short(4)? == 2;
    let (channels, height, width) = (short(12)?, long(14)?, long(18)?);
    let count = sides(width, height, most)?;
    // Only 8 bits per color, and red, green and blue.
    if short(22)? != 8 || short(24)? != 3 || !(3..=56).contains(&channels) {
        return None;
    }
    let mut at = 26_usize;
    let long = |at: usize| if at > bytes.len() { None } else { long(at) };
    at = at.checked_add(long(at)?)?.checked_add(4)?;
    at = at.checked_add(long(at)?)?.checked_add(4)?;
    // Large files have twice the bytes for this. No file fills the first half.
    if large && long(at)? != 0 {
        return None;
    }
    at += if large { 4 } else { 0 };
    at = at.checked_add(long(at)?)?.checked_add(4)?;
    if at > bytes.len() {
        return None;
    }
    let packed = short(at)?;
    at += 2;
    let used = channels.min(4);
    let mut out = vec![255; count * 4];
    if packed == 0 {
        for channel in 0..used {
            let plane = bytes.get(at + channel * count..)?.get(..count)?;
            plane.iter().enumerate().for_each(|(i, v)| out[i * 4 + channel] = *v);
        }
        return Some((width, height, out));
    }
    if packed != 1 {
        return None;
    }
    let size = if large { 4 } else { 2 };
    let mut start = at + channels * height * size;
    for row in 0..used * height {
        let entry = at + row * size;
        let length = if large { long(entry)? } else { short(entry)? };
        let mut data = bytes.get(start..start.checked_add(length)?)?;
        start += length;
        let (channel, mut to) = (row / height, (row % height) * width);
        let end = to + width;
        while let Some((head, rest)) = data.split_first() {
            let head = *head as i8;
            let (run, length) = match head {
                0.. => (1, head as usize + 1),
                -128 => (0, 0),
                _ => (1 - head as isize, 1),
            };
            let part = rest.get(..length)?;
            for v in (0..run).flat_map(|_| part) {
                if to < end {
                    out[to * 4 + channel] = *v;
                    to += 1;
                }
            }
            data = &rest[length..];
        }
    }
    Some((width, height, out))
}

/// Writes a PNG file from pixels with 4 bytes each.
pub fn png(width: usize, height: usize, pixels: &[u8]) -> Vec<u8> {
    let mut table = [0u32; 256];
    for (i, entry) in table.iter_mut().enumerate() {
        *entry = (0..8).fold(i as u32, |c, _| if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 });
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |name: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(name);
        out.extend(data);
        let sum = name.iter().chain(data).fold(u32::MAX, |c, b| table[usize::from(c as u8 ^ b)] ^ (c >> 8));
        out.extend((!sum).to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend((width as u32).to_be_bytes());
    header.extend((height as u32).to_be_bytes());
    header.extend([8, 6, 0, 0, 0]);
    chunk(b"IHDR", &header);
    // Each row stores the difference to the one above, which packs well.
    let mut rows = Vec::with_capacity((width * 4 + 1) * height);
    let mut above = vec![0; width * 4];
    for row in pixels.chunks_exact(width * 4) {
        rows.push(2);
        rows.extend(row.iter().zip(&above).map(|(v, a)| v.wrapping_sub(*a)));
        above.copy_from_slice(row);
    }
    chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&rows, 6));
    chunk(b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_pictures_are_read() {
        // Two pixels above each other, blue and half see-through red, from the bottom up.
        let mut tga = vec![0; 18];
        (tga[2], tga[12], tga[14], tga[16]) = (2, 1, 2, 32);
        tga.extend([255, 0, 0, 255, 0, 0, 255, 128]);
        let expected = (1, 2, vec![255, 0, 0, 128, 0, 0, 255, 255]);
        assert_eq!(targa(&tga, 2), Some(expected.clone()));
        // The same, packed: one run of a single pixel each.
        (tga[2], tga[17]) = (10, 0x20);
        tga.truncate(18);
        tga.extend([0x80, 0, 0, 255, 128, 0x00, 255, 0, 0, 255]);
        assert_eq!(targa(&tga, 2), Some(expected.clone()));
        assert_eq!(targa(&tga[..24], 2), None);

        let mut psd = b"8BPS\0\x01\0\0\0\0\0\0\0\x04\0\0\0\x02\0\0\0\x01\0\x08\0\x03".to_vec();
        psd.extend([0; 12]);
        let mut plain = psd.clone();
        plain.extend([0, 0, 255, 0, 0, 0, 0, 255, 128, 255]);
        assert_eq!(layered(&plain, 2), Some(expected.clone()));
        psd.extend([0, 1]);
        psd.extend([0, 2].repeat(8));
        for v in [255, 0, 0, 0, 0, 255, 128, 255] {
            psd.extend([0, v]);
        }
        assert_eq!(layered(&psd, 2), Some(expected));
    }
}
