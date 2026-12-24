// SPDX-License-Identifier: Zlib
//! The 3DSX format of homebrew programs.

use std::fmt;

pub(crate) const PAGE: u32 = 0x1000;
/// Where `dump` places a program.
const DUMP_BASE: u32 = 0x10_0000;
const HEADER: u16 = 0x20;
const EXTENDED_HEADER: u16 = 0x2c;
const RELOCATION_HEADER: u16 = 8;

/// Code, read-only data or data of a program.
#[derive(Default, Debug)]
pub struct Segment {
    /// The part that is in the file.
    pub data: Vec<u8>,
    /// Size in memory. What is beyond `data` starts as zero.
    pub memory_size: u32,
    /// Words that hold an address, counted in words from the start of the segment, in order.
    pub absolute: Vec<u32>,
    /// Words that hold a distance.
    pub relative: Vec<u32>,
}

/// Code, read-only data and data.
#[derive(Default, Debug)]
pub struct Program {
    pub segments: [Segment; 3],
}

/// Pairs of how many words to skip and how many to patch then.
fn runs(words: &[u32]) -> Vec<(u16, u16)> {
    let mut runs = Vec::new();
    let mut position = 0;
    let mut rest = words;
    while let Some(&start) = rest.first() {
        let length = rest
            .iter()
            .zip(start..)
            .take_while(|&(&word, expected)| word == expected)
            .count();
        rest = &rest[length..];
        let mut skip = start - position;
        let mut patch = length as u32;
        position = start + patch;
        while skip > 0xffff {
            runs.push((0xffff, 0));
            skip -= 0xffff;
        }
        while patch > 0 {
            let count = patch.min(0xffff);
            runs.push((skip as u16, count as u16));
            patch -= count;
            skip = 0;
        }
    }
    runs
}

impl Program {
    /// Builds a file without the RomFS, which is appended to the result. `smdh` and `romfs`
    /// make the header longer. A file with a RomFS needs an SMDH.
    pub fn build(&self, smdh: Option<&[u8]>, romfs: bool) -> Vec<u8> {
        let header = if smdh.is_some() {
            EXTENDED_HEADER
        } else {
            HEADER
        };
        let mut out = b"3DSX".to_vec();
        out.extend(header.to_le_bytes());
        out.extend(RELOCATION_HEADER.to_le_bytes());
        let [code, rodata, data] = &self.segments;
        // Version and flags, then the sizes.
        let words = [
            0,
            0,
            code.memory_size,
            rodata.memory_size,
            data.memory_size,
            data.memory_size - data.data.len() as u32,
        ];
        out.extend(words.iter().flat_map(|word| word.to_le_bytes()));
        out.resize(header.into(), 0);

        let tables = self
            .segments
            .each_ref()
            .map(|segment| [runs(&segment.absolute), runs(&segment.relative)]);
        for [absolute, relative] in &tables {
            out.extend((absolute.len() as u32).to_le_bytes());
            out.extend((relative.len() as u32).to_le_bytes());
        }
        for segment in &self.segments {
            out.extend_from_slice(&segment.data);
        }
        for &(skip, patch) in tables.iter().flatten().flatten() {
            out.extend(skip.to_le_bytes());
            out.extend(patch.to_le_bytes());
        }

        if let Some(smdh) = smdh {
            let start = out.len() as u32;
            out.extend_from_slice(smdh);
            out.resize(out.len().next_multiple_of(4), 0);
            let romfs = if romfs { out.len() as u32 } else { 0 };
            let extension = [start, smdh.len() as u32, romfs];
            for (slot, value) in out[usize::from(HEADER)..].chunks_mut(4).zip(extension) {
                slot.copy_from_slice(&value.to_le_bytes());
            }
        }
        out
    }
}

/// Why a file could not be dumped. The number is the exit code of the original tool.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum DumpError {
    Header = 2,
    Magic = 3,
    RelocationHeaders = 4,
    Segment = 5,
    Table = 6,
    Patch = 7,
    SubType = 8,
}

impl fmt::Display for DumpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Header => "Cannot read header!",
            Self::Magic => "Invalid header!",
            Self::RelocationHeaders => "Cannot read relocation headers!",
            Self::Segment => "Cannot read segment data!",
            Self::Table => "Cannot read relocation table!",
            Self::Patch => "Cannot write segment data!",
            Self::SubType => "Unknown relocation sub type!",
        })
    }
}

impl std::error::Error for DumpError {}

/// A program as it is in memory.
#[derive(Debug)]
pub struct Dump {
    /// Pages of code, read-only data, loaded data and zeroed data.
    pub pages: [u32; 4],
    /// The loaded pages, relocated to the usual address of a program.
    pub image: Vec<u8>,
}

/// No program is bigger. It keeps a broken header from filling the memory.
const MAX_SIZE: u32 = 256 << 20;

fn read(file: &[u8], at: usize, length: usize) -> Option<&[u8]> {
    file.get(at..)?.get(..length)
}

fn word(file: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*file.get(at..)?.first_chunk()?))
}

