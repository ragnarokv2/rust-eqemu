//! Bounds-checked stand-ins for the C++ buffer idioms used by rof2.cpp:
//! `EQApplicationPacket::Write*` / `VARSTRUCT_ENCODE_*` (fixed-size, zero-filled buffer with a
//! write cursor), `EQ::OutBuffer` / `SerializeBuffer` (growable), and `VARSTRUCT_DECODE_*` /
//! `Read*` (reader). Where the C++ would run off the end of a buffer, these return `Err`.

use crate::{Error, Result};

pub struct W {
    pub b: Vec<u8>,
    pub pos: usize,
    grow: bool,
}

impl W {
    /// A zero-filled packet of exactly `n` bytes (`new EQApplicationPacket(op, n)`).
    pub fn fixed(n: usize) -> W {
        W {
            b: vec![0; n],
            pos: 0,
            grow: false,
        }
    }
    /// A growable buffer (`EQ::OutBuffer`, `SerializeBuffer`).
    pub fn grow() -> W {
        W {
            b: Vec::new(),
            pos: 0,
            grow: true,
        }
    }
    pub fn bytes(&mut self, d: &[u8]) -> Result<()> {
        let end = self.pos + d.len();
        if end > self.b.len() {
            if !self.grow {
                return Err(Error::Overflow {
                    need: end,
                    cap: self.b.len(),
                });
            }
            self.b.resize(end, 0);
        }
        self.b[self.pos..end].copy_from_slice(d);
        self.pos = end;
        Ok(())
    }
    pub fn u8(&mut self, v: u8) -> Result<()> {
        self.bytes(&[v])
    }
    pub fn u16(&mut self, v: u16) -> Result<()> {
        self.bytes(&v.to_le_bytes())
    }
    pub fn u32(&mut self, v: u32) -> Result<()> {
        self.bytes(&v.to_le_bytes())
    }
    pub fn i32(&mut self, v: i32) -> Result<()> {
        self.bytes(&v.to_le_bytes())
    }
    pub fn u64(&mut self, v: u64) -> Result<()> {
        self.bytes(&v.to_le_bytes())
    }
    pub fn f32(&mut self, v: f32) -> Result<()> {
        self.bytes(&v.to_le_bytes())
    }
    pub fn f64(&mut self, v: f64) -> Result<()> {
        self.bytes(&v.to_le_bytes())
    }
    /// `WriteString` / `VARSTRUCT_ENCODE_STRING`: the bytes then a NUL.
    pub fn cstr(&mut self, s: &[u8]) -> Result<()> {
        self.bytes(s)?;
        self.u8(0)
    }
    /// Advance the cursor without writing (the buffer is already zero).
    pub fn skip(&mut self, n: usize) -> Result<()> {
        let end = self.pos + n;
        if end > self.b.len() {
            if !self.grow {
                return Err(Error::Overflow {
                    need: end,
                    cap: self.b.len(),
                });
            }
            self.b.resize(end, 0);
        }
        self.pos = end;
        Ok(())
    }
    pub fn set_pos(&mut self, p: usize) {
        self.pos = p;
    }
    /// `OutBuffer::overwrite`
    pub fn overwrite(&mut self, at: usize, d: &[u8]) -> Result<()> {
        let dst = self.b.get_mut(at..at + d.len()).ok_or(Error::Overflow {
            need: at + d.len(),
            cap: 0,
        })?;
        dst.copy_from_slice(d);
        Ok(())
    }
    pub fn into_vec(self) -> Vec<u8> {
        self.b
    }
}

pub struct R<'a> {
    pub b: &'a [u8],
    pub pos: usize,
}

impl<'a> R<'a> {
    pub fn new(b: &'a [u8]) -> R<'a> {
        R { b, pos: 0 }
    }
    pub fn at(b: &'a [u8], pos: usize) -> R<'a> {
        R { b, pos }
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|e| *e <= self.b.len())
            .ok_or(Error::Short {
                need: self.pos.saturating_add(n),
                got: self.b.len(),
            })?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.take(n).map(|_| ())
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    /// A NUL-terminated string (without the NUL); errors if no NUL before the end.
    pub fn cstr(&mut self) -> Result<&'a [u8]> {
        let s = cstr_at(self.b, self.pos)?;
        self.pos += s.len() + 1;
        Ok(s)
    }
}

/// `strlen` starting at `off` in `b`: the bytes before the first NUL. The C++ reads past the
/// field it names (into whatever follows in the packet), so this scans the whole buffer.
pub fn cstr_at(b: &[u8], off: usize) -> Result<&[u8]> {
    let tail = b
        .get(off..)
        .ok_or(Error::Malformed("string offset past end"))?;
    let n = tail
        .iter()
        .position(|&c| c == 0)
        .ok_or(Error::Malformed("unterminated string"))?;
    Ok(&tail[..n])
}

/// C `strncpy(dst, b + off, dst.len())`: copies up to `dst.len()` bytes, stops after a NUL and
/// zero-fills the rest. Reads only what strncpy would read; errors if that runs past `b`.
pub fn strncpy(dst: &mut [u8], b: &[u8], off: usize) -> Result<()> {
    for i in 0..dst.len() {
        let c = *b
            .get(off + i)
            .ok_or(Error::Malformed("unterminated string"))?;
        dst[i] = c;
        if c == 0 {
            dst[i..].fill(0);
            return Ok(());
        }
    }
    Ok(())
}

/// EQEmu `strn0cpy(dst, src, n)`: strncpy then force a terminator at n-1.
pub fn strn0cpy(dst: &mut [u8], b: &[u8], off: usize) -> Result<()> {
    if dst.is_empty() {
        return Ok(());
    }
    strncpy(dst, b, off)?;
    let n = dst.len();
    dst[n - 1] = 0;
    Ok(())
}

/// `strncpy` from a byte string we already own (e.g. a `std::string`'s c_str()).
pub fn strncpy_from(dst: &mut [u8], s: &[u8]) {
    let mut src = s.to_vec();
    src.push(0);
    strncpy(dst, &src, 0).expect("terminated");
}

/// The bytes of a fixed C char array up to its first NUL (or the whole array).
pub fn field_str(a: &[u8]) -> &[u8] {
    &a[..a.iter().position(|&c| c == 0).unwrap_or(a.len())]
}
