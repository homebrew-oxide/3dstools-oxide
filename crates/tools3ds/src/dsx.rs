// SPDX-License-Identifier: Zlib
//! The 3DSX format of homebrew programs.

pub(crate) const PAGE: u32 = 0x1000;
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
    fn extended_header() {
        let file = program().build(Some(b"smdh!"), true);
        let plain = program().build(None, false);
        let start = plain.len() as u32 + 12;
        assert_eq!(word(&file, 0x20), Some(start));
        assert_eq!(word(&file, 0x24), Some(5));
        assert_eq!(word(&file, 0x28), Some(start + 8));
        assert_eq!(file.len() as u32, start + 8);
    }
}
