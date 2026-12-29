//! A count of what the textures of the game's files hold, for finding pictures that are there more than once: with
//! `SUSPECT_NATIVE_TEXTURE_CENSUS=<file>` every level that lands is written down with a sum over its bytes. Nothing of the picture itself is kept.
//! Without it nothing is done.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::{Mutex, OnceLock};

use super::files_tiles::{self as tiles, Key, Read};

/// Levels smaller than this are not worth a line.
const LEAST: u64 = 16 << 10;

fn file() -> Option<&'static Mutex<BufWriter<File>>> {
    static FILE: OnceLock<Option<Mutex<BufWriter<File>>>> = OnceLock::new();
    FILE.get_or_init(|| {
        let path = std::env::var_os("SUSPECT_NATIVE_TEXTURE_CENSUS").filter(|v| !v.is_empty())?;
        let mut to = BufWriter::new(File::create(path).ok()?);
        writeln!(to, "path,index,first,format,width,height,mips,level,slice,bytes,sum,one").ok()?;
        Some(Mutex::new(to))
    })
    .as_ref()
}

/// Whether all blocks of 16 bytes are the same one: a picture of one colour, for any of the block formats.
fn one_block(bytes: &[u8]) -> bool {
    bytes.len() >= 32 && bytes[16..] == bytes[..bytes.len() - 16]
}

pub(super) fn met(name: Option<(u32, u32, u32)>, key: &Key, read: &Read<'_>, pieces: &[(u32, u32)]) {
    let Some(file) = file() else { return };
    let (path, index, first) = name.unwrap_or_default();
    let lines: String = pieces
        .iter()
        .filter_map(|&(level, slice)| {
            let (from, to) = tiles::place(read.image, level.checked_sub(read.shift)?, slice);
            let bytes = read.bytes.get(from.checked_sub(read.offset)? as usize..(to - read.offset) as usize)?;
            (bytes.len() as u64 >= LEAST).then(|| {
                let sum = &blake3::hash(bytes).to_hex()[..24];
                format!("{path:08x},{index},{first},{},{},{},{},{level},{slice},{},{sum},{}\n", key[8], key[4], key[6], key[7] >> 16, bytes.len(), u8::from(one_block(bytes)))
            })
        })
        .collect();
    let mut to = file.lock().unwrap_or_else(|e| e.into_inner());
    let _ = to.write_all(lines.as_bytes()).and_then(|()| to.flush());
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_picture_of_one_block_is_told_from_others() {
        let mut bytes = [7u8, 1, 2, 3].repeat(64);
        assert!(super::one_block(&bytes));
        bytes[200] = 9;
        assert!(!super::one_block(&bytes));
        assert!(!super::one_block(&[0; 16]));
    }
}
