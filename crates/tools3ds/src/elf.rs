// SPDX-License-Identifier: Zlib
//! Turns a linked ARM program with its relocations (`--emit-relocs`) into the parts of a 3DSX.

use std::collections::BTreeMap;
use std::fmt;

use crate::dsx::{PAGE, Program, Segment};

const PT_LOAD: u32 = 1;
const SHT_SYMTAB: u32 = 2;
const SHT_RELA: u32 = 4;
const SHT_NOBITS: u32 = 8;
const SHT_REL: u32 = 9;
const SHF_ALLOC: u32 = 2;
const STB_WEAK: u8 = 2;

const R_ARM_ABS32: u8 = 2;
const R_ARM_REL32: u8 = 3;
const R_ARM_TARGET1: u8 = 38;
const R_ARM_TARGET2: u8 = 41;
const R_ARM_PREL31: u8 = 42;
const R_ARM_TLS_IE32: u8 = 107;

/// A program and its data have to be smaller than this.
const MAX_SIZE: u64 = 256 << 20;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    NotElf,
    NotExecutable,
    /// A table or segment lies outside the file.
    Truncated,
    NotContiguous,
    Unaligned,
    UnalignedData,
    Bss,
    InvalidSegment,
    Duplicate(&'static str),
    CodeNotFirst,
    DataBeforeCode,
    TooBig,
    Entry,
    NoSymbols,
    Rela,
    UnalignedRelocation,
    /// A relocation whose word is not part of the file, for example in `.bss`.
    UnloadedRelocation(u32),
    Absolute {
        word: u32,
    },
    Relative {
        addend: i32,
        target: u32,
        source: u32,
        top: u32,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotElf => "Invalid ELF file!",
            Self::NotExecutable => "ELF file must be executable! (hdr->e_type should be ET_EXEC)",
            Self::Truncated => "ELF file is cut off!",
            Self::NotContiguous => "Non-contiguous segments!",
            Self::Unaligned => "The segments is not word-aligned!",
            Self::UnalignedData => "The loadable part of the segment is not word-aligned!",
            Self::Bss => "Only the data segment can have a BSS!",
            Self::InvalidSegment => "Invalid segment!",
            Self::Duplicate(kind) => return write!(f, "Too many {kind} segments"),
            Self::CodeNotFirst => "Code segment must be the first",
            Self::DataBeforeCode => "Data segment must be before the code segment",
            Self::TooBig => "The executable must not be bigger than 256 MiB!",
            Self::Entry => "Entrypoint should be zero!",
            Self::NoSymbols => "ELF has no symbol table!",
            Self::Rela => "Unsupported relocation section",
            Self::UnalignedRelocation => "Unaligned relocation!",
            Self::UnloadedRelocation(address) => {
                return write!(f, "Relocation outside of the loaded data at {address:08X}!");
            }
            Self::Absolute { word } => {
                return write!(
                    f,
                    "absolute @ relSrc={word:08X}\nRelocation to invalid address!"
                );
            }
            Self::Relative { .. } => "Relocation to invalid address!",
        })
    }
}

impl std::error::Error for Error {}

impl Error {
    /// The values of a bad relative relocation, which the tool prints to standard output.
    pub fn details(&self) -> Option<String> {
        let Self::Relative {
            addend,
            target,
            source,
            top,
        } = *self
        else {
            return None;
        };
        Some(format!(
            "relative @ relocOff={addend} relSymAddr={target:08X} \
             relSrcAddr={source:08X} topAddr={top:08X}"
        ))
    }
}

fn bytes(data: &[u8], offset: u32, length: usize) -> Result<&[u8], Error> {
    data.get(offset as usize..)
        .and_then(|rest| rest.get(..length))
        .ok_or(Error::Truncated)
}

fn word(data: &[u8], offset: u32) -> Result<u32, Error> {
    bytes(data, offset, 4).map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")))
}

fn half(data: &[u8], offset: u32) -> Result<u16, Error> {
    bytes(data, offset, 2).map(|b| u16::from_le_bytes(b.try_into().expect("two bytes")))
}

