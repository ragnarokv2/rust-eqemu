//! `Action::Mail`: the bot's side of the chat server (utils/patches/mail_opcodes.conf). Both stacks tell the character
//! where it is (OP_SetChatServer, sent at enter-world) and both chat servers answer on a one byte opcode.

use std::net::ToSocketAddrs;
use std::time::Duration;

use eq_bot::net::{Capture, Link};

const LOGIN: u16 = 0x01;
const COMMAND: u16 = 0x02;
const HEADER: u8 = 0x0e;
const BODY: u8 = 0x0f;
const NEW: u8 = 0x10;
/// what the comparison reads: login, channel, message, header count, header, body, new, delivery, mailbox change
const REPLIES: [u8; 9] = [0x01, 0x02, 0x03, 0x0d, HEADER, BODY, NEW, 0x12, 0x14];

/// "host,port,tst.Name,G1234ABCD\0" as world sent it last: where to connect, the mailbox and the key.
fn address(cap: &Capture) -> Option<(String, String, String)> {
    let c = cap
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let body = c.iter().rev().find_map(|e| {
        let e = (e.link == "world" && !e.sent)
            .then(|| eq_bot::diff::trace(std::slice::from_ref(e)).pop())??;
        (e.op == "OP_SetChatServer").then_some(e.body)
    })?;
    let text = String::from_utf8_lossy(body.split(|&b| b == 0).next()?).into_owned();
    let f: Vec<&str> = text.split(',').collect();
    let [host, port, name, key] = f[..] else {
        return None;
    };
    Some((
        format!("{host}:{port}"),
        format!("SOE.EQ.{name}"),
        key.into(),
    ))
}

/// One reply as a token: its NUL separated fields, with the message number (each stack counts its own) and clock
/// times replaced. The number is taken by position (UCSDatabase::SendHeaders, SendBody, SendMail): a small one equals
/// the counts and flags around it. `last` keeps a new message's number.
fn token(op: u8, payload: &[u8], last: &mut Option<String>) -> String {
    let mut fields: Vec<String> = payload
        .split(|&b| b == 0)
        .map(|f| String::from_utf8_lossy(f).into_owned())
        .collect();
    let at = match op {
        NEW | BODY => Some(1),
        HEADER => Some(3),
        _ => None,
    };
    if let Some(f) = at.and_then(|i| fields.get_mut(i)) {
        let id = std::mem::replace(f, "ID".into());
        if op == NEW {
            *last = Some(id);
        }
    }
    for f in &mut fields {
        if f.parse::<u64>().is_ok_and(|n| n >= 1_000_000_000) {
            "T".clone_into(f);
        }
    }
    format!("mail:{op:02x}:{}", fields.join("|"))
}

/// Read until the chat server has been quiet for a second.
async fn drain(link: &mut Link, id: &mut Option<String>, out: &mut Vec<String>) {
    while let Ok(Some((w, rest))) = tokio::time::timeout(Duration::from_secs(1), link.recv()).await
    {
        let [op, first] = w.to_le_bytes();
        if REPLIES.contains(&op) {
            let payload: Vec<u8> = std::iter::once(first).chain(rest).collect();
            out.push(token(op, &payload, id));
        }
    }
}

/// Mail from the character: `what` 0 to itself, then read; 1 to nobody; 2 to itself, then deleted.
pub async fn send(cap: &Capture, what: u32) -> Result<Vec<String>, String> {
    let (addr, mailbox, key) = address(cap).ok_or("world named no chat server")?;
    let addr = addr
        .to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .ok_or_else(|| format!("chat server address {addr}"))?;
    let mut link = Link::connect(addr, Duration::from_secs(10)).await?;
    let (mut id, mut out) = (None, vec![]);
    link.send(LOGIN, format!("{mailbox}\0{key}\0").as_bytes());
    drain(&mut link, &mut id, &mut out).await;
    let command = |link: &Link, c: String| link.send(COMMAND, format!("{c}\0").as_bytes());
    let to = if what == 1 {
        "SOE.EQ.tst.Nobodyatall"
    } else {
        &mailbox
    };
    command(
        &link,
        format!("mailto \"{to}\" \"a subject\" one line of text"),
    );
    drain(&mut link, &mut id, &mut out).await;
    command(&link, "getheaders".into());
    drain(&mut link, &mut id, &mut out).await;
    if what != 1 {
        let msg = id.clone().ok_or("no mail arrived")?;
        command(&link, format!("getbody {msg}"));
        drain(&mut link, &mut id, &mut out).await;
        let status = if what == 0 { "R" } else { "D" };
        command(&link, format!("setmessagestatus {status} {msg}"));
        drain(&mut link, &mut id, &mut out).await;
    }
    Ok(out)
}

#[test]
fn a_mail_reply_hides_only_the_message_number() {
    let mut last = None;
    let new = b"0\x001\x001753000000\x001\0SOE.EQ.tst.Ann\0hi\0";
    assert_eq!(
        token(NEW, new, &mut last),
        "mail:10:0|ID|T|1|SOE.EQ.tst.Ann|hi|"
    );
    assert_eq!(last.as_deref(), Some("1"));
    let header = b"0\x0025015275\x001\x007\x001753000000\x001\0SOE.EQ.tst.Ann\0hi\0";
    assert_eq!(
        token(HEADER, header, &mut last),
        "mail:0e:0|25015275|1|ID|T|1|SOE.EQ.tst.Ann|hi|"
    );
}
