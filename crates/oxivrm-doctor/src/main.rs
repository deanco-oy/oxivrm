//! `oxivrm-doctor [check|repair|shrink] files...`

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::ExitCode,
};

use oxivrm_doctor::{Facts, Finding, Level, Report, Shrink};

const USAGE: &str =
    "usage: oxivrm-doctor [check] files...              says what is wrong, and changes nothing
       oxivrm-doctor repair files...               writes name.repaired.vrm
       oxivrm-doctor shrink [options] files...     repairs, and writes name.small.vrm

Your own files are never changed. Shrinking loses nothing, unless you choose one of these:
  --max-image-size 2048    halves larger images. Softens fine detail, and saves video memory too
  --jpeg-quality 90        stores color images without transparency as JPEG

  -o file.vrm              writes there instead. Only for a single file
  --force                  replaces the result of an earlier run";

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Check,
    Repair,
    Shrink,
}

struct Arguments {
    job: Job,
    options: Shrink,
    out: Option<PathBuf>,
    force: bool,
    files: Vec<PathBuf>,
}

fn arguments() -> Option<Arguments> {
    let mut all = std::env::args_os().skip(1).peekable();
    let job = match all.peek().and_then(|a| a.to_str()) {
        Some("check") => Some(Job::Check),
        Some("repair") => Some(Job::Repair),
        Some("shrink") => Some(Job::Shrink),
        _ => None,
    };
    if job.is_some() {
        all.next();
    }
    let job = job.unwrap_or(Job::Check);
    let mut found = Arguments { job, options: Shrink::default(), out: None, force: false, files: Vec::new() };
    let whole = |value: Option<OsString>, range: std::ops::RangeInclusive<u32>| {
        value?.to_str()?.parse().ok().filter(|n| range.contains(n))
    };
    while let Some(argument) = all.next() {
        match argument.to_str() {
            Some("--max-image-size") if job == Job::Shrink => {
                found.options.max_image_size = Some(whole(all.next(), 1..=65536)?);
            }
            Some("--jpeg-quality") if job == Job::Shrink => {
                found.options.jpeg_quality = Some(whole(all.next(), 1..=100)? as u8);
            }
            Some("-o") if job != Job::Check => found.out = Some(all.next()?.into()),
            Some("--force") if job != Job::Check => found.force = true,
            Some(flag) if flag.starts_with('-') => return None,
            _ => found.files.push(argument.into()),
        }
    }
    let fits = !found.files.is_empty() && (found.out.is_none() || found.files.len() == 1);
    fits.then_some(found)
}

