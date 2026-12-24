// SPDX-License-Identifier: Zlib
//! The SMDH file with the titles and icons of a program.

use crate::icon::Icon;

/// Size of an SMDH file.
pub const SIZE: usize = 0x36c0;

const LANGUAGES: usize = 16;

/// Age ratings: the ones in use are set to "no age restriction", the rest to zero.
const RATINGS: [u8; 16] = [
    0xa0, 0xa0, 0, 0xa0, 0xa0, 0, 0xa0, 0xa0, 0xa0, 0xa0, 0xa0, 0, 0, 0, 0, 0,
];
const ALL_REGIONS: u32 = !0 >> 1 | 1 << 31;
/// Visible, save data and record usage, not for the New 3DS only.
const FLAGS: u32 = 0x141;

/// Names of a program, the same in every language. They are UTF-8 as the system passes them.
#[derive(Clone, Copy, Default)]
pub struct Titles<'a> {
    pub short: &'a [u8],
    pub long: &'a [u8],
    pub publisher: &'a [u8],
}

/// Builds the file. Without a small icon one is scaled down from the large one.
pub fn build(titles: Titles<'_>, large: &Icon<48>, small: Option<&Icon<24>>) -> Vec<u8> {
    let mut out = Vec::with_capacity(SIZE);
    out.extend_from_slice(b"SMDH\0\0\0\0");
    for _ in 0..LANGUAGES {
        push_title(&mut out, titles.short, 0x40);
        push_title(&mut out, titles.long, 0x80);
        push_title(&mut out, titles.publisher, 0x40);
    }
    out.extend_from_slice(&RATINGS);
    out.extend_from_slice(&ALL_REGIONS.to_le_bytes());
    // Match maker IDs.
    out.extend_from_slice(&[0; 12]);
    out.extend_from_slice(&FLAGS.to_le_bytes());
    // EULA version, animation frame, StreetPass ID and reserved bytes.
    out.resize(0x2040, 0);
    match small {
        Some(small) => small.write_tiled(&mut out),
        None => shrink(large).write_tiled(&mut out),
    }
    large.write_tiled(&mut out);
    out
}

/// Takes the mean of two diagonal pixels of each square of four, like the original tool.
fn shrink(large: &Icon<48>) -> Icon<24> {
    Icon::from_fn(|x, y| {
        let a = large.pixel(2 * x, 2 * y);
        let b = large.pixel(2 * x + 1, 2 * y + 1);
        std::array::from_fn(|channel| {
            (u16::from(a[channel]) + u16::from(b[channel])).div_ceil(2) as u8
        })
    })
}

/// Appends `text` as UTF-16 in a field of `units`, without a terminator if it fills the field.
/// It ends before the first byte sequence that is not UTF-8 and before a character that does
/// not fit. Encoded surrogates are kept.
fn push_title(out: &mut Vec<u8>, mut text: &[u8], units: usize) {
    let end = out.len() + units * 2;
    while let Some((character, rest)) = decode(text) {
        let mut buffer = [0; 2];
        let encoded: &[u16] = match char::from_u32(character) {
            Some(character) => character.encode_utf16(&mut buffer),
            None => {
                buffer[0] = character as u16;
                &buffer[..1]
            }
        };
        if out.len() + encoded.len() * 2 > end {
            break;
        }
        out.extend(encoded.iter().flat_map(|unit| unit.to_le_bytes()));
        text = rest;
    }
    out.resize(end, 0);
}

fn decode(text: &[u8]) -> Option<(u32, &[u8])> {
    let (&lead, rest) = text.split_first()?;
    let (length, start, smallest) = match lead {
        0..0x80 => return Some((lead.into(), rest)),
        0xc0..0xe0 => (1, lead & 0x1f, 0x80),
        0xe0..0xf0 => (2, lead & 0x0f, 0x800),
        0xf0..0xf8 => (3, lead & 0x07, 0x1_0000),
        _ => return None,
    };
    let (tail, rest) = rest.split_at_checked(length)?;
    let value = tail.iter().try_fold(u32::from(start), |value, &byte| {
        (byte & 0xc0 == 0x80).then(|| value << 6 | u32::from(byte & 0x3f))
    })?;
    (smallest..=0x10_ffff)
        .contains(&value)
        .then_some((value, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(text: &[u8]) -> Vec<u16> {
        let mut out = Vec::new();
        push_title(&mut out, text, 4);
        out.as_chunks()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit))
            .collect()
    }

    #[test]
    fn titles() {
        assert_eq!(title(b"ab"), [0x61, 0x62, 0, 0]);
        assert_eq!(title(b"abcde"), [0x61, 0x62, 0x63, 0x64]);
        assert_eq!(title("abc\u{1f600}d".as_bytes()), [0x61, 0x62, 0x63, 0]);
        assert_eq!(title("a\u{1f600}".as_bytes()), [0x61, 0xd83d, 0xde00, 0]);
        assert_eq!(title(b"a\xed\xa0\x80b"), [0x61, 0xd800, 0x62, 0]);
        for broken in [
            &b"a\x80b"[..],
            b"a\xc0\xafb",
            b"a\xf4\x90\x80\x80",
            b"a\xe2\x82",
            b"a\xff",
        ] {
            assert_eq!(title(broken), [0x61, 0, 0, 0]);
        }
    }

    #[test]
    fn layout_and_pixels() {
        let large = Icon::<48>::from_fn(|x, y| match (x, y) {
            (0, 0) => [255, 255, 255, 255],
            (1, 0) => [255, 0, 0, 255],
            (1, 1) => [0, 0, 0, 255],
            _ => [200, 100, 50, 128],
        });
        let file = build(Titles::default(), &large, None);
        assert_eq!(file.len(), SIZE);
        assert_eq!(file[0x2018..0x201c], [0xff; 4]);
        assert_eq!(file[0x2028..0x202a], [0x41, 0x01]);
        let pixel = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]);
        // The small icon takes (0,0) and (1,1): half of white is 128.
        assert_eq!(pixel(0x2040), 16 << 11 | 32 << 5 | 16);
        assert_eq!(pixel(0x24c0), 0xffff);
        assert_eq!(pixel(0x24c2), 31 << 11);
        assert_eq!(pixel(0x24c4), 12 << 11 | 12 << 5 | 3);
    }
}
