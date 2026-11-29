//! Bounds-checked byte readers, queryserv's servertalk opcodes, and the shared servertalk framing
//! (eq-servertalk, re-exported).

pub use eq_servertalk::*;

// common/servertalk.h
pub const OP_LFGUILD_UPDATE: u16 = 0x0017;
pub const OP_QUERY_SERV_GENERIC: u16 = 0x4002;
pub const OP_SERVER_RELOAD_REQUEST: u16 = 0x4100;
pub const OP_QS_SEND_QUERY: u16 = 0x5000;
pub const OP_PLAYER_EVENT: u16 = 0x5100;
pub const OP_SEND_PLAYER_EVENT_SETTINGS: u16 = 0x5101;

/// Bytes up to the first NUL (or the end).
pub fn cstr(b: &[u8]) -> Vec<u8> {
    b.iter().take_while(|&&c| c != 0).copied().collect()
}

/// Little-endian cursor; every read is bounds checked (None instead of the C++ out-of-range read).
pub struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

macro_rules! num {
    ($($f:ident $t:ty),*) => {$(
        pub fn $f(&mut self) -> Option<$t> {
            Some(<$t>::from_le_bytes(self.take(size_of::<$t>())?.try_into().ok()?))
        }
    )*};
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Reader { b, pos: 0 }
    }
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos += n;
        Some(s)
    }
    num!(u32 u32, i32 i32, i64 i64, u64 u64, f32 f32);
    /// ServerPacket::ReadString. None when there is no NUL (C++ strlen would run off the buffer).
    pub fn cstr(&mut self) -> Option<Vec<u8>> {
        let rest = self.b.get(self.pos..)?;
        let n = rest.iter().position(|&c| c == 0)?;
        self.pos += n + 1;
        Some(rest[..n].to_vec())
    }
    /// cereal binary std::string: uint64 length then bytes.
    pub fn cereal_str(&mut self) -> Option<Vec<u8>> {
        let n = usize::try_from(self.u64()?).ok()?;
        Some(self.take(n)?.to_vec())
    }
}

pub fn put_u32(b: &mut Vec<u8>, v: u32) {
    b.extend(v.to_le_bytes());
}

/// ServerPacket::WriteString: bytes plus NUL.
pub fn put_cstr(b: &mut Vec<u8>, s: &[u8]) {
    b.extend_from_slice(s);
    b.push(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_bounds() {
        let mut r = Reader::new(&[1, 0, 0, 0, b'a', 0, b'b']);
        assert_eq!(r.u32(), Some(1));
        assert_eq!(r.cstr(), Some(b"a".to_vec()));
        assert_eq!(r.cstr(), None); // unterminated
        assert_eq!(r.u32(), None);
        let mut r = Reader::new(&[0xff; 8]);
        assert_eq!(r.cereal_str(), None); // absurd length
    }
}