fn main() -> ExitCode {
    if std::env::args_os().skip(1).any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let Some(arguments) = arguments() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let mut healthy = true;
    for file in &arguments.files {
        println!("{}", file.display());
        match treat(&arguments, file) {
            Ok(fine) => healthy &= fine,
            Err(error) => {
                eprintln!("  {error}");
                healthy = false;
            }
        }
    }
    if healthy { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Returns whether the file has no errors left.
fn treat(arguments: &Arguments, path: &Path) -> Result<bool, Box<dyn std::error::Error>> {
    let file = std::fs::read(path)?;
    let (ending, result, report) = match arguments.job {
        Job::Check => {
            let report = oxivrm_doctor::check(&file)?;
            describe(&report.facts);
            print(&report, false);
            if report.can_be_repaired() {
                println!("  `oxivrm-doctor repair` can fix what is marked with a plus.");
            }
            return Ok(report.findings.iter().all(|f| f.level != Level::Error));
        }
        Job::Repair => {
            let (result, report) = oxivrm_doctor::repair(&file)?;
            print(&report, true);
            if !report.can_be_repaired() {
                println!("  nothing to repair, so no file was written");
                return Ok(is_fine(&report));
            }
            ("repaired", result, report)
        }
        Job::Shrink => {
            let small = oxivrm_doctor::shrink(&file, &arguments.options)?;
            print(&small.report, true);
            if small.file == file {
                println!("  already as small as it gets, so no file was written");
                return Ok(is_fine(&small.report));
            }
            for saving in small.savings.iter().filter(|s| s.bytes >= 1000) {
                println!("  {}: {} saved", saving.what, size(saving.bytes));
            }
            let (before, after) = (file.len() as u64, small.file.len() as u64);
            let percent = 100.0 * (1.0 - after as f64 / before as f64);
            println!("  {} is now {}, {percent:.0}% smaller", size(before), size(after));
            let (before, after) = (small.report.facts.image_memory, small.image_memory);
            let (before, after) = (size(before), size(after));
            if after != before {
                println!("  its images take {after} in memory instead of {before}");
            }
            match arguments.options == Shrink::default() {
                true => println!("  compared with the original: every mesh, image and setting is the same"),
                false => println!("  images were changed, as you chose. Meshes and settings are the same"),
            }
            ("small", small.file, small.report)
        }
    };
    let out = arguments.out.clone().unwrap_or_else(|| {
        let mut name = path.file_stem().unwrap_or_default().to_owned();
        name.push(format!(".{ending}."));
        name.push(path.extension().unwrap_or("vrm".as_ref()));
        path.with_file_name(name)
    });
    write(path, &out, &result, arguments.force)?;
    println!("  wrote {}", out.display());
    if report.facts.allows_changes == Some(false) {
        println!(
            "  its license does not allow changed copies, so ask the author before you pass this file on"
        );
    }
    Ok(is_fine(&report))
}

fn is_fine(report: &Report) -> bool {
    report.findings.iter().all(|f| f.level != Level::Error || f.repair.is_some())
}

/// Never replaces the original, and replaces other files only if asked to.
fn write(original: &Path, out: &Path, bytes: &[u8], force: bool) -> Result<(), Box<dyn std::error::Error>> {
    if out.exists() {
        if out.canonicalize()? == original.canonicalize()? {
            return Err("the original is never replaced. Choose another name".into());
        }
        if !force {
            return Err(format!("{} exists already. Use --force to replace it", out.display()).into());
        }
    }
    // Written under another name first, so that a full disk cannot leave half a file behind.
    let mut unfinished = out.as_os_str().to_owned();
    unfinished.push(".part");
    std::fs::write(&unfinished, bytes)?;
    Ok(std::fs::rename(&unfinished, out)?)
}

fn describe(facts: &Facts) {
    if !facts.format.is_empty() {
        let name = if facts.name.is_empty() { "without a title" } else { &facts.name };
        let authors = if facts.authors.is_empty() { "unknown".to_owned() } else { facts.authors.join(", ") };
        let license = if facts.license.is_empty() { "not stated" } else { &facts.license };
        println!("  {}: {}, by {}, license: {}", facts.format, clean(name), clean(&authors), clean(license));
    }
    println!(
        "  {} triangles in {} parts, {} images up to {} pixels wide or high, {} in memory",
        facts.triangles,
        facts.parts,
        facts.images,
        facts.largest_image,
        size(facts.image_memory)
    );
}

fn print(report: &Report, repaired: bool) {
    let findings = report.findings.iter().filter(|f| !repaired || f.level != Level::Note);
    let mut any = false;
    for Finding { level, message, repair, .. } in findings {
        any = true;
        let message = clean(message);
        match (repair, repaired) {
            (Some(repair), true) => println!("  repaired: {message} ({repair})"),
            (Some(repair), false) => println!("  + {}: {message} (repair: {repair})", word(*level)),
            (None, _) => println!("  - {}: {message}", word(*level)),
        }
    }
    if !any && !repaired {
        println!("  no problems found");
    }
}

fn word(level: Level) -> &'static str {
    match level {
        Level::Error => "error",
        Level::Warning => "warning",
        _ => "note",
    }
}

/// Text from the file must not be able to control the terminal.
fn clean(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn size(bytes: u64) -> String {
    match bytes {
        1_000_000.. => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} KB", bytes as f64 / 1e3),
    }
}
