// SPDX-License-Identifier: Zlib
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

use tools3ds::icon::{self, Icon};
use tools3ds::smdh::{self, Titles};

/// No icon needs more than this. It keeps a device as input from filling the memory.
const LIMIT: u64 = 16 << 20;

fn load<const SIZE: usize>(path: &Path) -> Result<Icon<SIZE>, String> {
    let name = path.display();
    let mut data = Vec::new();
    File::open(path)
        .and_then(|file| file.take(LIMIT).read_to_end(&mut data))
        .map_err(|_| format!("Could not load PNG: {name}"))?;
    Icon::decode(&data).map_err(|error| match error {
        icon::Error::Decode => format!("{error}: {name}"),
        icon::Error::Size { .. } => error.to_string(),
    })
}

fn create(args: &[OsString]) -> Result<(), String> {
    let [short, long, publisher, icon, output, small @ ..] = args else {
        return Err("Expected 6 or 7 args.".into());
    };
    let small = match small {
        [] => None,
        [path] => Some(path),
        _ => return Err("Expected 6 or 7 args.".into()),
    };
    let titles = Titles {
        short: short.as_encoded_bytes(),
        long: long.as_encoded_bytes(),
        publisher: publisher.as_encoded_bytes(),
    };
    let large = load(Path::new(icon))?;
    let small = small.map(|path| load(Path::new(path))).transpose()?;
    fs::write(output, smdh::build(titles, &large, small.as_ref()))
        .map_err(|error| format!("fopen: {error}"))
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().collect();
    let result = match args.get(1) {
        Some(flag) if flag == "--create" => create(&args[2..]),
        _ => Err(format!(
            "USAGE:\n{} --create <name> <long description> <author> <icon.png> <outfile> \
             [<smallicon.png>]\n\nFLAGS:\n    --create : Create SMDH for use with 3DS homebrew \
             applications.",
            args.first()
                .map_or("smdhtool".into(), |name| name.to_string_lossy())
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
