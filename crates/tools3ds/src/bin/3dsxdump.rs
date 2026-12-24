// SPDX-License-Identifier: Zlib
use std::env;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

use tools3ds::dsx::{self, DumpError};

/// No program with its RomFS has a part that matters beyond this.
const LIMIT: u64 = 1 << 30;

fn run(input: &Path, output: &Path) -> Result<(), u8> {
    let fail = |message: &str| {
        println!("{message}");
        1
    };
    let input = File::open(input).map_err(|_| fail("Cannot open input file!"))?;
    let mut out = File::create(output).map_err(|_| fail("Cannot open output file!"))?;
    let mut data = Vec::new();
    let result = match input.take(LIMIT).read_to_end(&mut data) {
        Ok(_) => dsx::dump(&data),
        Err(_) => Err(DumpError::Header),
    };
    let result = result
        .map_err(|error| {
            if error != DumpError::SubType {
                println!("{error}");
            }
            error as u8
        })
        .and_then(|dump| {
            let [code, rodata, data, bss] = dump.pages;
            println!("CODE:   {code} pages");
            println!("RODATA: {rodata} pages");
            println!("DATA:   {data} pages");
            println!("BSS:    {bss} pages");
            out.write_all(&dump.image)
                .map_err(|_| fail("Cannot write output file!"))
        });
    if result.is_err() && output.is_file() {
        fs::remove_file(output).map_err(|_| 1)?;
    }
    result
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().collect();
    let [_, input, output] = args.as_slice() else {
        let program = args.first().map(|name| name.to_string_lossy());
        eprintln!(
            "Usage:\n\t{} [inputFile] [outputFile]",
            program.as_deref().unwrap_or("3dsxdump")
        );
        return ExitCode::FAILURE;
    };
    match run(Path::new(input), Path::new(output)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => code.into(),
    }
}
