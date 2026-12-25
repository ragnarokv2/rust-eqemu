//! The chat/mail server state: Client and Clientlist (clientlist.cpp), ChatChannel and ChatChannelList
//! (chatchannel.cpp) and the packet writers of database.cpp. Sans-IO: packets go to each client's outbox
//! as (emu opcode name, payload); main.rs moves them onto the reliable stream.
//!
//! C++ pointers become ids: a client is a u64, a channel is a u64. The C++ LinkedList::Insert adds at the
//! head, so `channels` and channel `members` keep the newest first, as the C++ iterates them.

mod channels;
mod client;
mod clientlist;
mod mail;
mod packets;

use crate::db::{CharEntry, Db};
use crate::rules::Rules;
use crate::text::*;
pub use packets::*;
use std::collections::HashSet;

pub const MAX_JOINED_CHANNELS: usize = 10;
pub const SYSTEM_OWNER: &[u8] = b"*System*";

pub const OP_MAIL_LOGIN: &str = "OP_MailLogin";
pub const OP_MAIL: &str = "OP_Mail";
pub const OP_CHANNEL_MESSAGE: &str = "OP_ChannelMessage";
pub const OP_CHANNEL_ANNOUNCE_JOIN: &str = "OP_ChannelAnnounceJoin";
pub const OP_CHANNEL_ANNOUNCE_LEAVE: &str = "OP_ChannelAnnounceLeave";
pub const OP_BUDDY: &str = "OP_Buddy";
pub const OP_MAIL_HEADER_COUNT: &str = "OP_MailHeaderCount";
pub const OP_MAIL_HEADER: &str = "OP_MailHeader";
pub const OP_MAIL_SEND_BODY: &str = "OP_MailSendBody";
pub const OP_MAIL_NEW: &str = "OP_MailNew";
pub const OP_MAIL_DELIVERY_STATUS: &str = "OP_MailDeliveryStatus";
pub const OP_MAILBOX_CHANGE: &str = "OP_MailboxChange";
pub const OP_IGNORE: &str = "OP_Ignore";
/// Not in mail_opcodes.conf, so it goes out as opcode 0 (CheckForStaleConnectionsAll keepalive).
pub const OP_SESSION_READY: &str = "OP_SessionReady";

/// common/timer.cpp Timer, driven by the ms clock `now` (Timer::GetCurrentTime).
#[derive(Clone, Copy, Debug)]
pub struct Timer {
    time: u32,
    start: u32,
    at_trigger: u32,
    enabled: bool,
}

