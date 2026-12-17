//! A container engine for the end-to-end tests only, never shipped: it
//! answers the agent as Docker does (`info`, `run`, `stop`, `kill`, `rm`)
//! and, instead of starting a container, does what the Studio's two images
//! would do to the scratch directory mounted at `/work`, so a test can follow
//! a video job or a build from its submit to its artifacts without FFmpeg,
//! Godot or a container runtime:
//!
//! - an image whose name holds `ffmpeg`: reads the file after `-i`, prints
//!   FFmpeg's `-progress` lines, and writes the last argument (the output)
//!   with `fake <kind> of <input's bytes>`;
//! - an image whose name holds `godot`: reads `<--path>/project.godot`,
//!   and writes the path after `--export-release <preset>` (relative to the
//!   project) with `fake export <preset>`.
//!
//! Anything else exits with 127, as a missing program would.

use std::path::{Path, PathBuf};

/// The options of `run` that take a value.
const WITH_VALUE: [&str; 12] = [
    "--name",
    "--label",
    "--cpus",
    "--memory",
    "--workdir",
    "--volume",
    "--network",
    "--gpus",
    "--device",
    "--env-file",
    "--entrypoint",
    "--user",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("info") => {
            let arch = match std::env::consts::ARCH {
                "aarch64" => "arm64",
                _ => "amd64",
            };
            println!("linux/{arch}");
        }
        Some("run") => std::process::exit(run(&args[1..])),
        Some("stop" | "kill" | "rm") => {}
        _ => std::process::exit(2),
    }
}

/// The host path of `inside`, a path in the container under `/work`.
fn host(scratch: &Path, inside: &str) -> Option<PathBuf> {
    let relative = inside.strip_prefix("/work/")?;
    if relative.split('/').any(|part| part == "..") {
        return None;
    }
    Some(scratch.join(relative))
}

fn run(args: &[String]) -> i32 {
    let mut scratch = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if WITH_VALUE.contains(&arg.as_str()) {
            if arg == "--volume" {
                let volume = &args[index + 1];
                scratch = volume.strip_suffix(":/work").map(PathBuf::from);
            }
            index += 2;
        } else if arg.starts_with("--") {
            index += 1;
        } else {
            break;
        }
    }
    let (Some(scratch), Some(image)) = (scratch, args.get(index)) else {
        eprintln!("fake engine: no /work volume or no image");
        return 125;
    };
    let program = &args[index + 1..];
    if image.contains("ffmpeg") {
        ffmpeg(&scratch, program)
    } else if image.contains("godot") {
        godot(&scratch, program)
    } else {
        eprintln!("fake engine: no such program in {image}");
        127
    }
}

fn value_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| arg == flag)?;
    args.get(at + 1).map(String::as_str)
}

fn ffmpeg(scratch: &Path, args: &[String]) -> i32 {
    let Some(input) = value_after(args, "-i").and_then(|path| host(scratch, path)) else {
        eprintln!("fake ffmpeg: no input");
        return 1;
    };
    let Ok(content) = std::fs::read(&input) else {
        eprintln!(
            "fake ffmpeg: {}: No such file or directory",
            input.display()
        );
        return 1;
    };
    let Some(output) = args.last().and_then(|path| host(scratch, path)) else {
        eprintln!("fake ffmpeg: no output");
        return 1;
    };
    for us in [500_000u64, 1_000_000, 1_500_000] {
        println!("out_time_us={us}\nout_time_ms={us}\nprogress=continue");
    }
    println!("progress=end");
    let kind = if args.iter().any(|arg| arg == "-frames:v") {
        "thumbnail"
    } else if args.iter().any(|arg| arg == "-to") {
        "cut"
    } else {
        "transcode"
    };
    let mut written = format!("fake {kind} of ").into_bytes();
    written.extend_from_slice(&content);
    // FFmpeg does not create directories: the output's must be there.
    match std::fs::write(&output, written) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("fake ffmpeg: {}: {error}", output.display());
            1
        }
    }
}

fn godot(scratch: &Path, args: &[String]) -> i32 {
    let Some(project) = value_after(args, "--path").and_then(|path| host(scratch, path)) else {
        eprintln!("fake godot: no --path");
        return 1;
    };
    if !project.join("project.godot").is_file() {
        eprintln!("fake godot: no project.godot in {}", project.display());
        return 1;
    }
    let Some(at) = args.iter().position(|arg| arg == "--export-release") else {
        eprintln!("fake godot: no --export-release");
        return 1;
    };
    let (Some(preset), Some(output)) = (args.get(at + 1), args.get(at + 2)) else {
        eprintln!("fake godot: --export-release needs a preset and a path");
        return 1;
    };
    let output = if output.starts_with('/') {
        host(scratch, output)
    } else {
        Some(project.join(output))
    };
    let Some(output) = output else {
        return 1;
    };
    println!("Exporting preset \"{preset}\"");
    match std::fs::write(&output, format!("fake export {preset}")) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("fake godot: {}: {error}", output.display());
            1
        }
    }
}
