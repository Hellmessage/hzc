//! 基于 aplib 二开的压缩器。
//!
//! aPLib is a small LZ77-family compressor by Joergen Ibsen
//! (<http://www.ibsensoftware.com/>). This crate reimplements the bitstream
//! format from scratch in safe Rust, with optional `no_std` support.

#![forbid(unsafe_code)]
#![cfg_attr(not(feature = "std"), no_std)]

#[cfg(feature = "alloc")]
extern crate alloc;

mod bitstream;
mod crc32;
mod depack;
mod error;
mod pack;
mod safe;

pub use crc32::crc32;
pub use depack::depack;
pub use error::{Error, Result};
pub use pack::{
    max_packed_size, pack, pack_with, workmem_size, workmem_words, Parser, ProgressCallback,
    WORKMEM_BYTES, WORKMEM_WORDS,
};
pub use safe::{safe_check, safe_depack, safe_get_orig_size, safe_pack, safe_pack_with};

#[cfg(feature = "alloc")]
use alloc::{vec, vec::Vec};

/// Compress to a freshly allocated `Vec<u8>`.
#[cfg(feature = "alloc")]
pub fn pack_to_vec(src: &[u8]) -> Result<Vec<u8>> {
    if src.is_empty() {
        return Ok(Vec::new());
    }
    let mut dst = vec![0u8; max_packed_size(src.len())];
    let mut workmem = vec![0u32; WORKMEM_WORDS];
    let n = pack(src, &mut dst, &mut workmem, None)?;
    dst.truncate(n);
    Ok(dst)
}

/// Decompress a raw aPLib stream into a `Vec<u8>` of the given size.
#[cfg(feature = "alloc")]
pub fn depack_to_vec(src: &[u8], orig_size: usize) -> Result<Vec<u8>> {
    let mut dst = vec![0u8; orig_size];
    let n = depack(src, &mut dst)?;
    dst.truncate(n);
    Ok(dst)
}

/// Compress with the 24-byte `AP32` header into a `Vec<u8>`.
#[cfg(feature = "alloc")]
pub fn safe_pack_to_vec(src: &[u8]) -> Result<Vec<u8>> {
    safe_pack_to_vec_with(src, Parser::default())
}

/// Like [`safe_pack_to_vec`] but with an explicit [`Parser`].
#[cfg(feature = "alloc")]
pub fn safe_pack_to_vec_with(src: &[u8], parser: Parser) -> Result<Vec<u8>> {
    let mut dst = vec![0u8; 24 + max_packed_size(src.len().max(1))];
    let mut workmem = vec![0u32; WORKMEM_WORDS];
    let n = safe_pack_with(src, &mut dst, &mut workmem, parser, None)?;
    dst.truncate(n);
    Ok(dst)
}

/// Decompress a `safe_pack`-formatted buffer (24-byte header + body).
#[cfg(feature = "alloc")]
pub fn safe_depack_to_vec(src: &[u8]) -> Result<Vec<u8>> {
    let orig_size = safe_get_orig_size(src)?;
    let mut dst = vec![0u8; orig_size];
    let n = safe_depack(src, &mut dst)?;
    dst.truncate(n);
    Ok(dst)
}