/// Loads a 3DSX file.
pub fn dump(file: &[u8]) -> Result<Dump, DumpError> {
    let header = read(file, 0, HEADER.into()).ok_or(DumpError::Header)?;
    if !header.starts_with(b"3DSX") {
        return Err(DumpError::Magic);
    }
    let field = |at| word(header, at).unwrap_or(0);
    let header_size = field(4) as u16;
    let stride = (field(4) >> 16) as usize;
    let [code, rodata, data, bss] = [16, 20, 24, 28].map(field);

    if header_size < HEADER || stride < usize::from(RELOCATION_HEADER) {
        return Err(DumpError::RelocationHeaders);
    }
    let mut counts = [0; 6];
    for (index, count) in counts.iter_mut().enumerate() {
        let at = usize::from(header_size) + index / 2 * stride + index % 2 * 4;
        *count = word(file, at).ok_or(DumpError::RelocationHeaders)?;
    }

    let loaded = data.checked_sub(bss).ok_or(DumpError::Segment)?;
    if [code, rodata, data].iter().any(|&size| size > MAX_SIZE) {
        return Err(DumpError::Segment);
    }
    let pages = |size: u32| size.div_ceil(PAGE);
    let starts = [0, pages(code), pages(code) + pages(rodata)].map(|page| (page * PAGE) as usize);
    let mut image = vec![0; starts[2] + (pages(loaded) * PAGE) as usize];
    let mut at = usize::from(header_size) + 3 * stride;
    for (start, size) in starts.into_iter().zip([code, rodata, loaded]) {
        let size = size as usize;
        let segment = read(file, at, size).ok_or(DumpError::Segment)?;
        image[start..start + size].copy_from_slice(segment);
        at += size;
    }

    // The original tool leaves the relocation headers behind the data. They are part of the
    // image as far as its last page reaches.
    let headers = starts[2] + data as usize;
    for (index, count) in counts.iter().enumerate() {
        for (offset, byte) in count.to_le_bytes().into_iter().enumerate() {
            if let Some(slot) = image.get_mut(headers + index * 4 + offset) {
                *slot = byte;
            }
        }
    }

    // Relocations may also reach into the zeroed data, which is not part of the image.
    let end = (starts[2] + (pages(data) * PAGE) as usize) as u64;
    for (index, &count) in counts.iter().enumerate() {
        let relative = index % 2 == 1;
        let mut position = starts[index / 2] as u64;
        for _ in 0..count {
            let entry = word(file, at).ok_or(DumpError::Table)?;
            at += 4;
            position += u64::from(entry & 0xffff) * 4;
            for _ in 0..entry >> 16 {
                if position >= end {
                    return Err(DumpError::Patch);
                }
                if let Some(slot) = image
                    .get_mut(position as usize..)
                    .and_then(|rest| rest.first_chunk_mut::<4>())
                {
                    *slot =
                        patch(u32::from_le_bytes(*slot), position as u32, relative)?.to_le_bytes();
                }
                position += 4;
            }
        }
    }

    Ok(Dump {
        pages: [
            pages(code),
            pages(rodata),
            pages(loaded),
            pages(data) - pages(loaded),
        ],
        image,
    })
}

fn patch(value: u32, position: u32, relative: bool) -> Result<u32, DumpError> {
    let sub_type = value >> 28;
    if !relative {
        return if sub_type == 0 {
            Ok(value + DUMP_BASE)
        } else {
            Err(DumpError::Patch)
        };
    }
    let distance = (value & 0x0fff_ffff).wrapping_sub(position);
    match sub_type {
        0 => Ok(distance),
        1 => Ok(distance & 0x7fff_ffff),
        _ => Err(DumpError::SubType),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_runs() {
        let mut words: Vec<u32> = (0x10000..0x20005).collect();
        words.push(0x4ffff);
        assert_eq!(
            runs(&words),
            [
                (0xffff, 0),
                (1, 0xffff),
                (0, 6),
                (0xffff, 0),
                (0xffff, 0),
                (0xfffc, 1)
            ]
        );
        assert_eq!(runs(&[0xffff, 0x10001]), [(0xffff, 1), (1, 1)]);
    }

    fn program() -> Program {
        let words = |words: &[u32]| words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let segment = |data: Vec<u8>, memory_size, absolute, relative| Segment {
            data,
            memory_size,
            absolute,
            relative,
        };
        Program {
            segments: [
                segment(words(&[0x1004, 0x1000_1004]), 8, vec![0], vec![1]),
                segment(words(&[0, 0]), 8, vec![], vec![]),
                segment(words(&[0]), 12, vec![0], vec![]),
            ],
        }
    }

    #[test]
    fn dump_relocates() {
        let file = program().build(None, false);
        let dumped = dump(&file).unwrap();
        assert_eq!(dumped.pages, [1, 1, 1, 0]);
        assert_eq!(word(&dumped.image, 0), Some(DUMP_BASE + 0x1004));
        assert_eq!(word(&dumped.image, 4), Some(0x1000));
        assert_eq!(word(&dumped.image, 0x2000), Some(DUMP_BASE));
        // The counts of the relocation headers, behind the memory of the data.
        assert_eq!(word(&dumped.image, 0x200c), Some(1));
    }

    #[test]
    fn extended_header() {
        let file = program().build(Some(b"smdh!"), true);
        let plain = program().build(None, false);
        let start = plain.len() as u32 + 12;
        assert_eq!(word(&file, 0x20), Some(start));
        assert_eq!(word(&file, 0x24), Some(5));
        assert_eq!(word(&file, 0x28), Some(start + 8));
        assert_eq!(file.len() as u32, start + 8);
        assert_eq!(dump(&file).unwrap().image, dump(&plain).unwrap().image);
    }

    #[test]
    fn rejects_broken_files() {
        let file = program().build(None, false);
        for length in 0..file.len() {
            assert!(dump(&file[..length]).is_err(), "{length}");
        }
        for at in 4..file.len() - 3 {
            let mut broken = file.clone();
            broken[at..at + 4].fill(0xff);
            let _ = dump(&broken);
        }
    }
}