/// The entries of a table of `count` items that are `size` bytes apart.
fn table(
    data: &[u8],
    offset: u32,
    size: u16,
    count: u32,
    least: usize,
) -> Result<Vec<&[u8]>, Error> {
    if count != 0 && usize::from(size) < least {
        return Err(Error::Truncated);
    }
    let all = bytes(
        data,
        offset,
        (usize::from(size))
            .checked_mul(count as usize)
            .ok_or(Error::Truncated)?,
    )?;
    Ok(all.chunks_exact(usize::from(size).max(1)).collect())
}

struct Load {
    address: u32,
    offset: u32,
    file_size: u32,
}

struct Section {
    kind: u32,
    flags: u32,
    address: u32,
    offset: u32,
    size: u32,
    info: u32,
}

/// The loaded segments in the order code, read-only data and data.
#[derive(Default)]
struct Layout {
    loads: [Option<Load>; 3],
    memory_sizes: [u32; 3],
    /// Where the first segment is.
    base: u32,
    /// Where each segment starts. A missing one is empty.
    starts: [u32; 3],
    top: u32,
}

impl Layout {
    fn read(file: &[u8]) -> Result<Self, Error> {
        let headers = table(
            file,
            word(file, 28)?,
            half(file, 42)?,
            half(file, 44)?.into(),
            32,
        )?;
        let mut layout = Self::default();
        let mut total = 0u64;
        let mut next = None;
        for header in headers {
            let [kind, offset, address, _, file_size, memory_size, flags] =
                std::array::from_fn(|index| word(header, index as u32 * 4).unwrap_or(0));
            if kind != PT_LOAD || memory_size == 0 {
                continue;
            }
            if next.is_some_and(|next| next != u64::from(address)) {
                return Err(Error::NotContiguous);
            }
            if memory_size % 4 != 0 {
                return Err(Error::Unaligned);
            }
            if flags != 6 && memory_size != file_size {
                return Err(Error::Bss);
            }
            let [code, rodata, data] = &layout.loads;
            let index = match flags {
                5 if code.is_some() => return Err(Error::Duplicate("code")),
                5 if rodata.is_some() || data.is_some() => return Err(Error::CodeNotFirst),
                5 => 0,
                4 if rodata.is_some() => return Err(Error::Duplicate("rodata")),
                4 if data.is_some() => return Err(Error::DataBeforeCode),
                4 => 1,
                6 if data.is_some() => return Err(Error::Duplicate("data")),
                6 => 2,
                _ => return Err(Error::InvalidSegment),
            };
            if file_size % 4 != 0 {
                return Err(Error::UnalignedData);
            }
            if file_size > memory_size {
                return Err(Error::InvalidSegment);
            }
            bytes(file, offset, file_size as usize)?;
            if next.is_none() {
                layout.base = address;
            }
            let pages = u64::from(memory_size).next_multiple_of(PAGE.into());
            total += pages;
            next = Some(u64::from(address) + pages);
            layout.loads[index] = Some(Load {
                address,
                offset,
                file_size,
            });
            layout.memory_sizes[index] = memory_size;
        }
        let top = u64::from(layout.base) + total;
        if next.is_none() || total >= MAX_SIZE || top > u32::MAX.into() {
            return Err(Error::TooBig);
        }
        layout.top = top as u32;
        if word(file, 24)? != layout.base {
            return Err(Error::Entry);
        }
        let mut end = layout.top;
        for index in (0..3).rev() {
            end = layout.loads[index]
                .as_ref()
                .map_or(end, |load| load.address);
            layout.starts[index] = end;
        }
        Ok(layout)
    }

    fn segment_of(&self, address: u32) -> usize {
        if address >= self.starts[2] {
            2
        } else {
            usize::from(address >= self.starts[1])
        }
    }
}

