//! `SUSPECT_NATIVE_INFLATE` (`libdeflate`, the default since a route pass measured 580
//! against 456 MB a second of worker time with no chunk refused; `zlib-rs`: as
//! before): the requests' zlib
//! chunks decoded by libdeflate (through `libdeflater`), which takes a whole
//! stream into a whole buffer in one call and is usually two to three times
//! faster than a streaming inflate. A chunk it does not take whole (bad data,
//! too little room, an empty buffer) goes through zlib-rs as before
//! ([`super::inflate_zlib_rs`]), so a chunk's result can only come from the
//! faster decoder when both would give it.
//!
//! One difference that is not in the result: libdeflate's fast loop writes
//! whole words, up to 299 bytes past the end of what it has decoded (never
//! past the buffer). A stream that ends short of its buffer can so leave
//! other bytes in that tail than zlib-rs, which leaves it untouched; the
//! game's chunks fill their buffers exactly, and [`SHORT`] counts the ones
//! that do not.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// Chunks libdeflate decoded.
pub(super) static DONE: AtomicU64 = AtomicU64::new(0);
/// Chunks libdeflate did not take, decoded by zlib-rs instead.
pub(super) static FELL_BACK: AtomicU64 = AtomicU64::new(0);
/// Chunks libdeflate decoded whose stream ended short of the buffer.
pub(super) static SHORT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Codec {
    ZlibRs,
    Libdeflate,
}

/// `SUSPECT_NATIVE_INFLATE`, read once: `libdeflate` (unset) or `zlib-rs`.
fn codec() -> Codec {
    static CODEC: OnceLock<Codec> = OnceLock::new();
    *CODEC.get_or_init(|| {
        let codec = match std::env::var("SUSPECT_NATIVE_INFLATE").as_deref().map(str::trim) {
            Err(_) | Ok("" | "libdeflate") => Codec::Libdeflate,
            Ok("zlib-rs") => Codec::ZlibRs,
            Ok(other) => {
                tracing::warn!(value = other, "dstorage: SUSPECT_NATIVE_INFLATE is libdeflate or zlib-rs; using libdeflate");
                Codec::Libdeflate
            }
        };
        let name = if codec == Codec::Libdeflate { "libdeflate, zlib-rs when it refuses a chunk" } else { "zlib-rs" };
        tracing::info!("dstorage: zlib chunks decoded by {name} (SUSPECT_NATIVE_INFLATE)");
        codec
    })
}

/// Whether zlib chunks try libdeflate first.
pub(super) fn on() -> bool {
    codec() == Codec::Libdeflate
}

/// `source` inflated into `out` by libdeflate, counted: the bytes written,
/// or `None` for a chunk to decode through zlib-rs instead.
pub(super) fn inflate(source: &[u8], out: &mut [u8]) -> Option<usize> {
    let n = decode(source, out);
    match n {
        Some(n) => {
            DONE.fetch_add(1, Ordering::Relaxed);
            if n < out.len() {
                SHORT.fetch_add(1, Ordering::Relaxed);
            }
        }
        None => {
            FELL_BACK.fetch_add(1, Ordering::Relaxed);
        }
    }
    n
}

/// This version is built without libdeflate: every chunk goes through zlib-rs.
/// (Only the launcher uses this crate; the game's program has its own, `suspect-deflate`.)
fn decode(_source: &[u8], _out: &mut [u8]) -> Option<usize> {
    None
}
