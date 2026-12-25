//! The packet writers.

use super::*;

// ---------------------------------------------------------------------------------------------
// Packet writers. Each mirrors a C++ `new EQApplicationPacket(op, size)` + VARSTRUCT_ENCODE_* sequence;
// `sized` applies the C++ allocation (zero padded, and cut where the C++ would write past it).

fn put(v: &mut B, s: &[u8]) {
    v.extend_from_slice(cstr(s));
    v.push(0);
}

fn sized(mut v: B, n: usize) -> B {
    v.resize(n, 0);
    v
}

fn num(n: impl std::fmt::Display) -> B {
    n.to_string().into_bytes()
}

pub fn pkt_general(m: &[u8]) -> B {
    let mut v = vec![0, 0];
    put(&mut v, m);
    sized(v, m.len() + 3)
}

pub fn pkt_channel_message(chan: &[u8], sender: &[u8], msg: &[u8], uf_or_later: bool) -> B {
    let mut v = B::new();
    put(&mut v, chan);
    put(&mut v, sender);
    put(&mut v, msg);
    if uf_or_later {
        put(&mut v, b"SPAM:0:");
    }
    sized(
        v,
        chan.len() + msg.len() + sender.len() + 3 + if uf_or_later { 8 } else { 0 },
    )
}

pub fn pkt_announce(chan: &[u8], name: &[u8]) -> B {
    let mut v = B::new();
    put(&mut v, chan);
    put(&mut v, name);
    sized(v, chan.len() + name.len() + 2)
}

pub fn pkt_mailboxes(boxes: &[u8], count: u32) -> B {
    let mut v = vec![1];
    v.extend(count.to_le_bytes());
    v.extend(0u32.to_le_bytes());
    put(&mut v, boxes);
    v.push(0);
    sized(v, 10 + boxes.len() + 1)
}

pub fn pkt_delivery_failed(recipient: &[u8], subject: &[u8]) -> B {
    let mut v = B::new();
    put(&mut v, b"1");
    v.push(0x20);
    put(&mut v, recipient);
    put(&mut v, subject);
    put(&mut v, b"0");
    v.extend(0x3237u16.to_le_bytes());
    v.push(0);
    sized(v, 10 + recipient.len() + subject.len())
}

pub fn pkt_delivery_ok() -> B {
    let mut v = B::new();
    put(&mut v, b"1");
    v.push(0);
    put(&mut v, b"test");
    put(&mut v, b"1");
    sized(v, 10)
}

/// OP_Buddy / OP_Ignore: sub action, name. `alloc_name_len` is the length the C++ sized it by.
pub fn pkt_sub_name(sub: u8, name: &[u8], alloc_name_len: usize) -> B {
    let mut v = vec![sub];
    put(&mut v, name);
    sized(v, alloc_name_len + 2)
}

pub fn pkt_mail_new(mailbox: i32, subject: &[u8], from: &[u8], msg_id: i32, ts: i64) -> B {
    let (id, ts) = (num(msg_id), num(ts));
    let mut v = B::new();
    put(&mut v, &num(mailbox));
    put(&mut v, &id);
    put(&mut v, &ts);
    put(&mut v, b"1");
    put(&mut v, from);
    put(&mut v, subject);
    sized(v, 8 + id.len() + ts.len() + from.len() + subject.len())
}

pub fn pkt_mailbox_change(id: i32) -> B {
    let id = num(id);
    let mut v = B::new();
    put(&mut v, &id);
    sized(v, id.len() + 1)
}

pub fn pkt_header_count(mailbox: i32, rows: usize) -> B {
    let mut v = B::new();
    for f in [num(mailbox), num(25015275), num(1), num(rows)] {
        put(&mut v, &f);
    }
    v
}

/// One OP_MailHeader. row = (msgid, timestamp, from, subject, status).
pub fn pkt_header(mailbox: i32, index: usize, row: &[B; 5], prefix: &[u8]) -> B {
    let mut v = B::new();
    for f in [num(mailbox), num(25015275), num(index)] {
        put(&mut v, &f);
    }
    put(&mut v, &row[0]);
    put(&mut v, &row[1]);
    put(&mut v, &row[4]);
    put(&mut v, &cat(&[prefix, &row[2]]));
    put(&mut v, &row[3]);
    v
}

/// OP_MailSendBody. row = (msgid, body, to).
pub fn pkt_body(mailbox: i32, row: &[B; 3]) -> B {
    let mut v = B::new();
    put(&mut v, &num(mailbox));
    put(&mut v, &row[0]);
    put(&mut v, &row[1]);
    put(&mut v, b"1");
    v.push(0);
    v.push(0x0a);
    v.extend_from_slice(b"TO:");
    v.extend_from_slice(cstr(&row[2]));
    v.push(0x0a);
    sized(
        v,
        12 + cstr(&row[0]).len() + cstr(&row[1]).len() + cstr(&row[2]).len(),
    )
}