/// Reads a program.
pub fn read(file: &[u8]) -> Result<Program, Error> {
    if !file.starts_with(b"\x7fELF") {
        return Err(Error::NotElf);
    }
    if half(file, 16).ok() != Some(2) {
        return Err(Error::NotExecutable);
    }
    let layout = Layout::read(file)?;
    let sections = table(
        file,
        word(file, 32)?,
        half(file, 46)?,
        half(file, 48)?.into(),
        40,
    )?;
    let sections: Vec<Section> = sections
        .into_iter()
        .map(|header| {
            let field = |index: u32| word(header, index * 4).unwrap_or(0);
            Section {
                kind: field(1),
                flags: field(2),
                address: field(3),
                offset: field(4),
                size: field(5),
                info: field(7),
            }
        })
        .collect();
    let symbols = sections
        .iter()
        .find(|section| section.kind == SHT_SYMTAB)
        .ok_or(Error::NoSymbols)?;
    let symbols = bytes(file, symbols.offset, symbols.size as usize)?;

    // Relocated words are changed in place, through the section that holds them, and the
    // segments are copied out afterwards.
    let mut image = file.to_vec();
    // Offset from the base of every relocated word, and whether it is relative.
    let mut relocated = BTreeMap::new();
    for section in &sections {
        if section.kind == SHT_RELA {
            return Err(Error::Rela);
        }
        if section.kind != SHT_REL {
            continue;
        }
        let target = sections
            .get(section.info as usize)
            .ok_or(Error::Truncated)?;
        if target.flags & SHF_ALLOC == 0 {
            continue;
        }
        let entries = bytes(file, section.offset, section.size as usize)?;
        for entry in entries.as_chunks::<8>().0 {
            let address = word(entry, 0)?;
            let info = word(entry, 4)?;
            if address % 4 != 0 {
                return Err(Error::UnalignedRelocation);
            }
            if address < target.address || address - target.address >= target.size {
                continue;
            }
            let kind = info as u8;
            let relative = match kind {
                R_ARM_ABS32 | R_ARM_TARGET1 => false,
                R_ARM_REL32 | R_ARM_TARGET2 | R_ARM_PREL31 | R_ARM_TLS_IE32 => true,
                // Branches and offsets within the thread data stay right wherever the program is.
                _ => continue,
            };
            if target.kind == SHT_NOBITS || address < layout.base || address >= layout.top {
                return Err(Error::UnloadedRelocation(address));
            }
            let position = address - layout.base;
            if relocated.contains_key(&position) {
                continue;
            }
            let symbol = bytes(symbols, (info >> 8) * 16, 16)?;
            let value = word(symbol, 4)?;
            let slot = target
                .offset
                .checked_add(address - target.address)
                .and_then(|at| image.get_mut(at as usize..))
                .and_then(|rest| rest.first_chunk_mut::<4>())
                .ok_or(Error::Truncated)?;
            let old = u32::from_le_bytes(*slot);
            // Bit 31 is not part of a 31-bit distance. The original tool leaves words with it
            // as they are.
            if kind == R_ARM_PREL31 && old >> 31 != 0 {
                continue;
            }
            let new = if relative {
                let addend = if kind == R_ARM_PREL31 {
                    (old << 1) as i32 >> 1
                } else {
                    old as i32
                };
                let destination = address.wrapping_add_signed(addend);
                if destination < layout.base || destination > layout.top {
                    return Err(Error::Relative {
                        addend: destination.wrapping_sub(value) as i32,
                        target: destination,
                        source: address,
                        top: layout.top,
                    });
                }
                // The distance within a segment does not change.
                if layout.segment_of(destination) == layout.segment_of(address) {
                    continue;
                }
                let sub_type = u32::from(kind == R_ARM_PREL31) << 28;
                (destination - layout.base) | sub_type
            } else {
                // An undefined weak symbol stays null.
                if symbol[12] >> 4 == STB_WEAK && value == 0 {
                    continue;
                }
                old.checked_sub(layout.base)
                    .ok_or(Error::Absolute { word: old })?
            };
            *slot = new.to_le_bytes();
            relocated.insert(position, relative);
        }
    }

    let mut segments: [Segment; 3] = std::array::from_fn(|index| {
        let data = layout.loads[index].as_ref().map_or(Vec::new(), |load| {
            image[load.offset as usize..][..load.file_size as usize].to_vec()
        });
        Segment {
            data,
            memory_size: layout.memory_sizes[index],
            ..Segment::default()
        }
    });
    for (position, relative) in relocated {
        let address = layout.base + position;
        let index = layout.segment_of(address);
        let word = (address - layout.starts[index]) / 4;
        let segment = &mut segments[index];
        if relative {
            segment.relative.push(word);
        } else {
            segment.absolute.push(word);
        }
    }
    Ok(Program { segments })
}

#[cfg(test)]
mod tests;
