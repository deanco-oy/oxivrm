//! Avatars and animations as Bevy assets.

use std::sync::{Arc, Mutex};

use bevy::{
    asset::{Asset, AssetLoader, LoadContext, io::Reader},
    reflect::TypePath,
};
use oxivrm::{Animation, Gltf};

/// A `.vrm` file. Everything big in it goes to the GPU, and stays there as long as something has
/// a handle to this asset.
#[derive(Asset, TypePath)]
pub struct AvatarFile {
    /// The avatar in its rest pose. Every [`Avatar`](crate::Avatar) starts as a copy of it.
    pub vrm: oxivrm::Vrm,
    /// Until it is on the GPU.
    pub(crate) gltf: Mutex<Option<Gltf>>,
}

/// An animation file, for any avatar: `.vrma`, and with the feature `convert` also `.fbx`, `.bvh`
/// and `.vmd`.
#[derive(Asset, TypePath)]
pub struct MotionFile {
    /// There is always at least one. Play them with an [`Animator`](crate::Animator), or let
    /// [`Motion`](crate::Motion) repeat the first one.
    pub animations: Vec<Arc<Animation>>,
}

/// Why a file could not be loaded.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FileError {
    /// The file could not be read.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The content is broken, or not an avatar or an animation.
    #[error(transparent)]
    Content(#[from] oxivrm::Error),
    /// The animation could not be converted.
    #[cfg(feature = "convert")]
    #[error(transparent)]
    Convert(#[from] oxivrm_convert::Error),
}

#[derive(Default, TypePath)]
pub(crate) struct AvatarLoader;

impl AssetLoader for AvatarLoader {
    type Asset = AvatarFile;
    type Settings = ();
    type Error = FileError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> Result<AvatarFile, FileError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let gltf = Gltf::from_vec(bytes)?;
        Ok(AvatarFile { vrm: oxivrm::Vrm::from_gltf(&gltf)?, gltf: Mutex::new(Some(gltf)) })
    }

    fn extensions(&self) -> &[&str] {
        &["vrm"]
    }
}

#[derive(Default, TypePath)]
pub(crate) struct MotionLoader;

impl AssetLoader for MotionLoader {
    type Asset = MotionFile;
    type Settings = ();
    type Error = FileError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        context: &mut LoadContext<'_>,
    ) -> Result<MotionFile, FileError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(MotionFile { animations: read_motions(&bytes, &context.path().to_string())? })
    }

    fn extensions(&self) -> &[&str] {
        if cfg!(feature = "convert") { &["vrma", "fbx", "bvh", "vmd"] } else { &["vrma"] }
    }
}

#[cfg_attr(not(feature = "convert"), allow(unused_variables))]
fn read_motions(bytes: &[u8], name: &str) -> Result<Vec<Arc<Animation>>, FileError> {
    let vrma = Animation::from_slice(bytes);
    #[cfg(feature = "convert")]
    if vrma.is_err() && !name.ends_with(".vrma") {
        let motions = oxivrm_convert::convert(bytes)?;
        for warning in motions.iter().flat_map(|m| &m.warnings) {
            bevy::log::warn!("{name}: {warning}");
        }
        return Ok(motions.iter().map(|m| m.animation().map(Arc::new)).collect::<Result<_, _>>()?);
    }
    Ok(vec![Arc::new(vrma?)])
}
