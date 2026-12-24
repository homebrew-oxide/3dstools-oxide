// SPDX-License-Identifier: Zlib
use super::*;

const BASE: u32 = 0x10_0000;

struct Relocation {
    offset: u32,
    kind: u8,
    symbol: u32,
}

/// A program with one word of code segment per entry of `code`, one page apart from two words
/// of data with eight bytes of `.bss`.
fn program(code: &[u32], relocations: &[Relocation]) -> Vec<u8> {
    let code: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
    let data = [0; 8];
    let relocations: Vec<u8> = relocations
        .iter()
        .flat_map(|r| [r.offset, r.symbol << 8 | u32::from(r.kind)])
        .flat_map(u32::to_le_bytes)
        .collect();
    // A null symbol, a defined one and an undefined weak one.
    let symbols: Vec<u8> = [[0, 0, 0, 0], [0, BASE + 0x1000, 0, 0x11], [0, 0, 0, 0x20]]
        .into_iter()
        .flatten()
        .flat_map(u32::to_le_bytes)
        .collect();

    let mut file = vec![0; 52 + 2 * 32];
    let mut place = |bytes: &[u8]| {
        let at = file.len() as u32;
        file.extend_from_slice(bytes);
        at
    };
    let code_at = place(&code);
    let data_at = place(&data);
    let relocations_at = place(&relocations);
    let symbols_at = place(&symbols);
    let size = code.len() as u32;
    let sections = [
        [0; 10],
        [0, 1, 6, BASE, code_at, size, 0, 0, 4, 0],
        [
            0,
            SHT_REL,
            0,
            0,
            relocations_at,
            relocations.len() as u32,
            3,
            1,
            4,
            8,
        ],
        [
            0,
            SHT_SYMTAB,
            0,
            0,
            symbols_at,
            symbols.len() as u32,
            0,
            0,
            4,
            16,
        ],
    ];
    let sections_at = file.len() as u32;
    file.extend(sections.into_iter().flatten().flat_map(u32::to_le_bytes));

    let mut header = b"\x7fELF\x01\x01\x01".to_vec();
    header.resize(16, 0);
    header.extend([2u16, 40].into_iter().flat_map(u16::to_le_bytes));
    header.extend(
        [1, BASE, 52, sections_at, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes),
    );
    header.extend(
        [52u16, 32, 2, 40, 4, 0]
            .into_iter()
            .flat_map(u16::to_le_bytes),
    );
    let loads = [
        [PT_LOAD, code_at, BASE, BASE, size, size, 5, 0x1000],
        [PT_LOAD, data_at, BASE + 0x1000, 0, 8, 16, 6, 0x1000],
    ];
    header.extend(loads.into_iter().flatten().flat_map(u32::to_le_bytes));
    file[..header.len()].copy_from_slice(&header);
    file
}

fn relocation(index: u32, kind: u8, symbol: u32) -> Relocation {
    Relocation {
        offset: BASE + index * 4,
        kind,
        symbol,
    }
}

#[test]
fn relocation_types() {
    let far = BASE + 0x1004;
    let code = [
        far,
        far,
        far - (BASE + 8),
        far - (BASE + 12),
        far - (BASE + 16),
        4,
        0,
        0xebff_fffe,
    ];
    let file = program(
        &code,
        &[
            relocation(0, R_ARM_ABS32, 1),
            relocation(1, R_ARM_TARGET1, 1),
            relocation(2, R_ARM_REL32, 1),
            relocation(3, R_ARM_PREL31, 1),
            relocation(4, R_ARM_TARGET2, 1),
            // Within the code segment.
            relocation(5, R_ARM_REL32, 1),
            relocation(6, R_ARM_ABS32, 2),
            // A call.
            relocation(7, 28, 1),
            // Ignored, the word was relocated already.
            relocation(0, R_ARM_ABS32, 1),
        ],
    );
    let program = read(&file).unwrap();
    let [code, rodata, data] = &program.segments;
    assert_eq!(code.absolute, [0, 1]);
    assert_eq!(code.relative, [2, 3, 4]);
    let words: Vec<u32> = code
        .data
        .as_chunks()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect();
    assert_eq!(
        words,
        [
            0x1004,
            0x1004,
            0x1004,
            0x1000_1004,
            0x1004,
            4,
            0,
            0xebff_fffe
        ]
    );
    assert!(rodata.data.is_empty());
    assert_eq!((data.data.len(), data.memory_size), (8, 16));
}

#[test]
fn backwards_prel31() {
    let code = [0, (-4i32 as u32) & 0x7fff_ffff];
    let file = program(&code, &[relocation(1, R_ARM_PREL31, 1)]);
    let program = read(&file).unwrap();
    assert!(program.segments[0].relative.is_empty());
}

#[test]
fn bad_relocations() {
    let one = |word, kind| read(&program(&[word], &[relocation(0, kind, 1)])).unwrap_err();
    assert_eq!(one(4, R_ARM_ABS32), Error::Absolute { word: 4 });
    assert!(matches!(one(0x4000, R_ARM_REL32), Error::Relative { .. }));
    let odd = Relocation {
        offset: BASE + 2,
        kind: 28,
        symbol: 1,
    };
    assert_eq!(
        read(&program(&[0], &[odd])).unwrap_err(),
        Error::UnalignedRelocation
    );
}

#[test]
fn broken_files_do_not_panic() {
    let file = program(&[BASE, 0], &[relocation(0, R_ARM_ABS32, 1)]);
    for length in 0..file.len() {
        assert!(read(&file[..length]).is_err(), "{length}");
    }
    for at in 0..file.len() - 3 {
        for value in [0, 1, 0x7fff_ffff, 0xffff_fffc, u32::MAX] {
            let mut broken = file.clone();
            broken[at..at + 4].copy_from_slice(&value.to_le_bytes());
            let _ = read(&broken);
        }
    }
}
