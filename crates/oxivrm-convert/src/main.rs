//! `oxivrm-convert [--in-place] files... [folder]` writes `.vrma` files.

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use oxivrm_convert::Converter;

const USAGE: &str = "usage: oxivrm-convert [--in-place] files... [folder]

Converts FBX, BVH, glTF and VMD animations to .vrma, next to each file or into an
existing folder. --in-place keeps a walk on the spot.";

fn main() -> ExitCode {
    let mut converter = Converter::default();
    let mut files: Vec<PathBuf> = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match argument.to_str() {
            Some("--in-place") => converter.in_place = true,
            Some(flag) if flag.starts_with('-') => {
                println!("{USAGE}");
                return ExitCode::from(if flag == "--help" || flag == "-h" { 0 } else { 2 });
            }
            _ => files.push(argument.into()),
        }
    }
    let folder = if files.last().is_some_and(|f| f.is_dir()) { files.pop() } else { None };
    if files.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let mut failed = false;
    for file in files {
        if let Err(error) = convert(&converter, &file, folder.as_deref()) {
            eprintln!("{}: {error}", file.display());
            failed = true;
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn convert(
    converter: &Converter,
    file: &Path,
    folder: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let motions = converter.convert(&std::fs::read(file)?)?;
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
