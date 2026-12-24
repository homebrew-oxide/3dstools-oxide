// SPDX-License-Identifier: Zlib
use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use tools3ds::romfs;

fn run(input: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let image = romfs::build(romfs::read_directory(input)?)?;
    fs::write(output, image).map_err(|error| format!("Failed to write output file: {error}"))?;
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().collect();
    let [_, input, output] = args.as_slice() else {
        let program = args.first().map(|name| name.to_string_lossy());
        eprintln!(
            "Usage:\n    {} input_dir output.romfs\n",
            program.as_deref().unwrap_or("mkromfs3ds")
        );
        return ExitCode::FAILURE;
    };
    match run(Path::new(input), Path::new(output)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
