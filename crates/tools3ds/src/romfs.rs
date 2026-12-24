// SPDX-License-Identifier: Zlib
//! RomFS images without the integrity tree, as programs in the 3DSX format carry them.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// Marks the end of a list.
const NONE: u32 = !0;
const HEADER: u32 = 0x28;
/// Size of a directory entry without its name.
const DIRECTORY: usize = 0x18;
/// Size of a file entry without its name.
const FILE: usize = 0x20;

/// A file or directory to put into an image.
pub enum Entry {
    File { name: String, data: Vec<u8> },
    Directory { name: String, entries: Vec<Entry> },
}

#[derive(Debug)]
pub enum Error {
    OpenDirectory(PathBuf),
    OpenFile(PathBuf),
    Stat(PathBuf),
    Name(PathBuf),
    /// The names or the number of entries do not fit into the format.
    TooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OpenDirectory(path) => {
                write!(f, "Failed to open directory {}!", path.display())
            }
            Self::OpenFile(path) => write!(f, "Could not open file {}", path.display()),
            Self::Stat(path) => write!(f, "stat() failed for {}", path.display()),
            Self::Name(path) => write!(f, "File name is not Unicode: {}", path.display()),
            Self::TooLarge => f.write_str("Too many files for a RomFS"),
        }
    }
}

impl std::error::Error for Error {}

/// Reads a directory tree in the order in which the system lists it, which is the order of the
/// entries in the image. Names that start with a dot are left out and links are followed.
pub fn read_directory(path: &Path) -> Result<Vec<Entry>, Error> {
    let real = fs::canonicalize(path).map_err(|_| Error::OpenDirectory(path.into()))?;
    walk(path, &mut vec![real])
}

fn walk(path: &Path, parents: &mut Vec<PathBuf>) -> Result<Vec<Entry>, Error> {
    let open = || Error::OpenDirectory(path.into());
    let mut entries = Vec::new();
    for item in fs::read_dir(path).map_err(|_| open())? {
        let item = item.map_err(|_| open())?;
        let path = item.path();
        if item.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let name = item
            .file_name()
            .into_string()
            .map_err(|_| Error::Name(path.clone()))?;
        let metadata = fs::metadata(&path).map_err(|_| Error::Stat(path.clone()))?;
        if metadata.is_dir() {
            let real = fs::canonicalize(&path).map_err(|_| Error::Stat(path.clone()))?;
            if parents.contains(&real) {
                return Err(Error::Stat(path));
            }
            parents.push(real);
            let entries_below = walk(&path, parents)?;
            parents.pop();
            entries.push(Entry::Directory {
                name,
                entries: entries_below,
            });
        } else if metadata.is_file() {
            let data = fs::read(&path).map_err(|_| Error::OpenFile(path))?;
            entries.push(Entry::File { name, data });
        } else {
            // Reading a pipe or a device may never end.
            return Err(Error::OpenFile(path));
        }
    }
    Ok(entries)
}

/// A table of entries with the names that its hash table is made of.
#[derive(Default)]
struct Table {
    bytes: Vec<u8>,
    /// Offset of the entry, offset of its parent and its name.
    names: Vec<(u32, u32, Vec<u16>)>,
}

impl Table {
    /// Appends an entry. The word in front of the name length is set by [`Table::hashes`].
    fn push(&mut self, parent: u32, words: &[u32], name: &str) -> Result<u32, Error> {
        let offset = offset(self.bytes.len())?;
        let name: Vec<u16> = name.encode_utf16().collect();
        self.bytes.extend_from_slice(&parent.to_le_bytes());
        for word in words {
            self.bytes.extend_from_slice(&word.to_le_bytes());
        }
        self.bytes.extend_from_slice(&NONE.to_le_bytes());
        self.bytes
            .extend_from_slice(&self::offset(name.len() * 2)?.to_le_bytes());
        self.bytes
            .extend(name.iter().flat_map(|unit| unit.to_le_bytes()));
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        self.names.push((offset, parent, name));
        Ok(offset)
    }

    fn set(&mut self, at: usize, value: u32) {
        self.bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn get(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.bytes[at..at + 4].try_into().expect("four bytes"))
    }

    /// Links the entries of each bucket, newest first, and returns the buckets.
    fn hashes(&mut self, fixed: usize) -> Vec<u32> {
        let mut buckets = vec![NONE; bucket_count(self.names.len())];
        for (entry, parent, name) in std::mem::take(&mut self.names) {
            let hash = name.iter().fold(parent ^ 123_456_789, |hash, &unit| {
                hash.rotate_right(5) ^ u32::from(unit)
            });
            let bucket = hash as usize % buckets.len();
            self.set(entry as usize + fixed - 8, buckets[bucket]);
            buckets[bucket] = entry;
        }
        buckets
    }
}

