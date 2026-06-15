use crate::bitstream::BitReader;
use crate::error::{Error, Result};

const R0_INIT: u32 = u32::MAX;

/// Decompress an aPLib-compressed buffer.
///
/// Returns the number of bytes written to `dst`. The stream is self-terminating
/// — the encoder emits a `110 00000000` token when there is no more data — so
/// the depacker stops as soon as it sees it.
pub fn depack(src: &[u8], dst: &mut [u8]) -> Result<usize> {
    let mut r = BitReader::new(src);
    let mut pos: usize = 0;

    let mut r0: u32 = R0_INIT;
    let mut lwm = 0u32;

    write_at(dst, &mut pos, r.read_byte()?)?;

    loop {
        if r.read_bit()? == 0 {
            // 0: literal
            write_at(dst, &mut pos, r.read_byte()?)?;
            lwm = 0;
            continue;
        }
        if r.read_bit()? == 0 {
            // 10: long match (or repeat-R0)
            let mut offs = r.read_gamma()?;
            if lwm == 0 && offs == 2 {
                offs = r0;
                let len = r.read_gamma()?;
                copy_match(dst, &mut pos, offs as usize, len as usize)?;
            } else {
                offs -= if lwm == 0 { 3 } else { 2 };
                offs = (offs << 8) | r.read_byte()? as u32;
                let mut len = r.read_gamma()?;
                if offs >= 32000 {
                    len += 1;
                }
                if offs >= 1280 {
                    len += 1;
                }
                if offs < 128 {
                    len += 2;
                }
                copy_match(dst, &mut pos, offs as usize, len as usize)?;
                r0 = offs;
            }
            lwm = 1;
            continue;
        }
        if r.read_bit()? == 0 {
            // 110: short match (or end-of-stream)
            let b = r.read_byte()? as u32;
            let len = 2 + (b & 1);
            let offs = b >> 1;
            if offs == 0 {
                return Ok(pos);
            }
            copy_match(dst, &mut pos, offs as usize, len as usize)?;
            r0 = offs;
            lwm = 1;
            continue;
        }
        // 111: tiny — 4-bit offset, length 1 (or write 0x00)
        let mut offs = 0u32;
        for _ in 0..4 {
            offs = (offs << 1) | r.read_bit()?;
        }
        if offs == 0 {
            write_at(dst, &mut pos, 0)?;
        } else {
            copy_match(dst, &mut pos, offs as usize, 1)?;
        }
        lwm = 0;
    }
}

fn write_at(dst: &mut [u8], pos: &mut usize, b: u8) -> Result<()> {
    *dst.get_mut(*pos).ok_or(Error::OutputTooSmall)? = b;
    *pos += 1;
    Ok(())
}

fn copy_match(dst: &mut [u8], pos: &mut usize, offs: usize, len: usize) -> Result<()> {
    if offs == 0 || offs > *pos {
        return Err(Error::Truncated);
    }
    if pos.checked_add(len).ok_or(Error::OutputTooSmall)? > dst.len() {
        return Err(Error::OutputTooSmall);
    }
    for _ in 0..len {
        dst[*pos] = dst[*pos - offs];
        *pos += 1;
    }
    Ok(())
}
