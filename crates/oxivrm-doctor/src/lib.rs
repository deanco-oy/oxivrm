//! Checks, repairs and shrinks VRM avatar files, of VRM 0.x and 1.0.
//!
//! ```no_run
//! let file = std::fs::read("avatar.vrm")?;
//! for finding in &oxivrm_doctor::check(&file)?.findings {
//!     println!("{finding}");
//! }
//! let small = oxivrm_doctor::shrink(&file, &Default::default())?;
//! std::fs::write("avatar.small.vrm", small.file)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Shrinking loses nothing unless you ask for it in [`Shrink`]: before the result is
//! handed out, every mesh, image and setting in it is compared with the original.
//! The title, the authors and the license are never changed.

use std::fmt;

mod avatar;
mod compare;
mod file;
mod mesh;
mod refs;
mod shrink;
mod structure;

use file::Document;
pub use shrink::{Saving, Shrink, Shrunk, shrink};

/// Why a file cannot be worked on at all.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Not a glTF or VRM file, or one whose description is lost.
    #[error("this is not a VRM or glTF file, or its beginning is damaged")]
    NotGltf,
    /// The description inside the file is broken.
    #[error("the description inside the file is broken: {0}")]
    Json(#[from] serde_json::Error),
    /// The meshes are in separate files.
    #[error("the file needs another file, {0}. Export it as a single .vrm or .glb")]
    External(String),
    /// The meshes are packed with an extension that this crate cannot read.
    #[error("the meshes are packed with Draco or meshopt, which is not supported")]
    Packed,
    /// Its lists use the same bytes again and again, so that it would take far more memory than
    /// its size.
    #[error("the file uses the same data far too often. It is damaged or made to do harm")]
    Overlapping,
    /// A GLB file cannot be larger than 4 GB.
    #[error("the result would be larger than a file of this kind can be")]
    TooLarge,
    /// The smaller file did not match the original, so it was thrown away.
    #[error("the smaller file would not be identical ({0}), so nothing was written. Please report this")]
    NotIdentical(String),
}

/// How much a finding matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Good to know. Nothing is wrong.
    Note,
    /// The avatar opens, but something does not work or look right.
    Warning,
    /// The file breaks the rules of the format. Some programs will not open it, or
    /// will show it wrong.
    Error,
}

/// Something that the doctor noticed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Finding {
    /// How much it matters.
    pub level: Level,
    /// What is wrong, in plain words.
    pub message: String,
    /// What [`repair`] does about it. `None` if it takes a person, such as the
    /// avatar's author.
    pub repair: Option<String>,
}

impl Finding {
    fn new(level: Level, message: impl Into<String>) -> Self {
        Self { level, message: message.into(), repair: None }
    }

    fn error(message: impl Into<String>) -> Self {
        Self::new(Level::Error, message)
    }

    fn warning(message: impl Into<String>) -> Self {
        Self::new(Level::Warning, message)
    }

    fn note(message: impl Into<String>) -> Self {
        Self::new(Level::Note, message)
    }

    fn repair(self, repair: impl Into<String>) -> Self {
        Self { repair: Some(repair.into()), ..self }
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = match self.level {
            Level::Note => "note",
            Level::Warning => "warning",
            Level::Error => "error",
        };
        write!(f, "{level}: {}", self.message)?;
        match &self.repair {
            Some(repair) => write!(f, " [repair: {repair}]"),
            None => Ok(()),
        }
    }
}

/// What the doctor knows about a file.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Report {
    /// The most serious ones come first.
    pub findings: Vec<Finding>,
    /// The size of its parts.
    pub facts: Facts,
}

impl Report {
    /// Whether [`repair`] would change anything.
    pub fn can_be_repaired(&self) -> bool {
        self.findings.iter().any(|f| f.repair.is_some())
    }
}

/// What is in a file.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Facts {
    /// `"VRM 0.x"` or `"VRM 1.0"`. Empty if there is no avatar in the file.
    pub format: &'static str,
    /// The avatar's title.
    pub name: String,
    /// Who made it.
    pub authors: Vec<String>,
    /// The name or address of its license.
    pub license: String,
    /// Whether the license lets others change the avatar. `None` if it does not say.
    pub allows_changes: Option<bool>,
    /// Triangles in all meshes.
    pub triangles: usize,
    /// Drawable parts in all meshes. Each costs a draw call.
    pub parts: usize,
    /// Number of images.
    pub images: usize,
    /// The width or height of the largest image.
    pub largest_image: u32,
    /// Bytes that all images take in memory when they are not compressed, without mipmaps.
    pub image_memory: u64,
}

/// Looks a file over without changing it.
pub fn check(file: &[u8]) -> Result<Report, Error> {
    examine(file).map(|(_, report)| report)
}

/// Repairs what can be repaired, and returns a new file. The report lists everything
/// that was found: findings with a [`Finding::repair`](field@Finding::repair) are now fixed, the others are
/// still there.
pub fn repair(file: &[u8]) -> Result<(Vec<u8>, Report), Error> {
    let (document, report) = examine(file)?;
    // A healthy file stays exactly as it is.
    let file = if report.can_be_repaired() { document.write()? } else { file.to_vec() };
    Ok((file, report))
}

/// Finds and repairs in one go, so that both always agree.
fn examine(file: &[u8]) -> Result<(Document, Report), Error> {
    let (mut document, mut findings) = Document::read(file)?;
    let mut facts = Facts::default();
    structure::examine(&mut document, &mut findings, &mut facts);
    mesh::examine(&mut document, &mut findings, &mut facts);
    avatar::examine(&mut document, &mut findings, &mut facts);
    structure::list_extensions(&mut document, &mut findings);
    findings.sort_by_key(|f| std::cmp::Reverse(f.level));
    Ok((document, Report { findings, facts }))
}

/// `"1 bone"`, `"3 bones"`.
fn count(n: usize, what: &str) -> String {
    if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") }
}

/// The first few names of a list, without repeats.
fn names<S: AsRef<str>>(list: &[S]) -> String {
    let mut seen = std::collections::HashSet::new();
    let unique: Vec<&str> = list.iter().map(AsRef::as_ref).filter(|name| seen.insert(*name)).collect();
    let shown = unique[..unique.len().min(6)].join(", ");
    if unique.len() > 6 { format!("{shown} and {} more", unique.len() - 6) } else { shown }
}