fn bucket_count(entries: usize) -> usize {
    match entries {
        0..3 => 3,
        3..19 => entries | 1,
        _ => (entries..)
            .find(|count| [2, 3, 5, 7, 11, 13, 17].iter().all(|p| count % p != 0))
            .expect("there is always a larger number"),
    }
}

fn offset(value: usize) -> Result<u32, Error> {
    u32::try_from(value).map_err(|_| Error::TooLarge)
}

#[derive(Default)]
struct Image {
    directories: Table,
    files: Table,
    data: Vec<u8>,
}

impl Image {
    /// Adds the content of the directory whose entry is at `parent`. Both lists of a directory
    /// are built by putting each entry in front.
    fn add(&mut self, parent: u32, entries: Vec<Entry>) -> Result<(), Error> {
        let (child, file) = (parent as usize + 8, parent as usize + 12);
        for entry in entries {
            match entry {
                Entry::File { name, data } => {
                    let sibling = self.directories.get(file);
                    let start = self.data.len() as u64;
                    let size = data.len() as u64;
                    let words = [
                        sibling,
                        start as u32,
                        (start >> 32) as u32,
                        size as u32,
                        (size >> 32) as u32,
                    ];
                    let added = self.files.push(parent, &words, &name)?;
                    self.directories.set(file, added);
                    self.data.extend_from_slice(&data);
                    self.data.resize(self.data.len().next_multiple_of(4), 0);
                }
                Entry::Directory { name, entries } => {
                    let sibling = self.directories.get(child);
                    let added = self
                        .directories
                        .push(parent, &[sibling, NONE, NONE], &name)?;
                    self.directories.set(child, added);
                    self.add(added, entries)?;
                }
            }
        }
        Ok(())
    }
}

/// Builds the image of a root directory with these entries.
pub fn build(entries: Vec<Entry>) -> Result<Vec<u8>, Error> {
    let mut image = Image::default();
    image.directories.push(0, &[NONE, NONE, NONE], "")?;
    image.add(0, entries)?;
    let directory_hashes = image.directories.hashes(DIRECTORY);
    let file_hashes = image.files.hashes(FILE);

    let sizes = [
        directory_hashes.len() * 4,
        image.directories.bytes.len(),
        file_hashes.len() * 4,
        image.files.bytes.len(),
    ];
    let mut out =
        Vec::with_capacity(HEADER as usize + sizes.iter().sum::<usize>() + image.data.len());
    out.extend_from_slice(&HEADER.to_le_bytes());
    let mut start = HEADER;
    for size in sizes {
        let size = offset(size)?;
        out.extend_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        start = start.checked_add(size).ok_or(Error::TooLarge)?;
    }
    out.extend_from_slice(&start.to_le_bytes());
    out.extend(directory_hashes.iter().flat_map(|word| word.to_le_bytes()));
    out.extend_from_slice(&image.directories.bytes);
    out.extend(file_hashes.iter().flat_map(|word| word.to_le_bytes()));
    out.extend_from_slice(&image.files.bytes);
    out.append(&mut image.data);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(bytes: &[u8]) -> Vec<u32> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word))
            .collect()
    }

    #[test]
    fn empty_image() {
        let image = build(Vec::new()).unwrap();
        #[rustfmt::skip]
        assert_eq!(words(&image), [
            0x28, 0x28, 0xc, 0x34, 0x18, 0x4c, 0xc, 0x58, 0, 0x58,
            0, NONE, NONE,
            0, NONE, NONE, NONE, NONE, 0,
            NONE, NONE, NONE,
        ]);
    }

    #[test]
    fn links_entries_newest_first_and_aligns_data() {
        let file = |name: &str, data: &[u8]| Entry::File {
            name: name.into(),
            data: data.into(),
        };
        let image = build(vec![
            file("a", b"abcde"),
            Entry::Directory {
                name: "d".into(),
                entries: vec![file("e", b"")],
            },
            file("b", b"x"),
        ])
        .unwrap();
        let header = words(&image[..0x28]);
        let directories = words(&image[header[3] as usize..][..header[4] as usize]);
        // Root: the subdirectory, and the file that was added last.
        assert_eq!(directories[2..4], [0x18, 0x48]);
        let files = &image[header[7] as usize..][..header[8] as usize];
        let entry = |at: usize| words(&files[at..at + 0x20]);
        // "e" is empty and starts where the next file starts, "b" links back to "a".
        assert_eq!(entry(0x24)[..4], [0x18, NONE, 8, 0]);
        assert_eq!(entry(0x48)[..6], [0, 0, 8, 0, 1, 0]);
        assert_eq!(image[header[9] as usize..], *b"abcde\0\0\0x\0\0\0");
    }

    #[test]
    fn hash_table_sizes() {
        let sizes: Vec<_> = [0, 2, 3, 4, 18, 19, 40, 169]
            .into_iter()
            .map(bucket_count)
            .collect();
        assert_eq!(sizes, [3, 3, 3, 5, 19, 19, 41, 173]);
    }
}
