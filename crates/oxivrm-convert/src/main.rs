//! `oxivrm-convert [options] files... [folder]` writes `.vrma` files, and `.vrm` files of Unity packages.

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use oxivrm_convert::Converter;

#[cfg(feature = "avatars")]
use oxivrm_convert::{AvatarOptions, UnityPackage};

#[cfg(feature = "avatars")]
const AVATARS: &str = "

Avatars in .unitypackage files become .vrm files. Only convert avatars whose terms allow it.
  --list           only show which avatars are in the package
  --avatar NUMBER  convert this one instead of the first
  --author NAME    write down who made it; can be repeated
  --all-shapes     keep shapes of meshes that no expression uses";
#[cfg(not(feature = "avatars"))]
const AVATARS: &str = "";

const USAGE: &str = "usage: oxivrm-convert [options] files... [folder]

Converts FBX, BVH, glTF and VMD animations to .vrma, next to each file or into an
existing folder. --in-place keeps a walk on the spot.";

#[derive(Default)]
struct Settings {
    converter: Converter,
    #[cfg(feature = "avatars")]
    avatar: AvatarOptions,
    #[cfg(feature = "avatars")]
    which: usize,
    #[cfg(feature = "avatars")]
    list: bool,
}

fn main() -> ExitCode {
    let mut settings = Settings::default();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut arguments = std::env::args_os().skip(1);
    // Some options take the argument after them.
    #[cfg_attr(not(feature = "avatars"), allow(clippy::while_let_on_iterator))]
    while let Some(argument) = arguments.next() {
        #[cfg(feature = "avatars")]
        let mut next = || arguments.next().map(|a| a.to_string_lossy().into_owned());
        match argument.to_str() {
            Some("--in-place") => settings.converter.in_place = true,
            #[cfg(feature = "avatars")]
            Some("--list") => settings.list = true,
            #[cfg(feature = "avatars")]
            Some("--all-shapes") => settings.avatar.all_shapes = true,
            #[cfg(feature = "avatars")]
            Some("--author") => settings.avatar.authors.extend(next()),
            #[cfg(feature = "avatars")]
            Some("--avatar") => match next().and_then(|n| n.parse().ok()).filter(|n| *n > 0) {
                Some(number) => settings.which = number,
                None => {
                    eprintln!("--avatar needs a number from --list");
                    return ExitCode::from(2);
                }
            },
            Some(flag) if flag.starts_with('-') => {
                println!("{USAGE}{AVATARS}");
                return ExitCode::from(if flag == "--help" || flag == "-h" { 0 } else { 2 });
            }
            _ => files.push(argument.into()),
        }
    }
    let folder = if files.last().is_some_and(|f| f.is_dir()) { files.pop() } else { None };
    if files.is_empty() {
        eprintln!("{USAGE}{AVATARS}");
        return ExitCode::from(2);
    }
    let mut failed = false;
    for file in files {
        if let Err(error) = convert(&settings, &file, folder.as_deref()) {
            eprintln!("{}: {error}", file.display());
            failed = true;
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn convert(
    settings: &Settings,
    file: &Path,
    folder: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read(file)?;
    #[cfg(feature = "avatars")]
    if UnityPackage::is_package(&bytes) {
        return avatar(settings, &bytes, file, folder);
    }
    let motions = settings.converter.convert(&bytes)?;
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    for (i, motion) in motions.iter().enumerate() {
        let mut name = stem.to_string();
        if motions.len() > 1 {
            // The names come from the file, so they must not lead to other folders.
            let safe = |c: char| if c.is_alphanumeric() || " -_()".contains(c) { c } else { '_' };
            let own: String = motion.name.chars().map(safe).take(80).collect();
            name = format!("{stem} {} {own}", i + 1).trim_end().to_owned();
        }
        let out = folder.unwrap_or(file.parent().unwrap_or(Path::new(""))).join(name + ".vrma");
        std::fs::write(&out, &motion.vrma)?;
        println!("{} ({:.1} s, {} KB)", out.display(), motion.duration, motion.vrma.len() / 1024);
        for warning in &motion.warnings {
            println!("  note: {warning}");
        }
    }
    Ok(())
}

#[cfg(feature = "avatars")]
fn avatar(
    settings: &Settings,
    bytes: &[u8],
    file: &Path,
    folder: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let package = UnityPackage::open(bytes)?;
    if settings.list || settings.which == 0 && package.avatars().len() > 1 {
        println!("{} has:", file.display());
        for (i, avatar) in package.avatars().enumerate() {
            println!("  {}. {} ({})", i + 1, avatar.name, avatar.path);
        }
    }
    if settings.list {
        return Ok(());
    }
    let avatar = package.convert(settings.which.max(1) - 1, &settings.avatar)?;
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let name =
        if settings.which > 1 { format!("{stem} {}.vrm", settings.which) } else { format!("{stem}.vrm") };
    let out = folder.unwrap_or(file.parent().unwrap_or(Path::new(""))).join(name);
    // Packages often come with a finished .vrm of the same name, which must not get lost.
    if out.exists() {
        return Err(format!("{} is already there. Move it, or name another folder", out.display()).into());
    }
    std::fs::write(&out, &avatar.vrm)?;
    println!("{} ({}, {} KB)", out.display(), avatar.name, avatar.vrm.len() / 1024);
    for note in &avatar.notes {
        println!("  note: {note}");
    }
    Ok(())
}
