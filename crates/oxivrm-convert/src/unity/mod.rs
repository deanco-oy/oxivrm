//! Avatars in packages of the Unity editor.

mod build;
mod face;
mod id;
mod look;
mod model;
mod package;
mod picture;
mod project;
mod rig;
mod swing;
mod yaml;

use std::collections::HashSet;

use project::{Project, SCRIPT, SKINNED, reference};
use rig::Tree;

use crate::Error;

/// A `.unitypackage` file with avatars in it.
///
/// ```no_run
/// let package = oxivrm_convert::UnityPackage::open(&std::fs::read("avatar.unitypackage")?)?;
/// for avatar in package.avatars() {
///     println!("{} in {}", avatar.name, avatar.path);
/// }
/// let avatar = package.convert(0, &Default::default())?;
/// std::fs::write("avatar.vrm", &avatar.vrm)?; // or give it to `oxivrm::Gltf::from_vec`
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// Everything happens in memory, so an app can also show the avatar without saving a file.
pub struct UnityPackage {
    project: Project,
    avatars: Vec<Found>,
    papers: Vec<String>,
}

struct Found {
    /// The file that it is in.
    file: String,
    /// Its Transform there.
    top: i64,
    info: PackedAvatar,
}

/// An avatar in a [`UnityPackage`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PackedAvatar {
    /// Its name.
    pub name: String,
    /// The prefab, scene or model it is in.
    pub path: String,
}

/// What to write into a converted avatar.
#[derive(Debug, Clone, Default)]
pub struct AvatarOptions {
    /// The avatar's name. `None` keeps the one it has.
    pub name: Option<String>,
    /// Who made it. Packages don't say it in a way that programs can read.
    pub authors: Vec<String>,
    /// Keep the shapes of meshes that no expression uses. They make files much larger, and VRM
    /// programs do nothing with them.
    pub all_shapes: bool,
}

/// An avatar that was converted to VRM 1.0.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ConvertedAvatar {
    /// The avatar's name.
    pub name: String,
    /// The content of a `.vrm` file.
    ///
    /// It allows nothing but the use by its author, as a program can't tell more. What is really
    /// allowed is in the terms of the avatar.
    pub vrm: Vec<u8>,
    /// What looks different from the original, and where the terms are.
    pub notes: Vec<String>,
}

impl UnityPackage {
    /// Whether a file may be one.
    pub fn is_package(bytes: &[u8]) -> bool {
        package::is_package(bytes)
    }

    /// Reads a package and finds the avatars in it.
    pub fn open(bytes: &[u8]) -> Result<Self, Error> {
        let project = Project::new(package::read(bytes)?);
        let avatars = find(&project);
        let words = ["license", "licence", "terms", "readme", "規約", "利用", "ライセンス"];
        let is_paper = |path: &str| {
            let name = path.rsplit('/').next().unwrap_or_default().to_lowercase();
            let kinds = [".txt", ".md", ".pdf", ".rtf", ".html", ".url"];
            words.iter().any(|w| name.contains(w)) && kinds.iter().any(|k| name.ends_with(k))
        };
        let mut papers: Vec<String> =
            project.assets.values().filter(|a| is_paper(&a.path)).map(|a| a.path.clone()).collect();
        papers.sort();
        if avatars.is_empty() {
            return Err(Error::NoAvatar(project.notes.take()));
        }
        Ok(Self { project, avatars, papers })
    }

    /// The avatars, the most likely one first.
    pub fn avatars(&self) -> impl ExactSizeIterator<Item = &PackedAvatar> {
        self.avatars.iter().map(|a| &a.info)
    }

    /// Converts one of [`UnityPackage::avatars`], by its place there.
    pub fn convert(&self, avatar: usize, options: &AvatarOptions) -> Result<ConvertedAvatar, Error> {
        let found = self.avatars.get(avatar).ok_or_else(|| Error::NoAvatar(Vec::new()))?;
        self.project.notes.borrow_mut().clear();
        self.project.note_missing();
        let mut out = build::avatar(&self.project, &found.file, found.top, &found.info.name, options)?;
        for paper in &self.papers {
            out.notes.push(format!("{paper} may have the terms of use"));
        }
        Ok(out)
    }
}

/// Avatars in one scene. More only appear in files made to do harm.
const MAX_AVATARS: usize = 256;

/// The settings that the main script of an avatar has.
const DESCRIPTOR: [&str; 2] = ["ViewPosition", "VisemeBlendShapes"];

fn find(project: &Project) -> Vec<Found> {
    let mut files: Vec<(&String, String)> = project
        .assets
        .iter()
        .map(|(id, a)| (id, a.kind()))
        .filter(|(_, kind)| ["prefab", "unity", "fbx"].contains(&&**kind))
        .collect();
    files.sort_by_key(|(id, _)| &project.assets[*id].path);
    let mut found: Vec<(u32, Found)> = Vec::new();
    // Models without a prefab are only worth a look if nothing else is there.
    for models in [false, true] {
        if models && !found.is_empty() {
            break;
        }
        for (file, kind) in files.iter().filter(|(_, kind)| (kind == "fbx") == models) {
            let objects = project.objects(file);
            if !objects.values().any(|o| o.class == SKINNED) {
                continue;
            }
            let tree = Tree::new(&objects);
            let owners: Vec<i64> = objects
                .values()
                .filter(|o| o.class == SCRIPT && DESCRIPTOR.iter().all(|k| o.value.get(k).is_some()))
                .filter_map(|o| project::local(&o.value["m_GameObject"]))
                .collect();
            let set_up = !owners.is_empty();
            let tops: Vec<i64> = match set_up {
                true => {
                    let mut seen = HashSet::new();
                    let tops = owners.iter().filter_map(|o| tree.transform(*o));
                    tops.filter(|top| seen.insert(*top)).take(MAX_AVATARS).collect()
                }
                false => tree.tops.clone(),
            };
            let path = &project.assets[*file].path;
            for top in tops {
                let rig = rig::Rig::new(project, &objects, &tree, top);
                let meshes: HashSet<_> =
                    rig.parts(SKINNED).filter_map(|(_, v)| reference(&v["m_Mesh"])).collect();
                if meshes.is_empty() || build::missing(&rig.bones).is_some() {
                    continue;
                }
                let lower = path.to_lowercase();
                let light = ["quest", "mobile", "android"].iter().any(|w| lower.contains(w));
                let rank = u32::from(!set_up) * 4 + u32::from(kind == "unity") * 2 + u32::from(light);
                let name = rig.items[0].name.clone();
                let info = PackedAvatar { name, path: path.clone() };
                found.push((rank, Found { file: (*file).clone(), top, info }));
            }
        }
    }
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).collect()
}
