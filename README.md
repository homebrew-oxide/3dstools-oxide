# 3dstools-oxide

[![Sponsor](https://img.shields.io/badge/Sponsor-DevYukine-EA4AAA?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/DevYukine)

Build tools for Nintendo 3DS homebrew, a Rust version of [3dstools](https://github.com/devkitPro/3dstools) with the same program names, arguments and output files.

[Install](#install) · [Quick start](#quick-start) · [Differences](#differences-from-3dstools)

## Supported features

| Program | What it does |
| --- | --- |
| `3dsxtool` | Makes a 3DSX from a linked ELF, with an optional SMDH and RomFS |
| `3dsxdump` | Writes the loaded and relocated memory image of a 3DSX |
| `smdhtool` | Makes an SMDH from titles and PNG icons |
| `mkromfs3ds` | Makes a RomFS image from a directory |

## Install

You need [rustup](https://rustup.rs/). It reads `rust-toolchain.toml` and installs the toolchain that the project names.

```sh
# the four programs, into ~/.cargo/bin
cargo install --locked --git https://github.com/homebrew-oxide/3dstools-oxide tools3ds
```

If devkitPro is installed, put `~/.cargo/bin` before `/opt/devkitpro/tools/bin` in `PATH`.

## Quick start

`3dsxtool` takes an ARM program that is linked at its load address with the relocations kept (`--emit-relocs`), as programs of [libctru-oxide](https://github.com/homebrew-oxide/libctru-oxide) and devkitARM are.

```sh
# titles and a 48x48 icon for the homebrew menu
smdhtool --create "My Game" "A small game" "Me" icon.png game.smdh

# the program, its SMDH and the files in romfs/
3dsxtool game.elf game.3dsx --smdh=game.smdh --romfs=romfs
```

[3dslink-oxide](https://github.com/homebrew-oxide/3dslink-oxide) sends the result to a console.

## Options

| Option | Use it to |
| --- | --- |
| `3dsxtool --smdh=FILE` | Put an SMDH into the 3DSX |
| `3dsxtool --romfs=PATH` | Append a directory or a finished RomFS image. Needs `--smdh` |
| `smdhtool --create ... SMALL.png` | Give the 24x24 icon instead of scaling down the large one |
| `3dsxdump IN OUT` | Dump a 3DSX |
| `mkromfs3ds DIR OUT` | Make a RomFS image on its own |

Names that start with a dot are left out of a RomFS. The order of its entries is the order in which the file system lists them, as in the original.

## Differences from 3dstools

The output files are the same byte for byte for programs built with libctru-oxide, citro3d-oxide and citro2d-oxide. The programs are tested in the Azahar emulator, not on a real console.

| Case | Here |
| --- | --- |
| Damaged ELF, 3DSX or PNG files | An error message. The original crashes on some and accepts others |
| `smdhtool` fails on an icon | No output file. The original leaves a partial one |
| Relocation in `.bss` | An error. The original writes a meaningless entry |
| `3dsxdump` of a 3DSX with an empty segment | Works. The original fails |
| Pipes, devices and link loops in a RomFS directory | An error. The original can hang |
| Wording of a few error messages | Differs |

## Development

```sh
cargo test
```

The formats are in the library of `crates/tools3ds`, and each program in `src/bin` only handles arguments and files.

## Built with

- **[png](https://crates.io/crates/png)** reads the icons.

## Contributing

Issues and changes are welcome. Run `cargo test` and `cargo clippy` first, and write commit messages as [Conventional Commits](https://www.conventionalcommits.org).

## License

[Zlib](LICENSE). The original has no license, so this version contains none of its code.

## Acknowledgments

[3dstools](https://github.com/devkitPro/3dstools) by fincs, plutoo, mtheall and others. The file formats are documented on [3dbrew](https://www.3dbrew.org).
