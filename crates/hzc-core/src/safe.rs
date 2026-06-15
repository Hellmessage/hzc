use crate::crc32::crc32;
use crate::depack;
use crate::error::{Error, Result};

const TAG_AP32: u32 = 0x3233_5041; // 'AP32' little-endian
const HEADER_SIZE: usize = 24;

fn read_u32_le(buf: &[u8], offs: usize) -> Result<u32> {
    let slice = buf.get(offs..offs + 4).ok_or(Error::InvalidHeader)?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn write_u32_le(buf: &mut [u8], offs: usize, v: u32) {
    buf[offs..offs + 4].copy_from_slice(&v.to_le_bytes());
}

/// Read the `orig_size` field from the header without verifying any CRC.
pub fn safe_get_orig_size(src: &[u8]) -> Result<usize> {
    if read_u32_le(src, 0)? != TAG_AP32 {
        return Err(Error::InvalidHeader);
    }
    let header_size = read_u32_le(src, 4)? as usize;
    if header_size < HEADER_SIZE {
        return Err(Error::InvalidHeader);
    }
    Ok(read_u32_le(src, 16)? as usize)
}

/// Verify the header and the CRC of the packed body. Returns `orig_size`.
pub fn safe_check(src: &[u8]) -> Result<usize> {
    if read_u32_le(src, 0)? != TAG_AP32 {
        return Err(Error::InvalidHeader);
    }
    let header_size = read_u32_le(src, 4)? as usize;
    if header_size < HEADER_SIZE {
        return Err(Error::InvalidHeader);
    }
    let packed_size = read_u32_le(src, 8)? as usize;
    let packed_crc = read_u32_le(src, 12)?;
    let orig_size = read_u32_le(src, 16)? as usize;
    let body = src
        .get(header_size..header_size + packed_size)
        .ok_or(Error::Truncated)?;
    if crc32(body) != packed_crc {
        return Err(Error::CrcMismatch);
    }
    Ok(orig_size)
}

/// Decompress an `aPsafe_pack`-formatted buffer (24-byte header + body).
///
/// Verifies the header tag, both CRCs, and that the decompressed size matches
/// the value stored in the header.
pub fn safe_depack(src: &[u8], dst: &mut [u8]) -> Result<usize> {
    if read_u32_le(src, 0)? != TAG_AP32 {
        return Err(Error::InvalidHeader);
    }
    let header_size = read_u32_le(src, 4)? as usize;
    if header_size < HEADER_SIZE {
        return Err(Error::InvalidHeader);
    }
    let packed_size = read_u32_le(src, 8)? as usize;
    let packed_crc = read_u32_le(src, 12)?;
    let orig_size = read_u32_le(src, 16)? as usize;
    let orig_crc = read_u32_le(src, 20)?;

    let body = src
        .get(header_size..header_size + packed_size)
        .ok_or(Error::Truncated)?;
    if crc32(body) != packed_crc {
        return Err(Error::CrcMismatch);
    }
    if dst.len() < orig_size {
        return Err(Error::OutputTooSmall);
    }
    if orig_size == 0 {
        if packed_size != 0 {
            return Err(Error::Truncated);
        }
        if orig_crc != crc32(&[]) {
            return Err(Error::CrcMismatch);
        }
        return Ok(0);
    }
    let written = depack::depack(body, &mut dst[..orig_size])?;
    if written != orig_size {
        return Err(Error::SizeMismatch);
    }
    if crc32(&dst[..orig_size]) != orig_crc {
        return Err(Error::CrcMismatch);
    }
    Ok(written)
}

/// Compress with the `aPsafe_pack` 24-byte header wrapper.
///
/// `dst` must hold at least `HEADER_SIZE + max_packed_size(src.len())` bytes.
pub fn safe_pack(
    src: &[u8],
    dst: &mut [u8],
    workmem: &mut [u32],
    cb: Option<&mut dyn crate::pack::ProgressCallback>,
) -> Result<usize> {
    safe_pack_with(src, dst, workmem, crate::pack::Parser::default(), cb)
}

/// Like [`safe_pack`] but with an explicit [`crate::pack::Parser`]. The header
/// and bitstream format are parser-independent, so the output decodes the same
/// way regardless of which parser produced it.
pub fn safe_pack_with(
    src: &[u8],
    dst: &mut [u8],
    workmem: &mut [u32],
    parser: crate::pack::Parser,
    cb: Option<&mut dyn crate::pack::ProgressCallback>,
) -> Result<usize> {
    if dst.len() < HEADER_SIZE {
        return Err(Error::OutputTooSmall);
    }
    let (header, body_area) = dst.split_at_mut(HEADER_SIZE);
    let packed_size = crate::pack::pack_with(src, body_area, workmem, parser, cb)?;
    let body = &body_area[..packed_size];
    let packed_crc = crc32(body);
    let orig_crc = crc32(src);

    write_u32_le(header, 0, TAG_AP32);
    write_u32_le(header, 4, HEADER_SIZE as u32);
    write_u32_le(header, 8, packed_size as u32);
    write_u32_le(header, 12, packed_crc);
    write_u32_le(header, 16, src.len() as u32);
    write_u32_le(header, 20, orig_crc);
    Ok(HEADER_SIZE + packed_size)
}
