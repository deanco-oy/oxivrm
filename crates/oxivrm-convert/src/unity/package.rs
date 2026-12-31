//! `.unitypackage` files: a compressed archive with a folder for each asset.

use std::collections::HashMap;

use crate::Error;

/// Larger ones would not fit into the memory of web pages.
const MAX_SIZE: usize = 3 << 30;
/// Small files only grow to more than this if they are made to do harm.
const SMALL: usize = 512 << 20;

/// A file of the project that was packed.
#[derive(Debug, Clone, Default)]
pub struct Asset {
    pub path: String,
    pub data: Vec<u8>,
    pub meta: String,
}

impl Asset {
    /// The end of the name, in lower case.
    pub fn kind(&self) -> String {
        let name = self.path.rsplit('/').next().unwrap_or_default();
        name.rsplit_once('.').map_or(String::new(), |(_, kind)| kind.to_lowercase())
    }

    /// The name without folder and kind.
    pub fn stem(&self) -> &str {
        let name = self.path.rsplit('/').next().unwrap_or_default();
        name.rsplit_once('.').map_or(name, |(stem, _)| stem)
    }
}

pub fn is_package(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1f, 0x8b])
}

fn bad(what: &str) -> Error {
    Error::Malformed("Unity package", what.to_owned())
}

/// The files of a package, by their id.
pub fn read(bytes: &[u8]) -> Result<HashMap<String, Asset>, Error> {
    let archive = unzip(bytes)?;
    let mut out: HashMap<String, Asset> = HashMap::new();
    let mut at = 0;
    // A name that did not fit into the next header.
    let mut long = None;
    while let Some(header) = archive.get(at..at + 512) {
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let size = number(&header[124..136]).ok_or_else(|| bad("it is not an archive of assets"))?;
        let start = at + 512;
        let end = start.checked_add(size).filter(|e| *e <= archive.len());
        let end = end.ok_or_else(|| bad("it is cut off"))?;
        let data = &archive[start..end];
        at = end.div_ceil(512) * 512;
        match header[156] {
            b'L' => long = Some(text(data)),
            b'x' => long = extended_name(data).or(long),
            b'0' | 0 => {
                let name = long.take().unwrap_or_else(|| text(&header[..100]));
                let mut parts = name.trim_start_matches("./").split('/');
                let (Some(id), Some(part), None) = (parts.next(), parts.next(), parts.next()) else {
                    continue;
                };
                let asset = out.entry(id.to_owned()).or_default();
                match part {
                    "asset" => asset.data = data.to_vec(),
                    "asset.meta" => asset.meta = String::from_utf8_lossy(data).into_owned(),
                    // Some versions write a second line that means nothing.
                    "pathname" => asset.path = text(data).lines().next().unwrap_or_default().to_owned(),
                    _ => {}
                }
            }
            _ => long = None,
        }
    }
    out.retain(|_, asset| !asset.path.is_empty());
    if out.is_empty() {
        return Err(bad("it has no assets"));
    }
    Ok(out)
}

fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// Sizes are written as octal text, large ones in bytes.
fn number(field: &[u8]) -> Option<usize> {
    if field[0] & 0x80 != 0 {
        return usize::try_from(u64::from_be_bytes(field[4..12].try_into().ok()?)).ok();
    }
    usize::from_str_radix(text(field).trim(), 8).ok()
}

/// The path in lines like `30 path=some/name`.
fn extended_name(data: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(data);
    text.lines().find_map(|l| Some(l.split_once(' ')?.1.strip_prefix("path=")?.to_owned()))
}

fn unzip(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let cut = || bad("it is cut off");
    let flags = *bytes.get(3).ok_or_else(cut)?;
    let mut at = 10;
    if flags & 4 != 0 {
        let size = bytes.get(at..at + 2).ok_or_else(cut)?;
        at += 2 + usize::from(u16::from_le_bytes([size[0], size[1]]));
    }
    for flag in [8, 16] {
        if flags & flag != 0 {
            let rest = bytes.get(at..).ok_or_else(cut)?;
            at += rest.iter().position(|b| *b == 0).ok_or_else(cut)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    let packed = bytes.get(at..).ok_or_else(cut)?;
    let limit = SMALL.saturating_add(packed.len().saturating_mul(16)).min(MAX_SIZE);
    miniz_oxide::inflate::decompress_to_vec_with_limit(packed, limit)
        .map_err(|_| bad("the compressed data is damaged"))
}
