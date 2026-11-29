//! eqlaunch's view of the servertalk client stream (common/net/servertalk_client_connection.cpp), the
//! plaintext "downgrade security" variant world accepts from eqlaunch. The framing is the shared
//! eq-servertalk crate, re-exported here.

pub use eq_servertalk::*;

#[derive(Debug, PartialEq)]
pub enum Event {
    Hello,
    Message(u16, Vec<u8>),
    /// Message payload whose inner length runs past the frame (C++ logs and drops it).
    Malformed,
}

/// ProcessReadBuffer: feed `data`, return the events of every complete frame.
/// Err = a frame header claims more than MAX_FRAME bytes (the claimed length).
pub fn events(r: &mut FrameReader, data: &[u8]) -> Result<Vec<Event>, usize> {
    let mut events = Vec::new();
    for (kind, p) in r.push(data)? {
        match kind {
            SERVER_HELLO => events.push(Event::Hello),
            MESSAGE => match parse_message(&p) {
                Some((op, d)) => events.push(Event::Message(op, d.to_vec())),
                // length 0 messages are ignored
                None if p.len() >= 6 && p[..4] == [0; 4] => {}
                None => events.push(Event::Malformed),
            },
            _ => {}
        }
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_round_trip_and_partial_frames() {
        let mut r = FrameReader::default();
        let mut buf = message(0x3001, &[1, 2, 3]);
        let second = message(7, &[]);
        buf.extend_from_slice(&second[..4]); // partial second frame
        let ev = events(&mut r, &buf).unwrap();
        assert_eq!(ev, vec![Event::Message(0x3001, vec![1, 2, 3])]);
        assert_eq!(
            events(&mut r, &second[4..]).unwrap(),
            vec![Event::Message(7, vec![0])]
        );
        assert!(events(&mut r, &[]).unwrap().is_empty());
    }

    #[test]
    fn hostile_input_does_not_panic() {
        let mut r = FrameReader::default();
        let buf = frame(MESSAGE, &[0xff, 0xff, 0xff, 0xff, 1, 0, 9]);
        assert_eq!(events(&mut r, &buf).unwrap(), vec![Event::Malformed]);
        let buf = frame(MESSAGE, &[1]);
        assert_eq!(events(&mut r, &buf).unwrap(), vec![Event::Malformed]);
        assert!(events(&mut FrameReader::default(), &[0xff, 0xff, 0xff, 0xff, 5]).is_err());
        let mut buf = frame(SERVER_HELLO, &[]);
        buf.extend(frame(99, &[1, 2]));
        assert_eq!(events(&mut r, &buf).unwrap(), vec![Event::Hello]);
        // a zero-length message is dropped silently, not reported as malformed
        assert!(events(&mut r, &frame(MESSAGE, &[0, 0, 0, 0, 1, 0]))
            .unwrap()
            .is_empty());
    }
}
