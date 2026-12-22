//! The chat/mail server state: Client and Clientlist (clientlist.cpp), ChatChannel and ChatChannelList
//! (chatchannel.cpp) and the packet writers of database.cpp. Sans-IO: packets go to each client's outbox
//! as (emu opcode name, payload); main.rs moves them onto the reliable stream.
//!
//! C++ pointers become ids: a client is a u64, a channel is a u64. The C++ LinkedList::Insert adds at the
//! head, so `channels` and channel `members` keep the newest first, as the C++ iterates them.

use crate::db::{CharEntry, Db};
use crate::rules::Rules;
use crate::text::*;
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

    // ----- ChatChannelList ---------------------------------------------------------------------

    pub fn is_blocked(&self, name: &[u8]) -> bool {
        !name.is_empty() && self.blocked.iter().any(|b| b == name)
    }

    /// UCSDatabase::CheckChannelNameFilter
    fn passes_name_filter(&self, name: &[u8]) -> bool {
        let n = lower(name);
        !self.filtered.iter().any(|f| contains(&n, &lower(f)))
    }

    pub fn find_channel(&self, name: &[u8]) -> Option<u64> {
        let n = capitalise(name);
        self.channels.iter().find(|c| c.name == n).map(|c| c.id)
    }

    /// SaveChatChannel, including its block list check.
    async fn save_chat_channel(&self, name: &[u8], owner: &[u8], password: &[u8], min_status: u16) {
        if self.is_blocked(name) {
            eq_log::info!(
                "[channel] Channel [{}] already found on the block list, ignoring",
                latin1(name)
            );
            return;
        }
        self.db
            .save_chat_channel(name, owner, password, min_status)
            .await;
    }

    pub async fn create_channel(
        &mut self,
        name: &[u8],
        owner: &[u8],
        password: &[u8],
        permanent: bool,
        min_status: i32,
        save: bool,
    ) -> Option<u64> {
        let max_perm = self.rules.max_permanent_player_channels as u8;
        if !self.rules.channels_ignore_name_filter
            && !self.passes_name_filter(name)
            && owner != SYSTEM_OWNER
        {
            return None;
        }
        if self.is_blocked(name) && owner != SYSTEM_OWNER {
            eq_log::info!(
                "[channel] Channel name [{}] is a reserved/blocked channel name. Channel creation canceled.",
                latin1(name)
            );
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let cname = capitalise(name);
        self.channels.insert(
            0,
            Channel {
                id,
                name: cname.clone(),
                owner: owner.to_vec(),
                password: password.to_vec(),
                permanent,
                moderated: false,
                min_status,
                delete_timer: Timer::new(0, self.now),
                members: vec![],
                moderators: vec![],
                invitees: vec![],
                voiced: vec![],
            },
        );
        if max_perm > 0 && owner != SYSTEM_OWNER && save {
            // C++: count + 1 <= max
            if self.db.current_player_channel_count(owner).await < max_perm as i32 {
                self.db
                    .save_chat_channel(&cname, owner, password, min_status as u16)
                    .await;
            } else {
                eq_log::info!(
                    "[channel] Maximum number of channels [{max_perm}] reached for player [{}]",
                    latin1(owner)
                );
            }
        }
        Some(id)
    }

    pub fn member_count(&self, ch: u64, status: i32) -> i32 {
        let Some(c) = self.chan(ch) else { return 0 };
        c.members
            .iter()
            .filter_map(|m| self.client(*m))
            .filter(|m| !m.hide_me || m.status < status)
            .count() as i32
    }

    /// ChatChannelList::SendAllChannels
    pub fn send_all_channels(&mut self, id: u64) {
        let status = self.status(id);
        if status < self.rules.required_status_list_all {
            self.general(id, b"You do not have permission to list all the channels.");
            return;
        }
        self.general(id, b"All current channels:");
        let mut line = B::new();
        let mut n = 0;
        let mut lines = vec![];
        for c in &self.channels {
            if c.min_status > status {
                continue;
            }
            if n > 0 {
                line.extend_from_slice(b", ");
            }
            line.extend(cat(&[
                &c.name,
                format!("({})", self.member_count(c.id, status)).as_bytes(),
            ]));
            n += 1;
            if n == 6 {
                lines.push(std::mem::take(&mut line));
                n = 0;
            }
        }
        if n > 0 {
            lines.push(line);
        }
        for l in lines {
            self.general(id, &l);
        }
    }

    fn remove_channel(&mut self, ch: u64) {
        self.channels.retain(|c| c.id != ch);
    }

    /// ChatChannel::SetPassword
    async fn channel_set_password(&mut self, ch: u64, pw: &[u8]) {
        let Some(c) = self.chm(ch) else { return };
        c.password = pw.to_vec();
        if c.permanent {
            c.password = remove_apostrophes(&c.password);
            let (n, p) = (c.name.clone(), c.password.clone());
            self.db.set_channel_password(&n, &p).await;
        }
    }

    /// ChatChannel::SetOwner
    async fn channel_set_owner(&mut self, ch: u64, owner: &[u8]) {
        let Some(c) = self.chm(ch) else { return };
        c.owner = owner.to_vec();
        if c.permanent {
            let n = c.name.clone();
            self.db.set_channel_owner(&n, owner).await;
        }
    }

    /// ChatChannel::AddClient
    fn channel_add_client(&mut self, ch: u64, id: u64) {
        let Some(c) = self.chm(ch) else { return };
        c.delete_timer.disable();
        if c.members.contains(&id) {
            return;
        }
        let members = c.members.clone();
        let cname = c.name.clone();
        let (hide, status, name) = match self.client(id) {
            Some(cl) => (cl.hide_me, cl.status, cl.name()),
            None => return,
        };
        for m in members {
            if let Some(mc) = self.cm(m)
                && mc.announce
                && (!hide || mc.status > status)
            {
                mc.send(OP_CHANNEL_ANNOUNCE_JOIN, pkt_announce(&cname, &name));
            }
        }
        if let Some(c) = self.chm(ch) {
            c.members.insert(0, id);
        }
    }

    /// ChatChannel::RemoveClient: false when the channel should be deleted now.
    fn channel_remove_client(&mut self, ch: u64, id: u64) -> bool {
        let (hide, status, name) = match self.client(id) {
            Some(cl) => (cl.hide_me, cl.status, cl.name()),
            None => (false, 0, B::new()),
        };
        let Some(c) = self.chm(ch) else { return false };
        // Fixed vs C++: one that was not in the channel is not announced as leaving. The rest below
        // still runs: an empty channel its owner just made temporary is removed
        let was_member = c.members.contains(&id);
        c.members.retain(|m| *m != id);
        let (members, cname) = (c.members.clone(), c.name.clone());
        let mut left = 0;
        for m in members {
            if let Some(mc) = self.cm(m) {
                left += 1;
                if was_member && mc.announce && (!hide || mc.status > status) {
                    mc.send(OP_CHANNEL_ANNOUNCE_LEAVE, pkt_announce(&cname, &name));
                }
            }
        }
        let (now, delete_minutes) = (self.now, self.rules.delete_timer);
        let Some(c) = self.chm(ch) else { return false };
        if left == 0 && !c.permanent {
            if c.password.is_empty() || delete_minutes == 0 {
                return false;
            }
            c.delete_timer
                .start((delete_minutes as u32).wrapping_mul(60000), now);
        }
        true
    }

    fn send_op_list(&mut self, ch: u64, id: u64) {
        let Some(c) = self.chan(ch) else { return };
        let mut lines = vec![cat(&[
            b"Channel ",
            &c.name,
            b" op-list: (Owner=",
            &c.owner,
            b")",
        ])];
        lines.extend(c.moderators.iter().cloned());
        for l in lines {
            self.general(id, &l);
        }
    }

    /// ChatChannel::SendChannelMembers
    fn send_channel_members(&mut self, ch: u64, id: u64) {
        let status = self.status(id);
        let Some(c) = self.chan(ch) else { return };
        let mut lines = vec![cat(&[
            b"Channel ",
            &c.name,
            format!("({})", self.member_count(ch, status)).as_bytes(),
            b" members:",
        ])];
        let (mut line, mut n) = (B::new(), 0);
        for m in c.members.iter().filter_map(|m| self.client(*m)) {
            // hidden members with status >= the asker's are not listed
            if m.hide_me && m.status >= status {
                continue;
            }
            if n > 0 {
                line.extend_from_slice(b", ");
            }
            line.extend(m.name());
            n += 1;
            if n == 6 {
                lines.push(std::mem::take(&mut line));
                n = 0;
            }
        }
        if n > 0 {
            lines.push(line);
        }
        for l in lines {
            self.general(id, &l);
        }
    }

    /// ChatChannel::SendMessageToChannel
    fn send_message_to_channel(&mut self, ch: u64, msg: &[u8], sender: u64) {
        let Some(c) = self.chan(ch) else { return };
        let (cname, members) = (c.name.clone(), c.members.clone());
        let fq = cat(&[&self.short_name, b".", &self.name(sender)]);
        self.chat_sent = self.chat_sent.wrapping_add(1);
        for m in members {
            if let Some(mc) = self.cm(m) {
                let text = server_to_client_links(mc.version.links(), msg);
                let p = pkt_channel_message(&cname, &fq, &text, mc.uf_or_later);
                mc.send(OP_CHANNEL_MESSAGE, p);
            }
        }
    }

    fn set_moderated(&mut self, ch: u64, on: bool) {
        let Some(c) = self.chm(ch) else { return };
        c.moderated = on;
        let msg = cat(&[
            b"Channel ",
            &c.name,
            if on {
                b" is now moderated."
            } else {
                b" is no longer moderated."
            },
        ]);
        for m in c.members.clone() {
            self.general(m, &msg);
        }
    }

    fn in_channel(&self, ch: u64, id: u64) -> bool {
        self.chan(ch).is_some_and(|c| c.members.contains(&id))
    }

    /// ChatChannelList::AddClientToChannel
    pub async fn add_client_to_channel(
        &mut self,
        channel_name: &[u8],
        id: u64,
        directed: bool,
    ) -> Option<u64> {
        if at(channel_name, 0).is_ascii_digit() {
            self.general(id, b"The channel name can not begin with a number.");
            return None;
        }
        if channel_name.is_empty() {
            return None;
        }
        let colon = find_first_of(channel_name, b":", 0);
        let (name, password) = if colon == NPOS {
            (capitalise(channel_name), B::new())
        } else {
            (
                capitalise(&channel_name[..colon]),
                channel_name[colon + 1..].to_vec(),
            )
        };
        if name.len() > 64 || password.len() > 64 {
            self.general(
                id,
                b"The channel name or password cannot exceed 64 characters.",
            );
            return None;
        }
        let mut ch = self.find_channel(&name);
        if let Some(c) = ch.and_then(|c| self.chan(c))
            && self.is_blocked(channel_name)
            && c.owner != SYSTEM_OWNER
        {
            self.general(id, b"That channel name is blocked by the server operator.");
            return None;
        }
        let owner = self.name(id);
        let permanent = directed && self.rules.max_permanent_player_channels > 0;
        if ch.is_none() {
            ch = self
                .create_channel(&name, &owner, &password, permanent, 0, directed)
                .await;
            if ch.is_none() {
                self.general(id, b"Failed to create new channel with provided name. Possible blocked or reserved channel name.");
                return None;
            }
        }
        let ch = ch?;
        let c = self.chan(ch)?;
        if c.min_status > self.status(id) {
            self.general(
                id,
                &cat(&[
                    b"You do not have the required account status to join channel ",
                    &name,
                ]),
            );
            eq_log::error!(
                "[channel] Client [{}] refused [{}]: insufficient status.",
                latin1(&owner),
                latin1(&name)
            );
            return None;
        }
        if c.members.contains(&id) {
            return None;
        }
        if c.invitees.contains(&owner) {
            self.channel_add_client(ch, id);
            if let Some(c) = self.chm(ch) {
                remove_one(&mut c.invitees, &owner);
            }
            return Some(ch);
        }
        if c.check_password(&password)
            || c.is_owner(&owner)
            || c.is_moderator(&owner)
            || self.is_admin(id)
        {
            self.channel_add_client(ch, id);
            return Some(ch);
        }
        self.general(id, &cat(&[b"Incorrect password for channel ", &name]));
        None
    }

    /// ChatChannelList::RemoveClientFromChannel
    pub async fn remove_client_from_channel(
        &mut self,
        in_name: &[u8],
        id: u64,
        directed: bool,
    ) -> Option<u64> {
        let name = if at(in_name, 0).is_ascii_digit() {
            self.slot_name(id, to_int(in_name))
        } else {
            in_name.to_vec()
        };
        let ch = self.find_channel(&name)?;
        if self.chan(ch)?.owner == self.name(id) && directed {
            self.db.delete_chat_channel(&name).await;
            self.chm(ch)?.permanent = false;
        }
        if !self.channel_remove_client(ch, id) {
            self.remove_channel(ch);
        }
        Some(ch)
    }

    /// ChatChannelList::Process: drop empty password channels whose delete timer ran out.
    pub fn process_channels(&mut self) {
        let now = self.now;
        self.channels
            .retain_mut(|c| !c.delete_timer.check(true, now));
    }

    // ----- Client ------------------------------------------------------------------------------

    pub fn slot_name(&self, id: u64, slot: i32) -> B {
        if !(1..=MAX_JOINED_CHANNELS as i32).contains(&slot) {
            return B::new();
        }
        self.client(id)
            .and_then(|c| c.joined[slot as usize - 1])
            .map(|ch| self.chan_name(ch))
            .unwrap_or_default()
    }

    fn add_to_channel_list(&mut self, id: u64, ch: u64) {
        if let Some(c) = self.cm(id)
            && let Some(slot) = c.joined.iter_mut().find(|s| s.is_none())
        {
            *slot = Some(ch);
        }
    }

    fn remove_from_channel_list(&mut self, id: u64, ch: u64) {
        let Some(c) = self.cm(id) else { return };
        if let Some(i) = c.joined.iter().position(|s| *s == Some(ch)) {
            // shuffle down: the client wants them consecutive
            c.joined.copy_within(i + 1.., i);
            c.joined[MAX_JOINED_CHANNELS - 1] = None;
        }
    }

    fn channel_count(&self, id: u64) -> usize {
        self.client(id)
            .map_or(0, |c| c.joined.iter().flatten().count())
    }

    /// The "Channels: 1=Name(n),..." text and the comma list for OP_Mail.
    fn channel_lists(&self, id: u64) -> (B, B, usize) {
        let status = self.status(id);
        let (mut list, mut msg, mut n) = (B::new(), b"Channels: ".to_vec(), 0);
        let Some(c) = self.client(id) else {
            return (list, msg, 0);
        };
        for (i, ch) in c.joined.iter().enumerate() {
            let Some(ch) = ch else { continue };
            if n > 0 {
                list.push(b',');
                msg.push(b',');
            }
            let name = self.chan_name(*ch);
            list.extend_from_slice(&name);
            msg.extend(cat(&[
                format!("{}=", i + 1).as_bytes(),
                &name,
                format!("({})", self.member_count(*ch, status)).as_bytes(),
            ]));
            n += 1;
        }
        if n == 0 {
            msg = b"You are not on any channels.".to_vec();
        }
        (list, msg, n)
    }

    fn send_joined_lists(&mut self, id: u64) {
        let (list, msg, _) = self.channel_lists(id);
        let mut p = list;
        p.push(0);
        self.send(id, OP_MAIL, p);
        self.general(id, &msg);
    }

    pub fn send_channel_list(&mut self, id: u64) {
        let (_, msg, _) = self.channel_lists(id);
        self.general(id, &msg);
    }

    /// Client::JoinChannels
    pub async fn join_channels(&mut self, id: u64, names: &[u8], directed: bool) {
        let names: B = names
            .iter()
            .map(|&c| if c == b'%' { b'/' } else { c })
            .collect();
        eq_log::info!(
            "[client] [{}] joining channels [{}]",
            latin1(&self.name(id)),
            latin1(&names)
        );
        let mut count = self.channel_count(id);
        let mut cur = find_first_not_of(&names, b" ", 0);
        while cur != NPOS {
            if count == MAX_JOINED_CHANNELS {
                self.general(id, b"You have joined the maximum number of channels. /leave one before trying to join another.");
                break;
            }
            let comma = find_first_of(&names, b", ", cur);
            if comma == NPOS {
                if let Some(ch) = self
                    .add_client_to_channel(&names[cur..], id, directed)
                    .await
                {
                    self.add_to_channel_list(id, ch);
                }
                break;
            }
            if let Some(ch) = self
                .add_client_to_channel(&names[cur..comma], id, directed)
                .await
            {
                self.add_to_channel_list(id, ch);
                count += 1;
            }
            cur = find_first_not_of(&names, b", ", comma);
        }
        self.send_joined_lists(id);
    }

    /// Client::LeaveChannels
    pub async fn leave_channels(&mut self, id: u64, names: &[u8], directed: bool) {
        eq_log::info!(
            "[client] [{}] leaving channels [{}]",
            latin1(&self.name(id)),
            latin1(names)
        );
        let mut cur = 0;
        while cur != NPOS {
            let comma = find_first_of(names, b", ", cur);
            let piece = if comma == NPOS {
                &names[cur.min(names.len())..]
            } else {
                &names[cur..comma]
            };
            if let Some(ch) = self.remove_client_from_channel(piece, id, directed).await {
                self.remove_from_channel_list(id, ch);
            }
            if comma == NPOS {
                break;
            }
            cur = find_first_not_of(names, b", ", comma);
        }
        self.send_joined_lists(id);
    }

    pub async fn leave_all_channels(&mut self, id: u64, send_list: bool, directed: bool) {
        let joined = self.client(id).map(|c| c.joined).unwrap_or_default();
        for (i, ch) in joined.iter().enumerate() {
            let Some(ch) = ch else { continue };
            let name = self.chan_name(*ch);
            // a channel already deleted (the C++ would read a dangling pointer) is not looked up. One
            // that exists may have no name ("join :password" makes it): its member leaves like any other
            if self.chan(*ch).is_some() {
                self.remove_client_from_channel(&name, id, directed).await;
            }
            if let Some(c) = self.cm(id) {
                c.joined[i] = None;
            }
        }
        if send_list {
            self.send_channel_list(id);
        }
    }

    fn process_channel_list(&mut self, id: u64, input: &[u8]) {
        if input.is_empty() {
            self.send_channel_list(id);
            return;
        }
        let name = if input[0].is_ascii_digit() {
            self.slot_name(id, to_int(input))
        } else {
            input.to_vec()
        };
        match self.find_channel(&name) {
            Some(ch) => self.send_channel_members(ch, id),
            None => self.general(id, &cat(&[b"Channel ", input, b" not found."])),
        }
    }

    /// Revoked / karma / level gates shared by both chat paths. True if the message may go on.
    fn may_talk(&mut self, id: u64, channel_name: &[u8]) -> bool {
        let Some(c) = self.client(id) else {
            return false;
        };
        if c.revoked {
            self.general(id, b"You are Revoked, you cannot chat in global channels.");
            return false;
        }
        if channel_name != b"Newplayers"
            && c.karma < self.rules.karma_global_chat_limit as u32
            && c.chars
                .first()
                .is_some_and(|e| e.level < self.rules.global_chat_level_limit)
        {
            self.general(id, b"You are either not high enough level or high enough karma to talk in this channel right now.");
            return false;
        }
        true
    }

    /// The anti-spam / moderation tail shared by SendChannelMessage and SendChannelMessageByNumber.
    /// `shown` is the channel name the C++ prints: as typed for "#name", the stored name for a number.
    fn deliver(&mut self, id: u64, ch: u64, shown: &[u8], msg: &[u8], admin_bypass: bool) {
        let name = self.name(id);
        let Some(c) = self.chan(ch) else { return };
        let allowed = !c.moderated
            || c.has_voice(&name)
            || c.is_owner(&name)
            || c.is_moderator(&name)
            || (admin_bypass && self.is_admin(id));
        if !allowed {
            self.general(
                id,
                &cat(&[
                    b"Channel ",
                    shown,
                    b" is moderated and you have not been granted a voice.",
                ]),
            );
            return;
        }
        if !self.rules.enable_anti_spam {
            self.send_message_to_channel(ch, msg, id);
            return;
        }
        let (now, r) = (self.now, self.rules.clone());
        let Some(cl) = self.cm(id) else { return };
        if cl.limiter.check(false, now) {
            cl.limiter.start(r.interval_duration_ms as u32, now);
            cl.attempted = 0;
        }
        // int + uint32 in the C++
        let mut allowed = (r.minimum_messages_per_interval as u32).wrapping_add(cl.karma) as i32;
        allowed = allowed.min(r.maximum_messages_per_interval);
        if r.min_status_to_bypass_anti_spam <= cl.status {
            allowed = 10000;
        }
        cl.attempted += 1;
        if cl.attempted > allowed {
            if cl.attempted > r.max_messages_before_kick {
                cl.force_disconnect = true;
            }
            let m = format!(
                "You are currently rate limited, you cannot send more messages for {} seconds.",
                (cl.limiter.remaining(now) / 1000) as i32
            );
            cl.general(m.as_bytes());
        } else {
            self.send_message_to_channel(ch, msg, id);
        }
    }

    /// A member, the owner, a moderator or an admin; anyone else only into a channel with no
    /// password whose minimum status they have.
    fn may_post(&self, id: u64, ch: u64) -> bool {
        let name = self.name(id);
        self.chan(ch).is_some_and(|c| {
            c.members.contains(&id)
                || c.is_owner(&name)
                || c.is_moderator(&name)
                || self.is_admin(id)
                || (c.password.is_empty() && c.min_status <= self.status(id))
        })
    }

    /// Client::SendChannelMessage: "#channel text"
    fn send_channel_message(&mut self, id: u64, m: &[u8]) {
        let start = find_first_of(m, b" ", 0);
        if start == NPOS {
            return;
        }
        let name = m[1.min(start)..start].to_vec();
        let ch = self.find_channel(&name);
        if !self.may_talk(id, &name) {
            return;
        }
        // Fixed vs C++: a non-member posts only where it could join without being asked for anything
        if let Some(ch) = ch.filter(|ch| self.may_post(id, *ch)) {
            self.deliver(id, ch, &name, &m[start + 1..], true);
        }
    }

    /// Client::SendChannelMessageByNumber: "3 text"
    pub fn send_channel_message_by_number(&mut self, id: u64, m: &[u8]) {
        let start = find_first_of(m, b" ", 0);
        if start == NPOS {
            return;
        }
        let n = to_int(&m[..start]);
        let ch = if (1..=MAX_JOINED_CHANNELS as i32).contains(&n) {
            self.client(id)
                .and_then(|c| c.joined[n as usize - 1])
                .filter(|ch| self.chan(*ch).is_some())
        } else {
            None
        };
        let Some(ch) = ch else {
            self.general(id, b"Invalid channel name/number specified.");
            return;
        };
        let shown = self.chan_name(ch);
        if !self.may_talk(id, &shown) {
            return;
        }
        self.deliver(id, ch, &shown, &m[start + 1..], false);
    }

    fn toggle_announce(&mut self, id: u64, state: &[u8]) {
        let Some(c) = self.cm(id) else { return };
        c.announce = match state {
            b"" => !c.announce,
            b"on" => true,
            _ => false,
        };
        let m = if c.announce {
            &b"Announcing now on"[..]
        } else {
            b"Announcing now off"
        };
        c.general(m);
    }

    /// "<player> <channel>" as the C++ splits it, with the channel resolved from a slot number.
    /// Err(()) = the syntax message was sent.
    fn player_and_channel(&mut self, id: u64, s: &[u8], syntax: &[u8]) -> Result<(B, B), ()> {
        let ps = find_first_not_of(s, b" ", 0);
        let sp = if ps == NPOS {
            NPOS
        } else {
            find_first_of(s, b" ", ps)
        };
        let cs = if sp == NPOS {
            NPOS
        } else {
            find_first_not_of(s, b" ", sp)
        };
        if cs == NPOS {
            self.general(id, syntax);
            return Err(());
        }
        let player = capitalise(&s[ps..sp]);
        let mut chan = capitalise(&s[cs..]);
        if at(&chan, 0).is_ascii_digit() {
            chan = self.slot_name(id, to_int(&chan));
        }
        Ok((player, chan))
    }

    fn channel_only(&mut self, id: u64, s: &[u8], syntax: &[u8]) -> Option<B> {
        let cs = find_first_not_of(s, b" ", 0);
        if cs == NPOS {
            self.general(id, syntax);
            return None;
        }
        let mut chan = capitalise(&s[cs..]);
        if at(&chan, 0).is_ascii_digit() {
            chan = self.slot_name(id, to_int(&chan));
        }
        Some(chan)
    }

    fn find_or_say(&mut self, id: u64, chan: &[u8]) -> Option<u64> {
        let ch = self.find_channel(chan);
        if ch.is_none() {
            self.general(id, &cat(&[b"Channel ", chan, b" not found."]));
        }
        ch
    }

    fn online(&self, name: &[u8]) -> Option<u64> {
        self.clients.iter().find(|c| c.name() == name).map(|c| c.id)
    }

    /// Client::SetChannelPassword: "<password> <channel>" (password is not capitalised).
    async fn set_channel_password(&mut self, id: u64, s: &[u8]) {
        let syntax = b"Incorrect syntax: /chat password <new password> <channel name>";
        let ps = find_first_not_of(s, b" ", 0);
        let sp = if ps == NPOS {
            NPOS
        } else {
            find_first_of(s, b" ", ps)
        };
        let cs = if sp == NPOS {
            NPOS
        } else {
            find_first_not_of(s, b" ", sp)
        };
        if cs == NPOS {
            self.general(id, syntax);
            return;
        }
        let mut password = s[ps..sp].to_vec();
        let mut chan = s[cs..].to_vec();
        if at(&chan, 0).is_ascii_digit() {
            chan = self.slot_name(id, to_int(&chan));
        }
        let msg = if password.eq_ignore_ascii_case(b"remove") {
            password.clear();
            cat(&[b"Password REMOVED on channel ", &chan])
        } else {
            cat(&[b"Password change on channel ", &chan])
        };
        let Some(ch) = self.find_channel(&chan) else {
            self.general(id, b"Channel not found.");
            return;
        };
        let name = self.name(id);
        let Some(c) = self.chan(ch) else { return };
        if !c.is_owner(&name) && !c.is_moderator(&name) && !self.is_admin(id) {
            self.general(
                id,
                &cat(&[
                    b"You do not own or have moderator rights on channel ",
                    &chan,
                ]),
            );
            return;
        }
        self.channel_set_password(ch, &password).await;
        let Some(c) = self.chan(ch) else { return };
        let (n, o, ms) = (c.name.clone(), c.owner.clone(), c.min_status as u16);
        self.save_chat_channel(&n, &o, &password, ms).await;
        self.general(id, &msg);
    }

    async fn set_channel_owner(&mut self, id: u64, s: &[u8]) {
        let Ok((owner, chan)) = self.player_and_channel(
            id,
            s,
            b"Incorrect syntax: /chat setowner <player> <channel>",
        ) else {
            return;
        };
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        if !self.chan(ch).is_some_and(|c| c.is_owner(&name)) && !self.is_admin(id) {
            self.general(id, &cat(&[b"You do not own channel ", &chan]));
            return;
        }
        if self.db.find_character(&owner).await < 0 {
            self.general(id, &cat(&[b"Player ", &owner, b" does not exist."]));
            return;
        }
        self.channel_set_owner(ch, &owner).await;
        let Some(c) = self.chan(ch) else { return };
        let (n, p, ms) = (c.name.clone(), c.password.clone(), c.min_status as u16);
        self.save_chat_channel(&n, &owner, &p, ms).await;
        if let Some(c) = self.chm(ch) {
            remove_one(&mut c.moderators, &owner);
        }
        self.general(id, b"Channel owner changed.");
    }

    fn op_list(&mut self, id: u64, s: &[u8]) {
        let Some(chan) = self.channel_only(id, s, b"Incorrect syntax: /chat oplist <channel>")
        else {
            return;
        };
        if let Some(ch) = self.find_or_say(id, &chan) {
            self.send_op_list(ch, id);
        }
    }

    fn channel_invite(&mut self, id: u64, s: &[u8]) {
        let Ok((invitee, chan)) =
            self.player_and_channel(id, s, b"Incorrect syntax: /chat invite <player> <channel>")
        else {
            return;
        };
        let Some(target) = self.online(&invitee) else {
            self.general(id, &cat(&[&invitee, b" is not online."]));
            return;
        };
        if target == id {
            self.general(id, b"You cannot invite yourself to a channel.");
            return;
        }
        if !self.client(target).is_some_and(|c| c.allow_invites) {
            self.general(
                id,
                b"That player is not currently accepting channel invitations.",
            );
            return;
        }
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        if !self
            .chan(ch)
            .is_some_and(|c| c.is_owner(&name) || c.is_moderator(&name))
        {
            self.general(
                id,
                &cat(&[
                    b"You do not own or have moderator rights to channel ",
                    &chan,
                ]),
            );
            return;
        }
        if self.in_channel(ch, target) {
            self.general(id, &cat(&[&invitee, b" is already in that channel"]));
            return;
        }
        if let Some(c) = self.chm(ch) {
            add_unique(&mut c.invitees, &invitee);
        }
        self.general(
            target,
            &cat(&[&name, b" has invited you to join channel ", &chan]),
        );
        self.general(
            id,
            &cat(&[
                b"Invitation sent to ",
                &invitee,
                b" to join channel ",
                &chan,
            ]),
        );
    }

    fn channel_moderate(&mut self, id: u64, s: &[u8]) {
        let Some(chan) = self.channel_only(id, s, b"Incorrect syntax: /chat moderate <channel>")
        else {
            return;
        };
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        if !self
            .chan(ch)
            .is_some_and(|c| c.is_owner(&name) || c.is_moderator(&name))
            && !self.is_admin(id)
        {
            self.general(
                id,
                &cat(&[
                    b"You do not own or have moderator rights to channel ",
                    &chan,
                ]),
            );
            return;
        }
        let on = !self.chan(ch).is_some_and(|c| c.moderated);
        self.set_moderated(ch, on);
        if !self.in_channel(ch, id) {
            let m = if on {
                &b" is now moderated."[..]
            } else {
                b" is no longer moderated."
            };
            self.general(id, &cat(&[b"Channel ", &chan, m]));
        }
    }

    async fn channel_grant_moderator(&mut self, id: u64, s: &[u8]) {
        let Ok((who, chan)) =
            self.player_and_channel(id, s, b"Incorrect syntax: /chat grant <player> <channel>")
        else {
            return;
        };
        let target = self.online(&who);
        if target.is_none() && self.db.find_character(&who).await < 0 {
            self.general(id, &cat(&[b"Player ", &who, b" does not exist."]));
            return;
        }
        if target == Some(id) {
            self.general(
                id,
                b"You cannot grant yourself moderator rights to a channel.",
            );
            return;
        }
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        if !self.chan(ch).is_some_and(|c| c.is_owner(&name)) && !self.is_admin(id) {
            self.general(id, &cat(&[b"You do not own channel ", &chan]));
            return;
        }
        let Some(c) = self.chm(ch) else { return };
        let (to_them, to_me) = if c.is_moderator(&who) {
            remove_one(&mut c.moderators, &who);
            (
                cat(&[
                    &name,
                    b" has removed your moderator rights to channel ",
                    &chan,
                ]),
                cat(&[
                    b"Removing moderator rights from ",
                    &who,
                    b" to channel ",
                    &chan,
                ]),
            )
        } else {
            add_unique(&mut c.moderators, &who);
            (
                cat(&[&name, b" has made you a moderator of channel ", &chan]),
                cat(&[&who, b" is now a moderator on channel ", &chan]),
            )
        };
        if let Some(t) = target {
            self.general(t, &to_them);
        }
        self.general(id, &to_me);
    }

    async fn channel_grant_voice(&mut self, id: u64, s: &[u8]) {
        let Ok((who, chan)) =
            self.player_and_channel(id, s, b"Incorrect syntax: /chat voice <player> <channel>")
        else {
            return;
        };
        let target = self.online(&who);
        if target.is_none() && self.db.find_character(&who).await < 0 {
            self.general(id, &cat(&[b"Player ", &who, b" does not exist."]));
            return;
        }
        if target == Some(id) {
            self.general(id, b"You cannot grant yourself voice to a channel.");
            return;
        }
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        if !self
            .chan(ch)
            .is_some_and(|c| c.is_owner(&name) || c.is_moderator(&name))
            && !self.is_admin(id)
        {
            self.general(
                id,
                &cat(&[
                    b"You do not own or have moderator rights to channel ",
                    &chan,
                ]),
            );
            return;
        }
        let tname = target.map(|t| self.name(t));
        if let (Some(t), Some(c)) = (&tname, self.chan(ch))
            && (c.is_owner(t) || c.is_moderator(t))
        {
            self.general(
                id,
                b"The channel owner and moderators automatically have voice.",
            );
            return;
        }
        let Some(c) = self.chm(ch) else { return };
        let (to_them, to_me) = if c.has_voice(&who) {
            remove_one(&mut c.voiced, &who);
            (
                cat(&[&name, b" has removed your voice rights to channel ", &chan]),
                cat(&[b"Removing voice from ", &who, b" in channel ", &chan]),
            )
        } else {
            add_unique(&mut c.voiced, &who);
            (
                cat(&[&name, b" has given you voice in channel ", &chan]),
                cat(&[&who, b" now has voice in channel ", &chan]),
            )
        };
        if let Some(t) = target {
            self.general(t, &to_them);
        }
        self.general(id, &to_me);
    }

    async fn channel_kick(&mut self, id: u64, s: &[u8]) {
        let Ok((who, chan)) =
            self.player_and_channel(id, s, b"Incorrect syntax: /chat kick <player> <channel>")
        else {
            return;
        };
        let Some(target) = self.online(&who) else {
            self.general(id, &cat(&[b"Player ", &who, b" is not online."]));
            return;
        };
        if target == id {
            self.general(id, b"You cannot kick yourself out of a channel.");
            return;
        }
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        let Some(c) = self.chan(ch) else { return };
        if !c.is_owner(&name) && !c.is_moderator(&name) && !self.is_admin(id) {
            self.general(
                id,
                &cat(&[
                    b"You do not own or have moderator rights to channel ",
                    &chan,
                ]),
            );
            return;
        }
        if c.is_owner(&self.name(target)) {
            self.general(id, b"You cannot kick the owner out of the channel.");
            return;
        }
        if c.is_moderator(&who) && !c.is_owner(&name) {
            self.general(
                id,
                b"Only the channel owner can kick a moderator out of the channel.",
            );
            return;
        }
        if c.is_moderator(&who) {
            if let Some(c) = self.chm(ch) {
                remove_one(&mut c.moderators, &who);
            }
            self.general(
                target,
                &cat(&[
                    &name,
                    b" has removed your moderator rights to channel ",
                    &chan,
                ]),
            );
            self.general(
                id,
                &cat(&[
                    b"Removing moderator rights from ",
                    &who,
                    b" to channel ",
                    &chan,
                ]),
            );
        }
        self.general(
            target,
            &cat(&[&name, b" has kicked you from channel ", &chan]),
        );
        self.general(id, &cat(&[b"Kicked ", &who, b" from channel ", &chan]));
        self.leave_channels(target, &chan, false).await;
    }

    fn toggle_invites(&mut self, id: u64) {
        let Some(c) = self.cm(id) else { return };
        c.allow_invites = !c.allow_invites;
        let m = if c.allow_invites {
            &b"You will now receive channel invitations."[..]
        } else {
            b"You will no longer receive channel invitations."
        };
        c.general(m);
    }

    fn send_help(&mut self, id: u64) {
        for l in [
            &b"Chat Channel Commands:"[..],
            b"/join, /leave, /leaveall, /list, /announce, /autojoin, ;set",
            b";oplist, ;grant, ;invite, ;kick, ;moderate, ;password, ;voice",
            b";setowner, ;toggleinvites",
        ] {
            self.general(id, l);
        }
    }

    fn send_uptime(&mut self, id: u64) {
        let mut ms = self.now;
        let d = ms / 86400000;
        ms -= d * 86400000;
        let h = ms / 3600000;
        ms -= h * 3600000;
        let m = ms / 60000;
        ms -= m * 60000;
        let s = ms / 1000;
        self.general(
            id,
            format!("UCS has been up for {d:02}d {h:02}h {m:02}m {s:02}s").as_bytes(),
        );
        let m = format!(
            "Chat Messages Sent: {}, Mail Messages Sent: {}",
            self.chat_sent, self.mail_sent
        );
        self.general(id, m.as_bytes());
    }

    /// Client::AccountUpdate: refresh status/hideme/karma/revoked once a minute.
    pub async fn account_update(&mut self, id: u64) {
        let now = self.now;
        let Some(c) = self.cm(id) else { return };
        if c.account_timer.check(false, now) {
            c.account_timer.start(60000, now);
            self.get_account_status(id).await;
        }
    }

    async fn get_account_status(&mut self, id: u64) {
        let Some(acc) = self.client(id).map(|c| c.account_id) else {
            return;
        };
        if let Some(st) = self.db.get_account_status(acc).await
            && let Some(c) = self.cm(id)
        {
            c.status = st.status;
            c.hide_me = st.hide_me;
            c.karma = st.karma;
            c.revoked = st.revoked;
        }
    }

    pub fn send_keepalive(&mut self, id: u64) {
        self.send(id, OP_SESSION_READY, B::new());
    }

    fn send_mailboxes(&mut self, id: u64) {
        let prefix = self.mail_prefix();
        let Some(c) = self.cm(id) else { return };
        let boxes: Vec<B> = c.chars.iter().map(|e| cat(&[&prefix, &e.name])).collect();
        let p = pkt_mailboxes(&join(&boxes, b","), boxes.len() as u32);
        c.send(OP_MAIL_LOGIN, p);
    }

    async fn send_friends(&mut self, id: u64) {
        let Some(char_id) = self.client(id).map(Client::char_id) else {
            return;
        };
        let (friends, ignorees) = self.db.friends_and_ignore(char_id).await;
        let prefix = self.mail_prefix();
        let Some(c) = self.cm(id) else { return };
        for f in friends {
            c.send(OP_BUDDY, pkt_sub_name(1, &f, f.len()));
        }
        for i in ignorees {
            let n = cat(&[&prefix, &i]);
            c.send(OP_IGNORE, pkt_sub_name(0, &n, n.len()));
        }
    }

    /// Clientlist::IsCharacterOnline: the mail connection to notify for this character, if any.
    fn mail_recipient_online(&self, name: &[u8]) -> Option<u64> {
        self.clients
            .iter()
            .filter(|c| c.is_mail_connection())
            .find(|c| {
                let n = c.mailbox_number_of(name);
                n == 0 || n == c.mailbox as i32
            })
            .map(|c| c.id)
    }

    fn change_mailbox(&mut self, id: u64, n: i32) {
        let Some(c) = self.cm(id) else { return };
        // Fixed vs C++: a number with no mailbox behind it left the sender of mail without a name
        if n as usize >= c.chars.len() {
            return;
        }
        c.mailbox = n as u32;
        eq_log::info!("[client] New mailbox is [{}]", latin1(&c.mailbox_name()));
        c.send(OP_MAILBOX_CHANGE, pkt_mailbox_change(n));
    }

    /// Clientlist::CheckForStaleConnections: drop older connections of the same name and type.
    /// The C++ skips the element after each erase (and can step past end()); we drop them all.
    async fn check_for_stale_connections(&mut self, id: u64) {
        let Some(c) = self.client(id) else { return };
        let (name, t) = (c.name(), c.conn_type);
        let old: Vec<u64> = self
            .clients
            .iter()
            .filter(|o| o.id != id && o.name() == name && o.conn_type == t)
            .map(|o| o.id)
            .collect();
        for o in old {
            eq_log::info!("[client] Removing old connection for [{}]", latin1(&name));
            self.delete_client(o).await;
        }
    }

    // ----- Mail (database.cpp senders) -----------------------------------------------------------

    async fn send_headers(&mut self, id: u64) {
        let Some(c) = self.client(id) else { return };
        let (mbox, mbn) = (c.mailbox_name(), c.mailbox as i32);
        let char_id = self.db.find_character(&mbox).await;
        if char_id <= 0 {
            return;
        }
        let Some(rows) = self.db.mail_headers(char_id).await else {
            return;
        };
        let prefix = self.mail_prefix();
        let Some(c) = self.cm(id) else { return };
        c.send(OP_MAIL_HEADER_COUNT, pkt_header_count(mbn, rows.len()));
        for (i, r) in rows.iter().enumerate() {
            c.send(OP_MAIL_HEADER, pkt_header(mbn, i, r, &prefix));
        }
    }

    async fn send_body(&mut self, id: u64, msg: i32) {
        let Some(c) = self.client(id) else { return };
        let (mbox, mbn) = (c.mailbox_name(), c.mailbox as i32);
        let char_id = self.db.find_character(&mbox).await;
        if char_id <= 0 {
            return;
        }
        if let Some(row) = self.db.mail_body(char_id, msg).await {
            self.send(id, OP_MAIL_SEND_BODY, pkt_body(mbn, &row));
        }
    }

    /// UCSDatabase::SendMail. `mailed` holds the characters this message already went to: a
    /// recipient that resolves to one of them gets nothing more.
    pub async fn send_mail(
        &mut self,
        recipient: &[u8],
        from: &[u8],
        subject: &[u8],
        body: &[u8],
        to: &[u8],
        mailed: &mut HashSet<i32>,
    ) -> bool {
        let p = find_last_of(recipient, b".");
        let name = capitalise(if p == NPOS {
            recipient
        } else {
            &recipient[p + 1..]
        });
        let char_id = self.db.find_character(&name).await;
        eq_log::info!(
            "[mail] SendMail: CharacterID for recipient [{}] is [{char_id}]",
            latin1(&name)
        );
        if char_id <= 0 {
            return false;
        }
        // by id, not name: the database compares names ignoring case and trailing spaces
        if !mailed.insert(char_id) {
            return true;
        }
        let Some(msg_id) = self.db.insert_mail(char_id, from, subject, body, to).await else {
            return false;
        };
        eq_log::info!(
            "[mail] MessageID [{msg_id}] generated, from [{}], to [{}]",
            latin1(from),
            latin1(recipient)
        );
        if let Some(cid) = self.mail_recipient_online(&name) {
            let fq = cat(&[&self.mail_prefix(), from]);
            let ts = crate::db::unix_now();
            if let Some(c) = self.cm(cid) {
                let mbn = c.mailbox_number_of(&name);
                c.send(
                    OP_MAIL_NEW,
                    pkt_mail_new(mbn, subject, &fq, msg_id as i32, ts),
                );
            }
        }
        self.mail_sent = self.mail_sent.wrapping_add(1);
        true
    }

    /// ProcessMailTo (clientlist.cpp)
    async fn process_mail_to(&mut self, id: u64, m: &[u8]) {
        let Some((recips, subject, body)) = split_mail_to(m) else {
            return;
        };
        let Some(mut list) = parse_recipients(&recips) else {
            return;
        };
        let prefix = self.mail_prefix();
        let (mut to, mut visible) = (B::new(), 0);
        for r in list.iter_mut() {
            if at(r, 0) == b'-' {
                r.remove(0);
            } else {
                if visible > 0 {
                    to.extend_from_slice(b", ");
                }
                visible += 1;
                to.extend(cat(&[&prefix, r]));
            }
        }
        if visible == 0 {
            to = b"<UNDISCLOSED RECIPIENTS>".to_vec();
        }
        let from = self
            .client(id)
            .map(Client::mailbox_name)
            .unwrap_or_default();
        let mut ok = true;
        let mut mailed = HashSet::new();
        for r in &list {
            if !self
                .send_mail(r, &from, &subject, &body, &to, &mut mailed)
                .await
            {
                eq_log::error!(
                    "[mail] Failed in SendMail([{}], [{}], [{}])",
                    latin1(r),
                    latin1(&from),
                    latin1(&subject)
                );
                self.send(
                    id,
                    OP_MAIL_DELIVERY_STATUS,
                    pkt_delivery_failed(r, &subject),
                );
                ok = false;
            }
        }
        if ok {
            self.send(id, OP_MAIL_DELIVERY_STATUS, pkt_delivery_ok());
        }
    }

    /// ProcessSetMessageStatus: "R|T|<other> id id ..." (ids are scanned from the first 1-9 digit).
    async fn process_set_message_status(&self, id: u64, s: &[u8]) {
        let status = match at(s, 0) {
            b'R' => 3,
            b'T' => 4,
            _ => 0,
        };
        let mut ids = vec![];
        let mut start = find_first_of(s, b"123456789", 0);
        while start != NPOS {
            let end = find_first_of(s, b" ", start);
            if end == NPOS {
                ids.push(to_int(&s[start..]));
                break;
            }
            ids.push(to_int(&s[start..end]));
            start = find_first_of(s, b"123456789", end);
        }
        let owners: Vec<i32> = self
            .client(id)
            .map(|c| c.chars.iter().map(|e| e.id).collect())
            .unwrap_or_default();
        self.db.set_message_status(&ids, status, &owners).await;
    }

    async fn command_buddy(&mut self, id: u64, buddy: &[u8]) {
        self.general(id, b"Buddy list modified");
        let char_id = self.client(id).map_or(0, Client::char_id);
        if at(buddy, 0) == b'-' && !buddy.is_empty() {
            self.send(id, OP_BUDDY, pkt_sub_name(0, &buddy[1..], buddy.len()));
            self.db
                .remove_friend_or_ignore(char_id, 1, &buddy[1..])
                .await;
        } else {
            self.send(id, OP_BUDDY, pkt_sub_name(1, buddy, buddy.len()));
            self.db.add_friend_or_ignore(char_id, 1, buddy).await;
        }
    }

    async fn command_ignore(&mut self, id: u64, ignoree: &[u8]) {
        self.general(id, b"Ignore list modified");
        let char_id = self.client(id).map_or(0, Client::char_id);
        let (sub, name) = if at(ignoree, 0) == b'-' && !ignoree.is_empty() {
            let ig = &ignoree[1..];
            let p = find_last_of(ig, b".");
            self.db
                .remove_friend_or_ignore(char_id, 0, if p == NPOS { ig } else { &ig[p + 1..] })
                .await;
            (1, ig.to_vec())
        } else {
            self.db.add_friend_or_ignore(char_id, 0, ignoree).await;
            (0, cat(&[b"SOE.EQ.", &self.short_name, b".", ignoree]))
        };
        self.send(id, OP_IGNORE, pkt_sub_name(sub, &name, name.len()));
    }

    // ----- Clientlist ------------------------------------------------------------------------------

    /// One app packet from a client (Clientlist::Process switch). Returns false when the key was bad
    /// and the connection must be dropped.
    pub async fn handle_packet(&mut self, id: u64, op: &str, p: &[u8]) -> bool {
        match op {
            OP_MAIL_LOGIN => self.mail_login(id, p).await,
            OP_MAIL => {
                // Fixed vs C++ (which runs the command for a connection that never logged in: mail
                // from a nameless sender to any character, channel commands for nobody). A client
                // sends its login first; one that has no character after it is dropped.
                if self.client(id).is_none_or(|c| c.chars.is_empty()) {
                    eq_log::info!("[client] A command before the login, closing connection.");
                    return false;
                }
                let cmd = cstr(p.get(1..).unwrap_or_default()).to_vec();
                if !cmd.is_empty() {
                    let directed = contains(&lower(&cmd), b"leave");
                    self.process_command(id, &cmd, directed).await;
                }
                true
            }
            _ => {
                eq_log::info!("[client] Unhandled chat opcode {op}");
                true
            }
        }
    }

    async fn mail_login(&mut self, id: u64, p: &[u8]) -> bool {
        let buf = p.get(1..).unwrap_or_default();
        let mailbox = cstr(buf).to_vec();
        let rest = buf.get(mailbox.len() + 1..).unwrap_or_default();
        if cstr(rest).len() != 9 {
            eq_log::info!(
                "[client] Mail key is the wrong size. Version of world incompatible with UCS."
            );
            return false;
        }
        if let Some(c) = self.cm(id) {
            c.set_connection_type(rest[0]);
        }
        let key = cstr(&rest[1..]).to_vec();
        let lp = find_last_of(&mailbox, b".");
        let name = if lp == NPOS {
            mailbox.clone()
        } else {
            mailbox[lp + 1..].to_vec()
        };
        eq_log::info!(
            "[client] Received login for user [{}] with key [{}]",
            latin1(&mailbox),
            latin1(&key)
        );
        let ip = self.client(id).map_or(0, |c| c.ip);
        if !self
            .db
            .verify_mail_key(&name, ip, &key, self.rules.enable_mail_key_ip_verification)
            .await
        {
            eq_log::info!(
                "[client] Chat Key for [{}] does not match, closing connection.",
                latin1(&mailbox)
            );
            return false;
        }
        let (account, chars) = self.db.find_account(&name).await;
        if let Some(c) = self.cm(id) {
            c.chars = chars;
            c.account_id = account;
            // a second login is another list of characters: the mailbox number of the first means nothing
            c.mailbox = 0;
        }
        self.get_account_status(id).await;
        if self
            .client(id)
            .is_some_and(|c| c.conn_type == ConnType::Combined)
        {
            self.send_friends(id).await;
        }
        self.send_mailboxes(id);
        self.check_for_stale_connections(id).await;
        true
    }

    /// Clientlist::ProcessOPMailCommand
    pub async fn process_command(&mut self, id: u64, cmd: &[u8], directed: bool) {
        if cmd.is_empty() {
            return;
        }
        if cmd[0].is_ascii_digit() {
            self.send_channel_message_by_number(id, cmd);
            return;
        }
        if cmd[0] == b'#' {
            self.send_channel_message(id, cmd);
            return;
        }
        let sp = find_first_of(cmd, b" ", 0);
        let (command, mut params) = if sp == NPOS {
            (cmd.to_vec(), B::new())
        } else {
            let ps = find_first_not_of(cmd, b" ", sp);
            (
                cmd[..sp].to_vec(),
                if ps == NPOS {
                    B::new()
                } else {
                    cmd[ps..].to_vec()
                },
            )
        };
        let code = COMMANDS
            .iter()
            .position(|c| c.as_bytes().eq_ignore_ascii_case(&command));
        match code.map(|i| COMMANDS[i]) {
            Some("join") => {
                if !directed {
                    let saved = self.db.current_player_channels(&self.name(id)).await;
                    if !saved.is_empty() {
                        params.extend(cat(&[b", ", &join(&saved, b", ")]));
                    }
                    params = remove_duplicate_channels(&params);
                }
                self.join_channels(id, &params, directed).await;
            }
            Some("leaveall") => self.leave_all_channels(id, true, true).await,
            Some("leave") => self.leave_channels(id, &params, directed).await,
            Some("listall") => self.send_all_channels(id),
            Some("list") => self.process_channel_list(id, &params),
            Some("set") => {
                self.leave_all_channels(id, false, false).await;
                self.join_channels(id, &params, directed).await;
            }
            Some("announce") => self.toggle_announce(id, &params),
            Some("setowner") => self.set_channel_owner(id, &params).await,
            Some("oplist") => self.op_list(id, &params),
            Some("invite") => self.channel_invite(id, &params),
            Some("grant") => self.channel_grant_moderator(id, &params).await,
            Some("moderate") => self.channel_moderate(id, &params),
            Some("voice") => self.channel_grant_voice(id, &params).await,
            Some("kick") => self.channel_kick(id, &params).await,
            Some("password") => self.set_channel_password(id, &params).await,
            Some("toggleinvites") => self.toggle_invites(id),
            Some("afk") | Some("setmailforwarding") => {}
            Some("uptime") => self.send_uptime(id),
            Some("getheaders") => self.send_headers(id).await,
            Some("getbody") => self.send_body(id, to_int(&params)).await,
            Some("mailto") => self.process_mail_to(id, &params).await,
            Some("setmessagestatus") => {
                eq_log::info!("[mail] Set Message Status, Params: [{}]", latin1(&params));
                self.process_set_message_status(id, &params).await;
            }
            Some("selectmailbox") => {
                // the C++ substr(npos) throws when there is no digit; we ignore the command
                let n = find_first_of(&params, b"0123456789", 0);
                if n != NPOS {
                    self.change_mailbox(id, to_int(&params[n..]));
                }
            }
            Some("buddy") => self.command_buddy(id, &remove_apostrophes(&params)).await,
            Some("ignoreplayer") => self.command_ignore(id, &remove_apostrophes(&params)).await,
            _ => {
                self.send_help(id);
                eq_log::info!("[client] Unhandled OP_Mail command: [{}]", latin1(cmd));
            }
        }
    }

    /// ServerOP_UCSMessage from world: from\0message\0
    pub async fn world_ucs_message(&mut self, p: &[u8]) {
        let from = cstr(p).to_vec();
        let msg = cstr(p.get(from.len() + 1..).unwrap_or_default()).to_vec();
        eq_log::info!(
            "[world] Player: [{}], Sent Message: [{}]",
            latin1(&from),
            latin1(&msg)
        );
        let c = self.online(&from);
        if msg.len() < 2 {
            return;
        }
        let Some(c) = c else {
            eq_log::info!("[world] Client not found");
            return;
        };
        if msg[0] == b';' {
            let v = self.client(c).map_or(Version::Unknown, |c| c.version);
            let m = client_to_server_links(v.links(), &msg[1..]);
            self.send_channel_message_by_number(c, &m);
        } else if msg[0] == b'[' {
            self.process_command(c, &msg[1..], true).await;
        }
    }

    /// ServerOP_UCSMailMessage from world: ServerMailMessageHeader_Struct {from[64], to[64], subject[128], message[]}
    pub async fn world_mail_message(&mut self, p: &[u8]) {
        if p.len() < 256 {
            eq_log::info!(
                "[world] short ServerOP_UCSMailMessage ({} bytes), ignored",
                p.len()
            );
            return;
        }
        let (from, to, subject, msg) = (
            cstr(&p[..64]),
            cstr(&p[64..128]),
            cstr(&p[128..256]),
            cstr(&p[256..]),
        );
        let recipient = cat(&[b"SOE.EQ.", &self.short_name, b".", to]);
        self.send_mail(&recipient, from, subject, msg, b"", &mut HashSet::new())
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ucs() -> Ucs {
        Ucs::new(Rules::default(), Db::none(), b"devsrv")
    }

    fn login(u: &mut Ucs, name: &str, status: i32) -> u64 {
        let id = u.new_client(0x0100007f);
        let c = u.cm(id).unwrap();
        c.chars = vec![CharEntry {
            id: 1,
            name: name.as_bytes().to_vec(),
            level: 50,
        }];
        c.status = status;
        c.karma = 100;
        c.set_connection_type(b'G');
        id
    }

    fn texts(u: &mut Ucs, id: u64) -> Vec<String> {
        let c = u.cm(id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_CHANNEL_MESSAGE)
            .map(|(_, p)| latin1(cstr(&p[2..])))
            .collect()
    }

    fn drain(u: &mut Ucs, id: u64) -> Vec<(&'static str, B)> {
        std::mem::take(&mut u.cm(id).unwrap().outbox)
    }

    fn clear(u: &mut Ucs, ids: &[u64]) {
        for id in ids {
            drain(u, *id);
        }
    }

    #[test]
    fn packet_sizes_match_cpp_allocations() {
        assert_eq!(pkt_general(b"hi"), b"\0\0hi\0");
        let m = pkt_channel_message(b"Chan", b"devsrv.Bob", b"yo", true);
        assert_eq!(m.len(), 4 + 2 + 10 + 3 + 8);
        assert_eq!(m, b"Chan\0devsrv.Bob\0yo\0SPAM:0:\0");
        assert_eq!(pkt_channel_message(b"C", b"S", b"M", false), b"C\0S\0M\0");
        assert_eq!(pkt_announce(b"C", b"Bob"), b"C\0Bob\0");
        let mb = pkt_mailboxes(b"SOE.EQ.x.A,SOE.EQ.x.B", 2);
        assert_eq!(mb.len(), 10 + 21 + 1);
        assert_eq!(&mb[..9], &[1, 2, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&mb[mb.len() - 2..], &[0, 0]);
        let f = pkt_delivery_failed(b"Bob", b"Hi");
        assert_eq!(f.len(), 10 + 3 + 2);
        assert_eq!(f, b"1\0\x20Bob\0Hi\x000\0\x37\x32\0");
        assert_eq!(pkt_delivery_ok(), b"1\0\0test\x001\0");
        // buddy removal: sized by "-Bob" so one zero pad byte trails
        assert_eq!(pkt_sub_name(0, b"Bob", 4), b"\0Bob\0\0");
        assert_eq!(pkt_sub_name(1, b"Bob", 3), b"\x01Bob\0");
        // MailNew: 8 + lengths fits a 1 digit mailbox exactly
        let n = pkt_mail_new(0, b"Subj", b"SOE.EQ.x.Al", 12, 1700000000);
        assert_eq!(n.len(), 8 + 2 + 10 + 11 + 4);
        assert_eq!(n, b"0\x0012\x001700000000\x001\0SOE.EQ.x.Al\0Subj\0");
        // a 3 digit mailbox overruns the C++ buffer; the sent size stays the allocation
        assert_eq!(pkt_mail_new(100, b"S", b"F", 1, 1).len(), 8 + 1 + 1 + 1 + 1);
        // a time past 2038-01-19 is sent as is, not wrapped to 32 bits
        assert_eq!(
            pkt_mail_new(0, b"S", b"F", 1, 2_200_000_000),
            b"0\x001\x002200000000\x001\0F\0S\0"
        );
        assert_eq!(pkt_mailbox_change(3), b"3\0");
        assert_eq!(pkt_header_count(0, 2), b"0\x0025015275\x001\x002\0");
        let row = [
            b"7".to_vec(),
            b"1700000000".to_vec(),
            b"Al".to_vec(),
            b"Hello".to_vec(),
            b"1".to_vec(),
        ];
        assert_eq!(
            pkt_header(0, 0, &row, b"SOE.EQ.x."),
            b"0\x0025015275\x000\x007\x001700000000\x001\0SOE.EQ.x.Al\0Hello\0"
        );
        let body = pkt_body(
            0,
            &[b"7".to_vec(), b"text".to_vec(), b"SOE.EQ.x.Bo".to_vec()],
        );
        assert_eq!(body.len(), 12 + 1 + 4 + 11);
        assert_eq!(body, b"0\x007\0text\x001\0\0\x0aTO:SOE.EQ.x.Bo\x0a");
    }

    #[test]
    fn recipients_parse_like_cpp_comment() {
        let s = b"Baalinor <SOE.EQ.BTG2.Baalinor>, -Friends <SOE.EQ.BTG2.Playedtest SOE.EQ.BTG2.Dyetest>, Guild <SOE.EQ.BTG2.Dsfvxcbcx SOE.EQ.BTG2.Necronor>, SOE.EQ.BTG2.luccerathe, SOE.EQ.BTG2.codsas";
        let r: Vec<String> = parse_recipients(s)
            .unwrap()
            .iter()
            .map(|b| latin1(b))
            .collect();
        assert_eq!(
            r,
            [
                "-Dyetest",
                "-Playedtest",
                "Baalinor",
                "Codsas",
                "Dsfvxcbcx",
                "Luccerathe",
                "Necronor"
            ]
        );
        // duplicates collapse; names without a period are not capitalised
        assert_eq!(
            parse_recipients(b"bob, SOE.EQ.x.BOB, SOE.EQ.x.bob").unwrap(),
            vec![b"Bob".to_vec(), b"bob".to_vec()]
        );
        // a trailing comma makes the C++ substr throw
        assert_eq!(parse_recipients(b"a,"), None);
        assert_eq!(
            parse_recipients(b"a, "),
            Some(vec![b"".to_vec(), b"a".to_vec()])
        );
    }

    #[test]
    fn mail_to_split() {
        let (r, s, b) = split_mail_to(b"\"SOE.EQ.x.Bob\" \"Two words\" the body").unwrap();
        assert_eq!(
            (r, s, b),
            (
                b"SOE.EQ.x.Bob".to_vec(),
                b"Two words".to_vec(),
                b"the body".to_vec()
            )
        );
        let (_, s, b) = split_mail_to(b"\"Bob\" Subj body text").unwrap();
        assert_eq!((s, b), (b"Subj".to_vec(), b"body text".to_vec()));
        // no space after the subject: SubjectEnd = npos + 1 = 0, so the body is the whole text
        let (_, s, b) = split_mail_to(b"\"Bob\" Subj").unwrap();
        assert_eq!((s, b), (b"Subj".to_vec(), b"\"Bob\" Subj".to_vec()));
        // no quotes at all: npos arithmetic wraps; with nothing after it substr throws
        assert_eq!(split_mail_to(b""), None);
        assert!(split_mail_to(b"xy").is_some());
    }

    #[test]
    fn duplicate_channels_removed() {
        assert_eq!(remove_duplicate_channels(b"a, b, a, c, b"), b"a, b, c");
        assert_eq!(remove_duplicate_channels(b""), b"");
    }

    /// "join :password" makes a channel without a name. Leaving it took the name for a deleted
    /// channel's: the member stayed on its list for good, and the channel was never deleted.
    #[tokio::test]
    async fn a_channel_without_a_name_loses_its_member_like_any_other() {
        let mut u = ucs();
        let a = login(&mut u, "Alice", 0);
        u.process_command(a, b"join :pw", false).await;
        let ch = u.find_channel(b"").expect("the channel without a name");
        assert_eq!(u.chan(ch).unwrap().members, [a]);
        u.delete_client(a).await;
        assert!(u.chan(ch).is_none_or(|c| c.members.is_empty()));
    }

    #[tokio::test]
    async fn join_list_leave_flow() {
        let mut u = ucs();
        let a = login(&mut u, "Alice", 0);
        let b = login(&mut u, "Bob", 0);
        u.process_command(a, b"join general, trade:pw", false).await;
        let out = drain(&mut u, a);
        assert_eq!(out[0], (OP_MAIL, b"General,Trade\0".to_vec()));
        assert_eq!(
            latin1(cstr(&out[1].1[2..])),
            "Channels: 1=General(1),2=Trade(1)"
        );
        // newest first in the channel list
        assert_eq!(
            u.channels
                .iter()
                .map(|c| latin1(&c.name))
                .collect::<Vec<_>>(),
            ["Trade", "General"]
        );
        // Bob needs the password
        u.process_command(b, b"join trade", false).await;
        assert!(texts(&mut u, b).contains(&"Incorrect password for channel Trade".to_string()));
        u.process_command(b, b"join TRADE:pw", false).await;
        assert_eq!(texts(&mut u, b), ["Channels: 1=Trade(2)"]);
        // announce on: Alice sees Bob leave
        u.process_command(a, b"announce", false).await;
        assert_eq!(texts(&mut u, a), ["Announcing now on"]);
        u.process_command(b, b"leave trade", true).await;
        let out = drain(&mut u, a);
        assert_eq!(
            out,
            vec![(OP_CHANNEL_ANNOUNCE_LEAVE, b"Trade\0Bob\0".to_vec())]
        );
        // member listing by slot number
        u.process_command(a, b"list 1", false).await;
        assert_eq!(texts(&mut u, a), ["Channel General(1) members:", "Alice"]);
        u.process_command(a, b"list nope", false).await;
        assert_eq!(texts(&mut u, a), ["Channel nope not found."]);
        // leaving shuffles slots down; empty passwordless temp channel is deleted
        u.process_command(a, b"leave 1", true).await;
        assert_eq!(u.client(a).unwrap().joined()[0], u.find_channel(b"trade"));
        assert!(u.find_channel(b"general").is_none());
        // the last member leaving a password channel starts its delete timer (Channels:DeleteTimer)
        u.process_command(a, b"leave trade", true).await;
        assert!(u.find_channel(b"trade").is_some());
        u.now = 1440 * 60000 + 1;
        u.process_channels();
        assert!(u.find_channel(b"trade").is_none());
    }

    #[tokio::test]
    async fn join_rules() {
        let mut u = ucs();
        let a = login(&mut u, "Alice", 0);
        u.process_command(a, b"join 9lives", false).await;
        assert!(
            texts(&mut u, a).contains(&"The channel name can not begin with a number.".to_string())
        );
        let long = "x".repeat(65);
        u.process_command(a, format!("join {long}").as_bytes(), false)
            .await;
        assert!(
            texts(&mut u, a)
                .contains(&"The channel name or password cannot exceed 64 characters.".to_string())
        );
        u.filtered = vec![b"badword".to_vec()];
        u.process_command(a, b"join myBADWORDchan", false).await;
        assert!(
            texts(&mut u, a)
                .iter()
                .any(|t| t.starts_with("Failed to create new channel"))
        );
        u.blocked = vec![b"Reserved".to_vec()];
        u.process_command(a, b"join Reserved", false).await;
        assert!(
            texts(&mut u, a)
                .iter()
                .any(|t| t.starts_with("Failed to create new channel"))
        );
        // a system channel with a blocked name can still be joined... unless the typed name is on the list
        u.create_channel(b"Reserved", SYSTEM_OWNER, b"", true, 0, false)
            .await;
        u.process_command(a, b"join reserved", false).await;
        assert_eq!(texts(&mut u, a), ["Channels: 1=Reserved(1)"]);
        u.create_channel(b"Staff", SYSTEM_OWNER, b"", true, 100, false)
            .await;
        u.process_command(a, b"join staff", false).await;
        assert!(texts(&mut u, a).contains(
            &"You do not have the required account status to join channel Staff".to_string()
        ));
        for i in 0..12 {
            u.process_command(a, format!("join c{i}").as_bytes(), false)
                .await;
        }
        assert_eq!(u.channel_count(a), MAX_JOINED_CHANNELS);
        assert!(
            texts(&mut u, a)
                .iter()
                .any(|t| t.starts_with("You have joined the maximum number of channels."))
        );
    }

    #[tokio::test]
    async fn moderation_voice_kick_invite() {
        let mut u = ucs();
        let a = login(&mut u, "Alice", 0);
        let b = login(&mut u, "Bob", 0);
        let c = login(&mut u, "Carl", 0);
        u.process_command(a, b"join club:secret", false).await;
        u.process_command(b, b"join club:secret", false).await;
        u.process_command(c, b"join club:secret", false).await;
        for id in [a, b, c] {
            drain(&mut u, id);
        }
        u.process_command(a, b"moderate club", false).await;
        assert_eq!(texts(&mut u, b), ["Channel Club is now moderated."]);
        clear(&mut u, &[a, c]);
        u.process_command(b, b"#club hello", false).await;
        assert_eq!(
            texts(&mut u, b),
            ["Channel club is moderated and you have not been granted a voice."]
        );
        u.process_command(a, b"voice bob club", false).await;
        assert_eq!(texts(&mut u, a), ["Bob now has voice in channel Club"]);
        assert_eq!(
            texts(&mut u, b),
            ["Alice has given you voice in channel Club"]
        );
        u.process_command(b, b"1 hello all", false).await;
        let got = drain(&mut u, c);
        assert_eq!(
            got,
            vec![(
                OP_CHANNEL_MESSAGE,
                b"Club\0devsrv.Bob\0hello all\0SPAM:0:\0".to_vec()
            )]
        );
        clear(&mut u, &[a, b]);
        // Carl cannot kick until Alice makes him a moderator; nobody kicks the owner
        u.process_command(c, b"kick bob club", false).await;
        assert_eq!(
            texts(&mut u, c),
            ["You do not own or have moderator rights to channel Club"]
        );
        u.process_command(a, b"grant carl club", false).await;
        assert_eq!(
            texts(&mut u, c),
            ["Alice has made you a moderator of channel Club"]
        );
        clear(&mut u, &[a]);
        u.process_command(c, b"kick alice club", false).await;
        assert_eq!(
            texts(&mut u, c),
            ["You cannot kick the owner out of the channel."]
        );
        u.process_command(c, b"kick bob club", false).await;
        assert_eq!(texts(&mut u, b)[0], "Carl has kicked you from channel Club");
        assert!(!u.in_channel(u.find_channel(b"club").unwrap(), b));
        clear(&mut u, &[a, c]);
        // invite lets Bob back in without the password, once
        u.process_command(c, b"invite bob club", false).await;
        assert_eq!(
            texts(&mut u, b),
            ["Carl has invited you to join channel Club"]
        );
        u.process_command(b, b"join club", false).await;
        assert!(u.in_channel(u.find_channel(b"club").unwrap(), b));
        assert!(
            u.chan(u.find_channel(b"club").unwrap())
                .unwrap()
                .invitees
                .is_empty()
        );
        clear(&mut u, &[a, b, c]);
        u.process_command(a, b"oplist club", false).await;
        assert_eq!(
            texts(&mut u, a),
            ["Channel Club op-list: (Owner=Alice)", "Carl"]
        );
        u.process_command(a, b"kick", false).await;
        assert_eq!(
            texts(&mut u, a),
            ["Incorrect syntax: /chat kick <player> <channel>"]
        );
        u.process_command(b, b"password new club", false).await;
        assert_eq!(
            texts(&mut u, b),
            ["You do not own or have moderator rights on channel club"]
        );
        u.process_command(a, b"password REMOVE club", false).await;
        assert_eq!(texts(&mut u, a), ["Password REMOVED on channel club"]);
        assert!(
            u.chan(u.find_channel(b"club").unwrap())
                .unwrap()
                .password
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_non_member_posts_only_into_a_channel_it_could_join_freely() {
        let mut u = ucs();
        let a = login(&mut u, "Alice", 200);
        let b = login(&mut u, "Bob", 0);
        u.create_channel(b"Open", b"Alice", b"", true, 0, false)
            .await;
        u.create_channel(b"Locked", b"Carl", b"secret", true, 0, false)
            .await;
        u.create_channel(b"Staff", SYSTEM_OWNER, b"", true, 100, false)
            .await;
        u.process_command(a, b"join open, locked:secret, staff", false)
            .await;
        clear(&mut u, &[a, b]);
        u.process_command(b, b"#open hi", false).await;
        assert_eq!(drain(&mut u, a).len(), 1);
        u.process_command(b, b"#locked hi", false).await;
        u.process_command(b, b"#staff hi", false).await;
        assert!(drain(&mut u, a).is_empty());
        // the owner, a moderator and an admin need no membership
        for name in ["Carl", "Mod", "Gm"] {
            let id = login(&mut u, name, if name == "Gm" { 255 } else { 0 });
            let ch = u.find_channel(b"locked").unwrap();
            u.chm(ch).unwrap().moderators = vec![b"Mod".to_vec()];
            u.process_command(id, b"#locked hi", false).await;
            assert_eq!(drain(&mut u, a).len(), 1, "{name}");
        }
    }

    #[tokio::test]
    async fn leaving_a_channel_without_being_in_it_announces_nothing() {
        let mut u = ucs();
        let a = login(&mut u, "Alice", 0);
        let b = login(&mut u, "Bob", 0);
        u.process_command(a, b"join club", false).await;
        u.process_command(a, b"announce on", false).await;
        drain(&mut u, a);
        u.process_command(b, b"leave club", true).await;
        assert!(drain(&mut u, a).is_empty());
        // the owner's directed leave still removes an empty channel it is not in
        u.create_channel(b"Idle", b"Bob", b"", true, 0, false).await;
        u.process_command(b, b"leave idle", true).await;
        assert!(u.find_channel(b"idle").is_none());
    }

    #[tokio::test]
    async fn anti_spam_and_gates() {
        let mut u = ucs();
        let a = login(&mut u, "Alice", 0);
        u.cm(a).unwrap().karma = 0;
        u.process_command(a, b"join newplayers, other", false).await;
        drain(&mut u, a);
        // level 50 >= GlobalChatLevelLimit 8 passes even with karma 0; drop to level 1 to trip it
        u.cm(a).unwrap().chars[0].level = 1;
        u.process_command(a, b"2 hi", false).await;
        assert!(texts(&mut u, a)[0].starts_with("You are either not high enough level"));
        u.process_command(a, b"1 hi", false).await; // Newplayers is exempt
        assert_eq!(drain(&mut u, a).len(), 1);
        u.cm(a).unwrap().chars[0].level = 50;
        // karma 0: allowed = 4 per interval; the 21st attempt sets force disconnect
        // the "1 hi" above was attempt 1 of 4 (the counter spans channels)
        for _ in 0..3 {
            u.process_command(a, b"2 hi", false).await;
        }
        assert_eq!(drain(&mut u, a).len(), 3);
        u.process_command(a, b"2 hi", false).await;
        assert!(texts(&mut u, a)[0].starts_with(
            "You are currently rate limited, you cannot send more messages for 60 seconds"
        ));
        for _ in 0..16 {
            u.process_command(a, b"2 hi", false).await;
        }
        assert!(u.client(a).unwrap().force_disconnect);
        u.process_command(a, b"11 hi", false).await;
        assert!(texts(&mut u, a).contains(&"Invalid channel name/number specified.".to_string()));
        u.cm(a).unwrap().revoked = true;
        u.process_command(a, b"#other hi", false).await;
        assert_eq!(
            texts(&mut u, a),
            ["You are Revoked, you cannot chat in global channels."]
        );
    }

    #[tokio::test]
    async fn misc_commands() {
        let mut u = ucs();
        let a = login(&mut u, "Alice", 0);
        u.process_command(a, b"bogus", false).await;
        assert_eq!(texts(&mut u, a).len(), 4);
        u.process_command(a, b"listall", false).await;
        assert_eq!(
            texts(&mut u, a),
            ["You do not have permission to list all the channels."]
        );
        u.cm(a).unwrap().status = 255;
        for i in 0..7 {
            u.create_channel(
                format!("c{i}").as_bytes(),
                SYSTEM_OWNER,
                b"",
                true,
                0,
                false,
            )
            .await;
        }
        u.process_command(a, b"listall", false).await;
        assert_eq!(
            texts(&mut u, a),
            [
                "All current channels:",
                "C6(0), C5(0), C4(0), C3(0), C2(0), C1(0)",
                "C0(0)"
            ]
        );
        u.process_command(a, b"toggleinvites", false).await;
        assert_eq!(
            texts(&mut u, a),
            ["You will no longer receive channel invitations."]
        );
        u.process_command(a, b"selectmailbox 0", false).await;
        assert_eq!(drain(&mut u, a), vec![(OP_MAILBOX_CHANGE, b"0\0".to_vec())]);
        // there is one character, so no second mailbox: the choice stays
        u.process_command(a, b"selectmailbox 1", false).await;
        assert!(drain(&mut u, a).is_empty());
        assert_eq!(u.client(a).unwrap().mailbox_name(), b"Alice");
        u.process_command(a, b"selectmailbox none", false).await;
        assert!(drain(&mut u, a).is_empty());
        u.process_command(a, b"buddy -O'Neil", false).await;
        let out = drain(&mut u, a);
        assert_eq!(out[1], (OP_BUDDY, b"\0O_Neil\0\0".to_vec()));
        u.process_command(a, b"ignoreplayer zed", false).await;
        let out = drain(&mut u, a);
        assert_eq!(out[1], (OP_IGNORE, b"\0SOE.EQ.devsrv.zed\0".to_vec()));
        u.process_command(a, b"ignoreplayer -SOE.EQ.devsrv.zed", false)
            .await;
        assert_eq!(
            drain(&mut u, a)[1],
            (OP_IGNORE, b"\x01SOE.EQ.devsrv.zed\0".to_vec())
        );
        u.now = 90061000;
        u.process_command(a, b"uptime", false).await;
        assert_eq!(texts(&mut u, a)[0], "UCS has been up for 01d 01h 01m 01s");
    }

    /// One argument of a chat command a hostile client could send.
    fn hostile_arg(r: &mut u64) -> Vec<u8> {
        const WORDS: [&[u8]; 30] = [
            b"hall",
            b"hall:pw",
            b"hall, guild",
            b"1",
            b"2",
            b"0",
            b"-1",
            b"4294967296",
            b"99999999999999999999",
            b"Bob",
            b"Ann",
            b"Gm",
            b"devsrv.Bob",
            b"SOE.EQ.devsrv.Ann",
            b"-Bob",
            b"--Ann",
            b"Bob, Ann, Gm",
            b"<Bob>",
            b",",
            b", ",
            b":",
            b";",
            b"'",
            b"\"",
            b"%s%n",
            b"\xff\xfe",
            b"\xc3",
            b"on",
            b"off",
            b"",
        ];
        let next = |r: &mut u64| {
            *r ^= *r << 13;
            *r ^= *r >> 7;
            *r ^= *r << 17;
            *r
        };
        match next(r) % 12 {
            0 => vec![b'A' + (next(r) % 26) as u8; 1 + (next(r) % 3000) as usize],
            1 => (0..next(r) % 20)
                .map(|_| match next(r) as u8 {
                    0 => 1,
                    b => b,
                })
                .collect(),
            _ => WORDS[(next(r) % WORDS.len() as u64) as usize].to_vec(),
        }
    }

    /// Every chat command and every channel message form with hostile arguments (names and lists with
    /// separators in the wrong places, numbers past their types, bytes over 0x7f, very long words), from
    /// two players and a GM, and the same as messages from world: nothing may panic.
    /// `UFUZZ_ITERS` (default 30000) sizes the run.
    #[tokio::test]
    async fn the_chat_commands_survive_hostile_arguments() {
        eq_log::instance().discard_console(true);
        let iters: u64 = std::env::var("UFUZZ_ITERS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30000);
        let mut r: u64 = 0x9e37_79b9_7f4a_7c15;
        let next = |r: &mut u64| {
            *r ^= *r << 13;
            *r ^= *r >> 7;
            *r ^= *r << 17;
            *r
        };
        let mut u = ucs();
        let mut ids = vec![
            login(&mut u, "Bob", 0),
            login(&mut u, "Ann", 0),
            login(&mut u, "Gm", 250),
        ];
        for i in 0..iters {
            let who = (next(&mut r) % 3) as usize;
            let mut cmd: Vec<u8> = match next(&mut r) % 8 {
                0 => format!(";{}", next(&mut r) % 12).into_bytes(),
                1 => format!("[{}", next(&mut r) % 12).into_bytes(),
                2 => vec![(next(&mut r) % 256) as u8],
                _ => COMMANDS[(next(&mut r) % COMMANDS.len() as u64) as usize]
                    .as_bytes()
                    .to_vec(),
            };
            for _ in 0..next(&mut r) % 5 {
                cmd.push(b' ');
                cmd.extend(hostile_arg(&mut r));
            }
            match next(&mut r) % 8 {
                0 => {
                    let mut p = b"Bob\0".to_vec();
                    p.extend(&cmd);
                    p.push(0);
                    u.world_ucs_message(&p).await;
                }
                1 => u.world_mail_message(&cmd).await,
                2 => {
                    u.process_command(ids[who], &cmd, next(&mut r) % 2 == 0)
                        .await
                }
                _ => {
                    let mut p = vec![0];
                    p.extend(&cmd);
                    p.push(0);
                    if !u.handle_packet(ids[who], OP_MAIL, &p).await {
                        panic!("a logged in client was dropped by {:?}", cmd.escape_ascii());
                    }
                }
            }
            for id in &ids {
                if u.client(*id).is_some() {
                    drain(&mut u, *id);
                }
            }
            // now and then everybody starts over: the channels, their owners and the lists are new
            if i % 2000 == 1999 {
                u = ucs();
                ids = vec![
                    login(&mut u, "Bob", 0),
                    login(&mut u, "Ann", 0),
                    login(&mut u, "Gm", 250),
                ];
            }
        }
    }

    /// A connection that sends a command without having logged in is dropped and the command does
    /// not run; after a login the same command runs.
    #[tokio::test]
    async fn a_command_before_the_login_drops_the_connection() {
        let mut u = ucs();
        let a = u.new_client(1);
        assert!(!u.handle_packet(a, OP_MAIL, b"\0join hall\0").await);
        assert!(drain(&mut u, a).is_empty(), "the command did not run");
        let b = login(&mut u, "Bob", 0);
        assert!(u.handle_packet(b, OP_MAIL, b"\0join hall\0").await);
        assert!(
            !drain(&mut u, b).is_empty(),
            "the command of a logged in client runs"
        );
    }

    #[tokio::test]
    async fn login_packet_validation_and_world_messages() {
        let mut u = ucs();
        let a = u.new_client(1);
        // wrong key size: drop
        assert!(
            !u.handle_packet(a, OP_MAIL_LOGIN, b"\0SOE.EQ.x.Bob\0Gshort\0")
                .await
        );
        // malformed: no panic
        for p in [&b""[..], b"\0", b"\0\0", b"\0abc"] {
            assert!(!u.handle_packet(a, OP_MAIL_LOGIN, p).await);
        }
        // right size but no database: key fails
        assert!(
            !u.handle_packet(a, OP_MAIL_LOGIN, b"\0SOE.EQ.x.Bob\0G12345678\0")
                .await
        );
        assert_eq!(u.client(a).unwrap().conn_type, ConnType::Combined);
        // world ;N message routes through the channel number path
        let b = login(&mut u, "Bob", 0);
        u.process_command(b, b"join hall", false).await;
        drain(&mut u, b);
        u.world_ucs_message(b"Bob\0;1 from world\0").await;
        assert_eq!(
            drain(&mut u, b),
            vec![(
                OP_CHANNEL_MESSAGE,
                b"Hall\0devsrv.Bob\0from world\0SPAM:0:\0".to_vec()
            )]
        );
        u.world_ucs_message(b"Bob\0[leave hall\0").await;
        assert!(u.find_channel(b"hall").is_none());
        u.world_ucs_message(b"Nobody\0;1 x").await;
        u.world_ucs_message(b"").await;
        u.world_mail_message(&[0u8; 10]).await;
    }

    #[test]
    fn timer_semantics() {
        let mut t = Timer::new(100, 0);
        assert!(!t.check(true, 100));
        assert!(t.check(true, 101));
        assert!(!t.check(true, 150));
        assert_eq!(t.remaining(150), 51);
        let mut z = Timer::new(0, 0);
        assert!(!z.check(true, 1000));
        z.start(10, 1000);
        assert!(z.check(false, 1011));
    }
}
