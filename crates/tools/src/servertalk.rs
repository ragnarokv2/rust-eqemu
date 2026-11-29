//! Servertalk client framing (common/net/servertalk_client_connection.cpp), the
//! plaintext "downgrade security" variant world accepts from eqlaunch.
//! Frame: u32 LE payload length, u8 type, payload.
//! Message payload: u32 LE data length, u16 LE opcode, data.

pub const SERVER_HELLO: u8 = 2;
pub const CLIENT_DOWNGRADE_HANDSHAKE: u8 = 4;
pub const MESSAGE: u8 = 5;

/// A frame larger than this is treated as a hostile peer (the C++ would buffer forever).
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

pub fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.push(kind);
    out.extend_from_slice(payload);
    out
}

/// identifier NUL credentials NUL.
pub fn handshake(identifier: &str, credentials: &str) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(identifier.as_bytes());
    p.push(0);
    p.extend_from_slice(credentials.as_bytes());
    p.push(0);
    frame(CLIENT_DOWNGRADE_HANDSHAKE, &p)
}

/// ServertalkClient::Send: zero length data is padded to one zero byte.
pub fn message(opcode: u16, data: &[u8]) -> Vec<u8> {
    let data: &[u8] = if data.is_empty() { &[0] } else { data };
    let mut p = Vec::with_capacity(6 + data.len());
    p.extend_from_slice(&(data.len() as u32).to_le_bytes());
    p.extend_from_slice(&opcode.to_le_bytes());
    p.extend_from_slice(data);
    frame(MESSAGE, &p)
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Hello,
    Message(u16, Vec<u8>),
    /// Message payload whose inner length runs past the frame (C++ logs and drops it).
    Malformed,
}

/// ProcessReadBuffer: pull every complete frame out of `buf`, keep the tail.
/// Err = a frame header claims more than MAX_FRAME bytes.
pub fn drain(buf: &mut Vec<u8>) -> Result<Vec<Event>, usize> {
    let mut events = Vec::new();
    let mut cur = 0;
    while buf.len() - cur >= 5 {
        let len = u32::from_le_bytes(buf[cur..cur + 4].try_into().unwrap()) as usize;
        if len > MAX_FRAME {
            return Err(len);
        }
        let kind = buf[cur + 4];
        if buf.len() - cur - 5 < len {
            break;
        }
        let p = &buf[cur + 5..cur + 5 + len];
        match kind {
            SERVER_HELLO => events.push(Event::Hello),
            MESSAGE => {
                if p.len() < 6 {
                    events.push(Event::Malformed);
                } else {
                    let dlen = u32::from_le_bytes(p[0..4].try_into().unwrap()) as usize;
                    let op = u16::from_le_bytes([p[4], p[5]]);
                    if dlen == 0 {
                        // length 0 messages are ignored
                    } else if p.len() - 6 < dlen {
                        events.push(Event::Malformed);
                    } else {
                        events.push(Event::Message(op, p[6..6 + dlen].to_vec()));
                    }
                }
            }
            _ => {}
        }
        cur += 5 + len;
    }
    buf.drain(..cur);
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_bytes() {
        assert_eq!(
            handshake("Launcher", "k"),
            b"\x0b\0\0\0\x04Launcher\0k\0".to_vec()
        );
    }

    #[test]
    fn message_round_trip_and_partial_frames() {
        let mut buf = message(0x3001, &[1, 2, 3]);
        buf.extend_from_slice(&message(7, &[])[..4]); // partial second frame
        let ev = drain(&mut buf).unwrap();
        assert_eq!(ev, vec![Event::Message(0x3001, vec![1, 2, 3])]);
        assert_eq!(buf.len(), 4);
        buf = message(7, &[]);
        assert_eq!(drain(&mut buf).unwrap(), vec![Event::Message(7, vec![0])]);
        assert!(buf.is_empty());
    }

    #[test]
    fn hostile_input_does_not_panic() {
        let mut buf = frame(MESSAGE, &[0xff, 0xff, 0xff, 0xff, 1, 0, 9]);
        assert_eq!(drain(&mut buf).unwrap(), vec![Event::Malformed]);
        let mut buf = frame(MESSAGE, &[1]);
        assert_eq!(drain(&mut buf).unwrap(), vec![Event::Malformed]);
        let mut buf = vec![0xff, 0xff, 0xff, 0xff, 5];
        assert!(drain(&mut buf).is_err());
        let mut buf = frame(SERVER_HELLO, &[]);
        buf.extend(frame(99, &[1, 2]));
        assert_eq!(drain(&mut buf).unwrap(), vec![Event::Hello]);
    }
}