impl Timer {
    pub fn new(time: u32, now: u32) -> Self {
        Timer {
            time,
            start: now,
            at_trigger: time,
            enabled: time != 0,
        }
    }
    pub fn check(&mut self, reset: bool, now: u32) -> bool {
        if self.enabled && now.wrapping_sub(self.start) > self.time {
            if reset {
                self.start = now;
                self.time = self.at_trigger;
            }
            return true;
        }
        false
    }
    pub fn disable(&mut self) {
        self.enabled = false;
    }
    pub fn start(&mut self, t: u32, now: u32) {
        self.start = now;
        self.enabled = true;
        if t != 0 {
            self.time = t;
            self.at_trigger = t;
        }
    }
    pub fn remaining(&self, now: u32) -> u32 {
        if !self.enabled {
            return u32::MAX;
        }
        let el = now.wrapping_sub(self.start);
        if el > self.time {
            0
        } else {
            self.start.wrapping_add(self.time).wrapping_sub(now)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnType {
    Unknown,
    Combined,
    Mail,
    Chat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Unknown,
    Titanium,
    SoF,
    SoD,
    UF,
    RoF,
    RoF2,
}

impl Version {
    fn links(self) -> LinkFormat {
        match self {
            Version::Titanium => LinkFormat::L45,
            Version::SoF | Version::SoD | Version::UF => LinkFormat::L50,
            Version::RoF => LinkFormat::L55,
            _ => LinkFormat::RoF2,
        }
    }
}

pub struct Client {
    pub id: u64,
    /// GetRemoteIP(): inet_addr of the peer, i.e. the octets read as a little endian u32.
    pub ip: u32,
    pub outbox: Vec<(&'static str, B)>,
    mailbox: u32,
    pub chars: Vec<CharEntry>,
    joined: [Option<u64>; MAX_JOINED_CHANNELS],
    announce: bool,
    pub account_id: i32,
    pub status: i32,
    pub hide_me: bool,
    allow_invites: bool,
    pub revoked: bool,
    account_timer: Timer,
    pub karma: u32,
    limiter: Timer,
    attempted: i32,
    pub force_disconnect: bool,
    pub conn_type: ConnType,
    pub version: Version,
    uf_or_later: bool,
}

impl Client {
    pub fn name(&self) -> B {
        self.chars
            .first()
            .map(|c| c.name.clone())
            .unwrap_or_default()
    }
    fn char_id(&self) -> i32 {
        self.chars.first().map_or(0, |c| c.id)
    }
    pub fn mailbox_name(&self) -> B {
        self.chars
            .get(self.mailbox as usize)
            .map(|c| c.name.clone())
            .unwrap_or_default()
    }
    fn mailbox_number_of(&self, name: &[u8]) -> i32 {
        self.chars
            .iter()
            .position(|c| c.name == name)
            .map_or(-1, |i| i as i32)
    }
    fn is_mail_connection(&self) -> bool {
        matches!(self.conn_type, ConnType::Mail | ConnType::Combined)
    }
    pub fn joined(&self) -> Vec<Option<u64>> {
        self.joined.to_vec()
    }
    fn send(&mut self, op: &'static str, p: B) {
        self.outbox.push((op, p));
    }
    fn general(&mut self, m: &[u8]) {
        self.send(OP_CHANNEL_MESSAGE, pkt_general(m));
    }
    /// SetConnectionType
    fn set_connection_type(&mut self, c: u8) {
        let (t, v) = match c {
            b'B' => (ConnType::Chat, Version::Titanium),
            b'b' => (ConnType::Mail, Version::Titanium),
            b'C' => (ConnType::Combined, Version::SoF),
            b'D' => (ConnType::Combined, Version::SoD),
            b'E' => (ConnType::Combined, Version::UF),
            b'F' => (ConnType::Combined, Version::RoF),
            b'G' => (ConnType::Combined, Version::RoF2),
            _ => (ConnType::Unknown, Version::Unknown),
        };
        self.conn_type = t;
        self.version = v;
        self.uf_or_later |= matches!(v, Version::UF | Version::RoF | Version::RoF2);
        eq_log::info!("[client] Connection type is {t:?} ({v:?})");
    }
}

pub struct Channel {
    pub id: u64,
    pub name: B,
    pub owner: B,
    pub password: B,
    pub permanent: bool,
    pub moderated: bool,
    pub min_status: i32,
    delete_timer: Timer,
    pub members: Vec<u64>,
    pub moderators: Vec<B>,
    pub invitees: Vec<B>,
    pub voiced: Vec<B>,
}

impl Channel {
    fn is_owner(&self, n: &[u8]) -> bool {
        self.owner == n
    }
    fn is_moderator(&self, n: &[u8]) -> bool {
        self.moderators.iter().any(|m| m == n)
    }
    fn has_voice(&self, n: &[u8]) -> bool {
        self.voiced.iter().any(|m| m == n)
    }
    fn check_password(&self, p: &[u8]) -> bool {
        self.password.is_empty() || self.password == p
    }
}

fn add_unique(v: &mut Vec<B>, n: &[u8]) {
    if !v.iter().any(|m| m == n) {
        v.push(n.to_vec());
    }
}

fn remove_one(v: &mut Vec<B>, n: &[u8]) {
    if let Some(i) = v.iter().position(|m| m == n) {
        v.remove(i);
    }
}

/// The chat commands (CommandEntry table in clientlist.h).
const COMMANDS: [&str; 26] = [
    "join",
    "leaveall",
    "leave",
    "listall",
    "list",
    "set",
    "announce",
    "setowner",
    "oplist",
    "invite",
    "grant",
    "moderate",
    "voice",
    "kick",
    "password",
    "toggleinvites",
    "afk",
    "uptime",
    "getheaders",
    "getbody",
    "mailto",
    "setmessagestatus",
    "selectmailbox",
    "setmailforwarding",
    "buddy",
    "ignoreplayer",
];

/// ParseRecipients (clientlist.cpp). None where the C++ substr would throw.
pub fn parse_recipients(s: &[u8]) -> Option<Vec<B>> {
    let mut list: Vec<B> = vec![];
    let mut cur = 0usize;
    while cur != NPOS {
        let comma = find_first_of(s, b",", cur);
        if comma == NPOS {
            list.push(tail(s, cur)?.to_vec());
            break;
        }
        list.push(substr(s, cur, comma - cur)?.to_vec());
        cur = comma + 2;
    }
    let mut it = 0;
    while it < list.len() {
        let secret: &[u8] = if at(&list[it], 0) == b'-' {
            while at(&list[it], 0) == b'-' {
                list[it].remove(0);
            }
            b"-"
        } else {
            b""
        };
        let lt = find_first_of(&list[it], b"<", 0);
        if lt != NPOS {
            let gt = find_last_of(&list[it], b">");
            if gt != NPOS {
                list[it] = substr(&list[it], lt + 1, gt.wrapping_sub(lt).wrapping_sub(1))?.to_vec();
                if list[it].contains(&b' ') {
                    let recips = list.remove(it);
                    let mut cur = 0;
                    loop {
                        let sp = find_first_of(&recips, b" ", cur);
                        if sp == NPOS {
                            list.push(cat(&[secret, tail(&recips, cur)?]));
                            break;
                        }
                        list.push(cat(&[secret, substr(&recips, cur, sp - cur)?]));
                        cur = sp + 1;
                    }
                    it = 0;
                    continue;
                }
            }
        }
        list[it] = cat(&[secret, &list[it]]);
        it += 1;
    }
    for r in list.iter_mut() {
        if r.is_empty() {
            continue;
        }
        let secret: &[u8] = if r[0] == b'-' { b"-" } else { b"" };
        let p = find_last_of(r, b".");
        if p != NPOS {
            *r = cat(&[secret, &capitalise(&r[p + 1..])]);
        }
    }
    list.sort();
    list.dedup();
    Some(list)
}

/// MailTo text: (recipients string, subject, body). None where the C++ substr would throw.
pub fn split_mail_to(m: &[u8]) -> Option<(B, B, B)> {
    // the C++ does this arithmetic on size_t, npos included
    let first = find_first_of(m, b"\"", 0);
    let next = find_first_of(m, b"\"", first.wrapping_add(1));
    let recips = substr(
        m,
        first.wrapping_add(1),
        next.wrapping_sub(first).wrapping_sub(1),
    )?
    .to_vec();
    let start = next.wrapping_add(2);
    let (subject, mut end);
    if substr(m, start, 1)? == b"\"" {
        end = find_first_of(m, b"\"", start + 1);
        subject = substr(m, start + 1, end.wrapping_sub(start).wrapping_sub(1))?.to_vec();
        end = end.wrapping_add(2);
    } else {
        end = find_first_of(m, b" ", start);
        subject = substr(m, start, end.wrapping_sub(start))?.to_vec();
        end = end.wrapping_add(1);
    }
    Some((recips, subject, tail(m, end)?.to_vec()))
}

/// RemoveDuplicateChannels: split on ", ", keep first occurrences.
pub fn remove_duplicate_channels(s: &[u8]) -> B {
    let mut seen: Vec<&[u8]> = vec![];
    for c in split_str(s, b", ") {
        if !seen.contains(&c) {
            seen.push(c);
        }
    }
    seen.join(&b", "[..])
}

pub struct Ucs {
    pub clients: Vec<Client>,
    pub channels: Vec<Channel>,
    next_id: u64,
    pub blocked: Vec<B>,
    pub filtered: Vec<B>,
    pub rules: Rules,
    pub db: Db,
    pub short_name: B,
    pub chat_sent: u32,
    pub mail_sent: u32,
    /// Timer::GetCurrentTime: ms since start.
    pub now: u32,
    /// DiscordManager and PlayerEventLogs (the webhook id of each event type)
    pub discord: crate::discord::Discord,
    pub events: rust_queryserv::events::PlayerEvents,
}

impl Ucs {
    pub fn new(rules: Rules, db: Db, short_name: &[u8]) -> Self {
        Ucs {
            clients: vec![],
            channels: vec![],
            next_id: 1,
            blocked: vec![],
            filtered: vec![],
            rules,
            db,
            short_name: short_name.to_vec(),
            chat_sent: 0,
            mail_sent: 0,
            now: 0,
            discord: Default::default(),
            events: rust_queryserv::events::PlayerEvents::new(),
        }
    }

    pub fn mail_prefix(&self) -> B {
        cat(&[b"SOE.EQ.", &self.short_name, b"."])
    }

    pub fn client(&self, id: u64) -> Option<&Client> {
        self.clients.iter().find(|c| c.id == id)
    }
    fn cm(&mut self, id: u64) -> Option<&mut Client> {
        self.clients.iter_mut().find(|c| c.id == id)
    }
    fn name(&self, id: u64) -> B {
        self.client(id).map(Client::name).unwrap_or_default()
    }
    fn status(&self, id: u64) -> i32 {
        self.client(id).map_or(0, |c| c.status)
    }
    fn is_admin(&self, id: u64) -> bool {
        self.status(id) >= self.rules.required_status_admin
    }
    fn send(&mut self, id: u64, op: &'static str, p: B) {
        if let Some(c) = self.cm(id) {
            c.send(op, p);
        }
    }
    pub fn general(&mut self, id: u64, m: &[u8]) {
        self.send(id, OP_CHANNEL_MESSAGE, pkt_general(m));
    }
    pub fn chan(&self, id: u64) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }
    fn chm(&mut self, id: u64) -> Option<&mut Channel> {
        self.channels.iter_mut().find(|c| c.id == id)
    }
    fn chan_name(&self, id: u64) -> B {
        self.chan(id).map(|c| c.name.clone()).unwrap_or_default()
    }

    /// Clientlist OnNewConnection: a fresh Client.
    pub fn new_client(&mut self, ip: u32) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let now = self.now;
        self.clients.push(Client {
            id,
            ip,
            outbox: vec![],
            mailbox: 0,
            chars: vec![],
            joined: [None; MAX_JOINED_CHANNELS],
            announce: false,
            account_id: 0,
            status: 0,
            hide_me: false,
            allow_invites: true,
            revoked: false,
            account_timer: Timer::new(60000, now),
            karma: 0,
            limiter: Timer::new(self.rules.interval_duration_ms as u32, now),
            attempted: 0,
            force_disconnect: false,
            conn_type: ConnType::Unknown,
            version: Version::Unknown,
            uf_or_later: false,
        });
        id
    }

    /// ~Client: leave every channel (announcing to the others) and drop it. The caller closes the stream.
    pub async fn delete_client(&mut self, id: u64) {
        self.leave_all_channels(id, false, false).await;
        self.clients.retain(|c| c.id != id);
    }
}

#[cfg(test)]
mod tests;
