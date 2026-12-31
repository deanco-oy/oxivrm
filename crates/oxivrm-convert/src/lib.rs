//! Turns animations made for other characters into VRM animations (`.vrma`),
//! which play on every VRM avatar.
//!
//! It reads FBX, BVH motion capture, glTF files with animations, and dance
//! motions in the VMD format. The format is recognized from the content.
//! Bones are found by their names and by how they hang together, so most rigs
//! need no setup.
//!
//! ```no_run
//! let motions = oxivrm_convert::convert(&std::fs::read("Walking.fbx")?)?;
//! let walk = motions[0].animation()?; // play it with an `oxivrm::Animator`
//! std::fs::write("walking.vrma", &motions[0].vrma)?; // or keep it for later
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Converting takes a moment, so apps can convert once and ship the `.vrma`,
//! which is also much smaller. Mind the terms of the animation you convert.
#![cfg_attr(
    feature = "avatars",
    doc = "\nAvatars in Unity packages become VRM avatars with [`UnityPackage`]. Mind their terms too."
)]

mod bvh;
mod fbx;
mod fbx_file;
mod gltf;
mod names;
mod retarget;
mod scene;
#[cfg(feature = "avatars")]
mod unity;
mod vmd;

use oxivrm::{Animation, Bone};
#[cfg(feature = "avatars")]
pub use unity::{AvatarOptions, ConvertedAvatar, PackedAvatar, UnityPackage};

/// Why a file could not be converted.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The content is not a format this crate knows.
    #[error("not an FBX, BVH, glTF or VMD file")]
    UnknownFormat,
    /// The file is of a known format, but broken.
    #[error("malformed {0} file: {1}")]
    Malformed(&'static str, String),
    /// The FBX file is from before 2011.
    #[error("FBX version {0} is too old; save it as FBX 7.4 (2014) or newer")]
    OldFbx(u32),
    /// The glTF file could not be read.
    #[error(transparent)]
    Gltf(#[from] oxivrm::Error),
    /// The file has no animation that moves the skeleton.
    #[error("the file has no animation of a skeleton")]
    NoAnimation,
    /// The Unity package has no avatar that could be read, for these reasons, if they are known.
    #[cfg(feature = "avatars")]
    #[error("the package has no avatar that can be read{}", reasons(.0))]
    NoAvatar(Vec<String>),
    /// Bones could not be recognized. Name them in [`Converter::bones`].
    #[error("could not find these bones: {}; the file has: {}", list(.missing), .names.join(", "))]
    UnknownSkeleton {
        /// The bones that are needed, but were not found.
        missing: Vec<Bone>,
        /// The names in the file.
        names: Vec<String>,
    },
}

fn list(bones: &[Bone]) -> String {
    bones.iter().map(|b| b.name()).collect::<Vec<_>>().join(", ")
}

#[cfg(feature = "avatars")]
fn reasons(notes: &[String]) -> String {
    notes.iter().map(|note| format!("; {note}")).collect()
}

/// Settings for a conversion.
#[derive(Debug, Clone, Default)]
pub struct Converter {
    /// Names of bones in the file, for rigs that are not recognized. They win
    /// over what is recognized.
    pub bones: Vec<(String, Bone)>,
    /// Take out the distance covered, so that a walk stays on the spot.
    pub in_place: bool,
}

/// A converted animation.
#[derive(Debug, Clone)]
pub struct Motion {
    /// The animation's name in the file. Some libraries give all of theirs the same one.
    pub name: String,
    /// Length in seconds.
    pub duration: f32,
    /// The content of a `.vrma` file.
    pub vrma: Vec<u8>,
    /// Things that may make the result look different from the original.
    pub warnings: Vec<String>,
}

impl Motion {
    /// Loads the animation, to play it with an [`oxivrm::Animator`].
    pub fn animation(&self) -> Result<Animation, oxivrm::Error> {
        Animation::from_slice(&self.vrma)
    }
}

/// Converts every animation in a file, with the default settings.
pub fn convert(bytes: &[u8]) -> Result<Vec<Motion>, Error> {
    Converter::default().convert(bytes)
}

impl Converter {
    /// Converts every animation in a file.
    pub fn convert(&self, bytes: &[u8]) -> Result<Vec<Motion>, Error> {
        let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes).trim_ascii_start();
        let scene = if bytes.starts_with(b"glTF") || text.starts_with(b"{") {
            gltf::read(bytes)?
        } else if text.len() >= 9 && text[..9].eq_ignore_ascii_case(b"HIERARCHY") {
            bvh::read(text)?
        } else if vmd::is_vmd(bytes) {
            vmd::read(bytes)?
        } else if fbx_file::is_fbx(bytes) {
            fbx::read(bytes)?
        } else {
            return Err(Error::UnknownFormat);
        };
        retarget::convert(scene, self)
    }
}
