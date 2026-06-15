use crate::error::{Error, Result};

pub struct BitReader<'a> {
    src: &'a [u8],
    pos: usize,
    tag: u32,
    bitcount: i32,
}

impl<'a> BitReader<'a> {
    pub fn new(src: &'a [u8]) -> Self {
        Self {
            src,
            pos: 0,
            tag: 0,
            bitcount: 0,
        }
    }

    pub fn read_byte(&mut self) -> Result<u8> {
        let b = *self.src.get(self.pos).ok_or(Error::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    pub fn read_bit(&mut self) -> Result<u32> {
        if self.bitcount == 0 {
            self.tag = self.read_byte()? as u32;
            self.bitcount = 8;
        }
        let bit = (self.tag >> 7) & 1;
        self.tag = (self.tag << 1) & 0xff;
        self.bitcount -= 1;
        Ok(bit)
    }

    /// aPLib interleaved elias-gamma: data bit + continuation bit.
    ///
    /// `v = 1; loop { v = (v<<1) + bit(); if !bit() { break } }`
    pub fn read_gamma(&mut self) -> Result<u32> {
        let mut v: u32 = 1;
        loop {
            if v & 0x8000_0000 != 0 {
                return Err(Error::Truncated);
            }
            v = (v << 1) + self.read_bit()?;
            if self.read_bit()? == 0 {
                return Ok(v);
            }
        }
    }
}

pub struct BitWriter<'a> {
    dst: &'a mut [u8],
    pos: usize,
    /// Position of the tag byte currently being filled, or `usize::MAX` if no
    /// tag is in progress (first bit emit will reserve a fresh slot).
    tag_pos: usize,
    tag: u8,
    bits_in_tag: u8,
}

impl<'a> BitWriter<'a> {
    pub fn new(dst: &'a mut [u8]) -> Self {
        Self {
            dst,
            pos: 0,
            tag_pos: usize::MAX,
            tag: 0,
            bits_in_tag: 0,
        }
    }

    fn put(&mut self, b: u8) -> Result<()> {
        if self.pos >= self.dst.len() {
            return Err(Error::OutputTooSmall);
        }
        self.dst[self.pos] = b;
        self.pos += 1;
        Ok(())
    }

    pub fn write_byte(&mut self, b: u8) -> Result<()> {
        self.put(b)
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn write_bit(&mut self, bit: u32) -> Result<()> {
        if self.bits_in_tag == 0 {
            // Reserve a tag-byte slot at the current write head; bytes written
            // through `write_byte` after this will sit *after* the reserved
            // slot, exactly mirroring the byte order the depacker expects.
            self.tag_pos = self.pos;
            self.put(0)?;
        }
        self.tag |= ((bit & 1) as u8) << (7 - self.bits_in_tag);
        self.bits_in_tag += 1;
        if self.bits_in_tag == 8 {
            self.dst[self.tag_pos] = self.tag;
            self.tag = 0;
            self.bits_in_tag = 0;
            self.tag_pos = usize::MAX;
        }
        Ok(())
    }

    pub fn write_gamma(&mut self, v: u32) -> Result<()> {
        debug_assert!(v >= 2, "gamma values are >= 2");
        let mut top = 31 - v.leading_zeros();
        while top > 0 {
            top -= 1;
            self.write_bit((v >> top) & 1)?;
            self.write_bit(if top > 0 { 1 } else { 0 })?;
        }
        Ok(())
    }

    /// Flush any partial tag (left-shifted so unused low bits are zero) and
    /// return the total number of bytes written.
    pub fn finish(self) -> Result<usize> {
        if self.bits_in_tag != 0 {
            self.dst[self.tag_pos] = self.tag;
        }
        Ok(self.pos)
    }
}
