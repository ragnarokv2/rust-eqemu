//! Servertalk framing and bounds-checked byte readers.
//! FrameReader/frame/message/parse_message/parse_handshake are copied from C:\eqdev\rust-login\src\world.rs.

pub const CLIENT_HELLO: u8 = 1;
pub const SERVER_HELLO: u8 = 2;
pub const CLIENT_HANDSHAKE: u8 = 3;
pub const CLIENT_DOWNGRADE_HANDSHAKE: u8 = 4;
pub const MESSAGE: u8 = 5;

// common/servertalk.h
pub const OP_LFGUILD_UPDATE: u16 = 0x0017;
pub const OP_QUERY_SERV_GENERIC: u16 = 0x4002;
pub const OP_SERVER_RELOAD_REQUEST: u16 = 0x4100;
pub const OP_QS_SEND_QUERY: u16 = 0x5000;
pub const OP_PLAYER_EVENT: u16 = 0x5100;
pub const OP_SEND_PLAYER_EVENT_SETTINGS: u16 = 0x5101;

// shortcut: C++ buffers any frame length; we drop a peer that announces more than 16 MiB.
const MAX_FRAME: usize = 16 << 20;

#[derive(Default)]
pub struct FrameReader {
    buf: Vec<u8>,
}

impl FrameReader {
    /// Append bytes; return complete (type, payload) frames. Err = oversized frame, drop the peer.
    pub fn push(&mut self, data: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, ()> {
        self.buf.extend_from_slice(data);
        let mut out = vec![];
        let mut cur = 0;
        while self.buf.len() - cur >= 5 {
            let len =
                u32::from_le_bytes(self.buf[cur..cur + 4].try_into().unwrap_or_default()) as usize;
            if len > MAX_FRAME {
                return Err(());
            }
            if cur + 5 + len > self.buf.len() {
                break;
            }
            out.push((self.buf[cur + 4], self.buf[cur + 5..cur + 5 + len].to_vec()));
            cur += 5 + len;
        }
        self.buf.drain(..cur);
        Ok(out)
    }
}

pub fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = (payload.len() as u32).to_le_bytes().to_vec();
    v.push(kind);
    v.extend_from_slice(payload);
    v
}

pub fn server_hello() -> Vec<u8> {
    frame(SERVER_HELLO, &[0])
}

/// ServertalkClient::SendHandshake: "ident\0credentials\0" as a downgrade (plaintext) handshake.
pub fn client_handshake(ident: &str, credentials: &str) -> Vec<u8> {
    let p = [ident.as_bytes(), &[0], credentials.as_bytes(), &[0]].concat();
    frame(CLIENT_DOWNGRADE_HANDSHAKE, &p)
}

/// Servertalk{Client,ServerConnection}::Send: zero length (and the legacy-colliding length) is padded to one byte.
pub fn message(opcode: u16, data: &[u8]) -> Vec<u8> {
    let data: &[u8] = if data.is_empty() || data.len() == 43061256 {
        &[0]
    } else {
        data
    };
    let mut p = (data.len() as u32).to_le_bytes().to_vec();
    p.extend(opcode.to_le_bytes());
    p.extend_from_slice(data);
    frame(MESSAGE, &p)
}

/// ProcessMessage: (opcode, data). None for a zero length or truncated message.
pub fn parse_message(p: &[u8]) -> Option<(u16, &[u8])> {
    if p.len() < 6 {
        return None;
    }
    let len = u32::from_le_bytes(p[..4].try_into().ok()?) as usize;
    let op = u16::from_le_bytes([p[4], p[5]]);
    if len == 0 || 6 + len > p.len() {
        return None;
    }
    Some((op, &p[6..6 + len]))
}

/// ProcessHandshake: identifier and credentials. None means C++ would throw and disconnect.
pub fn parse_handshake(p: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    if p.is_empty() {
        return None;
    }
    let ident = cstr(p);
    let at = ident.len() + 1;
    if p.len() < at + 1 {
        return None;
    }
    Some((ident, cstr(&p[at..])))
}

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
    fn frames_split_and_join() {
        let mut r = FrameReader::default();
        let a = frame(4, b"Zone\0\0");
        let b = message(OP_PLAYER_EVENT, &[1; 12]);
        let all = [a.clone(), b.clone()].concat();
        assert!(r.push(&all[..3]).unwrap().is_empty());
        let got = r.push(&all[3..]).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], (4, b"Zone\0\0".to_vec()));
        let (op, data) = parse_message(&got[1].1).unwrap();
        assert_eq!((op, data.len()), (OP_PLAYER_EVENT, 12));
        assert!(r.push(&[0xff, 0xff, 0xff, 0x7f, 5]).is_err());
        assert_eq!(message(1, &[]), vec![7, 0, 0, 0, 5, 1, 0, 0, 0, 1, 0, 0]);
    }

    #[test]
    fn handshakes() {
        // ServertalkClient::SendHandshake("QueryServ", "key"): type 4, "QueryServ\0key\0"
        assert_eq!(
            client_handshake("QueryServ", "key"),
            frame(4, b"QueryServ\0key\0")
        );
        assert_eq!(
            parse_handshake(b"Zone\0key\0"),
            Some((b"Zone".to_vec(), b"key".to_vec()))
        );
        assert_eq!(
            parse_handshake(b"Zone\0\0"),
            Some((b"Zone".to_vec(), vec![]))
        );
        assert_eq!(parse_handshake(b"Zone"), None);
        assert_eq!(parse_handshake(b""), None);
        assert!(parse_message(&[5, 0, 0, 0, 1, 0, 1]).is_none());
    }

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
