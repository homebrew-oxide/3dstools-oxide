// SPDX-License-Identifier: Zlib
//! Square icons read from PNG files.

use std::fmt;
use std::io::Cursor;

use png::{ColorType, Decoder, Transformations};

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Decode,
    /// The picture has this width and height instead of the expected ones.
    Size {
        expected: u32,
        width: u32,
        height: u32,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Decode => f.write_str("Could not decode PNG"),
            Self::Size {
                expected,
                width,
                height,
            } => write!(
                f,
                "Icon size is incorrect (expected {expected}x{expected} pixels, \
                 got {width}x{height} instead)."
            ),
        }
    }
}

impl std::error::Error for Error {}

/// `SIZE` times `SIZE` pixels in rows, as red, green, blue and alpha.
#[derive(Clone)]
pub struct Icon<const SIZE: usize> {
    pixels: Vec<[u8; 4]>,
}

impl<const SIZE: usize> Icon<SIZE> {
    pub fn decode(data: &[u8]) -> Result<Self, Error> {
        let mut decoder = Decoder::new(Cursor::new(data));
        decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
        decoder.ignore_checksums(false);
        let mut reader = decoder.read_info().map_err(|_| Error::Decode)?;
        let (width, height) = reader.info().size();
        // Checked before the pixels are read, so that a huge picture is not allocated.
        if (width, height) != (SIZE as u32, SIZE as u32) {
            return Err(Error::Size {
                expected: SIZE as u32,
                width,
                height,
            });
        }
        let mut buffer = vec![0; SIZE * SIZE * 4];
        let frame = reader.next_frame(&mut buffer).map_err(|_| Error::Decode)?;
        reader.finish().map_err(|_| Error::Decode)?;
        let samples = buffer[..frame.buffer_size()].iter().copied();
        let channels = frame.color_type.samples();
        let pixels = samples
            .collect::<Vec<_>>()
            .chunks_exact(channels)
            .map(|pixel| match (frame.color_type, pixel) {
                (ColorType::Grayscale, &[v]) => Ok([v, v, v, 0xff]),
                (ColorType::GrayscaleAlpha, &[v, a]) => Ok([v, v, v, a]),
                (ColorType::Rgb, &[r, g, b]) => Ok([r, g, b, 0xff]),
                (ColorType::Rgba, &[r, g, b, a]) => Ok([r, g, b, a]),
                _ => Err(Error::Decode),
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { pixels })
    }

    pub(crate) fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        self.pixels[y * SIZE + x]
    }

    pub(crate) fn from_fn(mut pixel: impl FnMut(usize, usize) -> [u8; 4]) -> Self {
        let pixels = (0..SIZE * SIZE)
            .map(|index| pixel(index % SIZE, index / SIZE))
            .collect();
        Self { pixels }
    }

    /// Appends the RGB565 pixels in tiles of 8 by 8, in Morton order within a tile. Alpha is
    /// applied over black.
    pub(crate) fn write_tiled(&self, out: &mut Vec<u8>) {
        for tile in 0..SIZE * SIZE / 64 {
            let (left, top) = (tile % (SIZE / 8) * 8, tile / (SIZE / 8) * 8);
            for index in 0..64 {
                let x = index & 1 | index >> 1 & 2 | index >> 2 & 4;
                let y = index >> 1 & 1 | index >> 2 & 2 | index >> 3 & 4;
                let [r, g, b, a] = self.pixel(left + x, top + y);
                let over_black = |value: u8| u16::from(value) * u16::from(a) / 0xff;
                let color = over_black(r) >> 3 << 11 | over_black(g) >> 2 << 5 | over_black(b) >> 3;
                out.extend_from_slice(&color.to_le_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(ColorType::Grayscale);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&vec![7; (width * height) as usize])
            .unwrap();
        writer.finish().unwrap();
        out
    }

    #[test]
    fn decodes_and_rejects() {
        let file = gray(24, 24);
        assert_eq!(
            Icon::<24>::decode(&file).unwrap().pixel(3, 5),
            [7, 7, 7, 255]
        );
        assert_eq!(
            Icon::<48>::decode(&file).err(),
            Some(Error::Size {
                expected: 48,
                width: 24,
                height: 24
            })
        );
        for length in [0, 7, 30, file.len() - 12] {
            assert_eq!(
                Icon::<24>::decode(&file[..length]).err(),
                Some(Error::Decode)
            );
        }
    }
}
