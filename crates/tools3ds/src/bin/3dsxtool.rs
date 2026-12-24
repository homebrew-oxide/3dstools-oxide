// SPDX-License-Identifier: Zlib
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tools3ds::{elf, romfs};

/// Inputs that are read as a whole are not bigger. It keeps a device from filling the memory.
const LIMIT: u64 = 1 << 30;

#[derive(Default)]
struct Args {
    input: PathBuf,
    output: PathBuf,
    smdh: Option<PathBuf>,
    romfs: Option<PathBuf>,
}

fn parse(args: impl Iterator<Item = OsString>) -> Option<Args> {
    let mut parsed = Args::default();
    let mut files = Vec::new();
    for arg in args {
        let bytes = arg.as_encoded_bytes();
        if !bytes.starts_with(b"--") {
            files.push(PathBuf::from(arg));
            continue;
        }
        let (option, value) = arg.to_str()?.split_once('=')?;
        let slot = match option {
            "--smdh" => &mut parsed.smdh,
            "--romfs" => &mut parsed.romfs,
            _ => return None,
        };
        if value.is_empty() {
            return None;
        }
        *slot = Some(value.into());
    }
    [parsed.input, parsed.output] = files.try_into().ok()?;
    Some(parsed)
}

fn read_whole(file: File) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    file.take(LIMIT).read_to_end(&mut data)?;
    Ok(data)
}

fn read_smdh(path: Option<&Path>) -> Result<Vec<u8>, &'static str> {
    let file = path
        .and_then(|path| File::open(path).ok())
        .ok_or("Cannot open SMDH file!")?;
    match read_whole(file) {
        Ok(data) if !data.is_empty() => Ok(data),
        _ => Err("Cannot read SMDH data!"),
    }
}

/// A directory is made into an image, a file is taken as one.
fn write_romfs(path: &Path, out: &mut File) -> Result<(), Box<dyn std::error::Error>> {
    if path.is_file() {
        let mut image = File::open(path)
            .map_err(|_| format!("Failed to open RomFS image {}!", path.display()))?;
        io::copy(&mut image, out)?;
    } else {
        out.write_all(&romfs::build(romfs::read_directory(path)?)?)?;
    }
    Ok(())
}

fn convert(input: File, args: &Args, out: &mut File) -> Result<(), Box<dyn std::error::Error>> {
    let program = elf::read(&read_whole(input)?)?;
    // A file with a RomFS needs an SMDH, the original tool refuses it without one.
    let smdh = if args.smdh.is_some() || args.romfs.is_some() {
        Some(read_smdh(args.smdh.as_deref())?)
    } else {
        None
    };
    out.write_all(&program.build(smdh.as_deref(), args.romfs.is_some()))?;
    if let Some(path) = &args.romfs {
        write_romfs(path, out)?;
    }
    Ok(())
}

fn run(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    let input = File::open(&args.input).map_err(|_| "Cannot open input file!")?;
    let mut out = File::create(&args.output).map_err(|_| "Cannot open output file!")?;
    let result = convert(input, args, &mut out);
    // A part of a file must not look like a finished one to a build system.
    if result.is_err() && args.output.is_file() {
        fs::remove_file(&args.output)?;
    }
    result
}

fn main() -> ExitCode {
    let mut args = env::args_os();
    let program = args.next().unwrap_or_else(|| "3dsxtool".into());
    let Some(args) = parse(args) else {
        eprintln!(
            "Usage:\n    {} input.elf output.3dsx [options]\n\nOptions:\n    \
             --smdh=input.smdh : Embeds SMDH metadata into the output file.\n    \
             --romfs=input     : Embeds RomFS from a directory or raw RomFS archive into the \
             output file.",
            program.to_string_lossy()
        );
        return ExitCode::FAILURE;
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if let Some(details) = error.downcast_ref().and_then(elf::Error::details) {
                println!("{details}");
            }
            eprintln!("{error}\n");
            ExitCode::FAILURE
        }
    }
}
