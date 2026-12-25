//! common/servertalk.h opcodes, and EQ::Net::ServertalkClient (common/net/servertalk_client_connection.cpp):
//! the link zone keeps to world and to queryserv. Framing is the shared eq-servertalk crate.

use tokio::io::AsyncReadExt;
use tokio::sync::mpsc::UnboundedSender;

use eq_servertalk::{FrameReader, MESSAGE, SERVER_HELLO, handshake, parse_message, spawn_writer};

use crate::log;

pub const OP_KEEP_ALIVE: u16 = 0x0001;
pub const OP_TRADER_MESSAGING: u16 = 0x0120;
pub const OP_PARCEL_DELIVERY: u16 = 0x0090;
/// ServerOP_UCSMailMessage: world hands it to the UCS
pub const OP_UCS_MAIL_MESSAGE: u16 = 0x4003;
pub const OP_PARCEL_PRUNE: u16 = 0x0091;
pub const OP_BAZAAR_PURCHASE: u16 = 0x0121;
pub const OP_CHANNEL_MESSAGE: u16 = 0x0002;
pub const OP_SET_ZONE: u16 = 0x0003;
pub const OP_SHUTDOWN_ALL: u16 = 0x0004;
pub const OP_ZONE_SHUTDOWN: u16 = 0x0005;
pub const OP_ZONE_BOOTUP: u16 = 0x0006;
pub const OP_SET_CONNECT_INFO: u16 = 0x0008;
/// ServerOP_ZoneEnding, Rust only: see `Server::tell_world_ending`
pub const OP_ZONE_ENDING: u16 = 0x5A5A;
pub const OP_EMOTE_MESSAGE: u16 = 0x0009;
pub const OP_REZZ_PLAYER: u16 = 0x0021;
pub const OP_REZZ_PLAYER_REJECT: u16 = 0x0037;
pub const OP_CONSENT: u16 = 0x0039;
pub const OP_CONSENT_RESPONSE: u16 = 0x003A;
pub const OP_IS_OWNER_ONLINE: u16 = 0x0042;
pub const OP_DEPOP_ALL_PLAYERS_CORPSES: u16 = 0x0060;
pub const OP_DEPOP_PLAYER_CORPSE: u16 = 0x0063;
pub const OP_CLIENT_LIST: u16 = 0x000A;
pub const OP_WHO: u16 = 0x000B;
pub const OP_ZONE_PLAYER: u16 = 0x000C;
pub const OP_KICK_PLAYER: u16 = 0x000D;
pub const OP_ZONE_STATUS: u16 = 0x0007;
pub const OP_PETITION: u16 = 0x001E;
pub const OP_GM_GOTO: u16 = 0x0019;
pub const OP_KILL_PLAYER: u16 = 0x001F;
pub const OP_REFRESH_GUILD: u16 = 0x000E;
pub const OP_DELETE_GUILD: u16 = 0x0011;
pub const OP_GUILD_RANK_UPDATE: u16 = 0x0012;
pub const OP_GUILD_CHAR_REFRESH: u16 = 0x0013;
pub const OP_GUILD_MEMBER_UPDATE: u16 = 0x0014;
pub const OP_REQUEST_ONLINE_GUILD_MEMBERS: u16 = 0x0015;
pub const OP_ONLINE_GUILD_MEMBERS_RESPONSE: u16 = 0x0016;
pub const OP_LF_GUILD_UPDATE: u16 = 0x0017;
pub const OP_MULTI_LINE_MSG: u16 = 0x001A;
pub const OP_SPAWN_CONDITION: u16 = 0x0034;
pub const OP_SPAWN_EVENT: u16 = 0x0035;
pub const OP_SERVER_MOTD: u16 = 0x001C;
pub const OP_UPTIME: u16 = 0x001D;
pub const OP_ZONE_REBOOT: u16 = 0x0022;
pub const OP_ZONE_TO_ZONE_REQUEST: u16 = 0x0023;
pub const OP_ACCEPT_WORLD_ENTRANCE: u16 = 0x0024;
pub const OP_ZONE_INC_CLIENT: u16 = 0x0027;
pub const OP_CLIENT_LIST_KA: u16 = 0x0028;
pub const OP_CHANGE_WID: u16 = 0x0029;
pub const OP_OOC_MUTE: u16 = 0x002D;
pub const OP_REFRESH_CENSORSHIP: u16 = 0x200F;
pub const OP_GROUP_ID_REQ: u16 = 0x0030;
pub const OP_GROUP_ID_REPLY: u16 = 0x0031;
pub const OP_GROUP_LEAVE: u16 = 0x0032;
pub const OP_FORCE_GROUP_UPDATE: u16 = 0x003b;
pub const OP_OOZ_GROUP_MESSAGE: u16 = 0x003c;
pub const OP_DISBAND_GROUP: u16 = 0x003d;
pub const OP_GROUP_JOIN: u16 = 0x003e;
pub const OP_SET_LAUNCH_NAME: u16 = 0x0036;
pub const OP_DROP_CLIENT: u16 = 0x0041;
pub const OP_REQUEST_TELL_QUEUE: u16 = 0x0064;
pub const OP_GUILD_PERMISSION_UPDATE: u16 = 0x0069;
pub const OP_GUILD_RANK_NAME_CHANGE: u16 = 0x0071;
pub const OP_GUILD_MEMBER_LEVEL_UPDATE: u16 = 0x0078;
pub const OP_GUILD_MEMBER_PUBLIC_NOTE: u16 = 0x0079;
pub const OP_GUILD_MEMBER_REMOVE: u16 = 0x007A;
pub const OP_GUILD_MEMBER_ADD: u16 = 0x007B;
pub const OP_GUILD_CHANNEL: u16 = 0x007C;
pub const OP_GUILD_URL: u16 = 0x007D;
pub const OP_GUILD_SEND_GUILD_LIST: u16 = 0x007E;
pub const OP_GUILD_MEMBERS_LIST: u16 = 0x007F;
pub const OP_SERVER_GROUP_INVITE: u16 = 0x010f;
pub const OP_SERVER_GROUP_FOLLOW: u16 = 0x0110;
pub const OP_SERVER_GROUP_FOLLOW_ACK: u16 = 0x0111;
pub const OP_SERVER_GROUP_CANCEL_INVITE: u16 = 0x0112;
pub const OP_ADVENTURE_ZONE_DATA: u16 = 0x015f;
pub const OP_CZ_LDON_UPDATE: u16 = 0x4501;
pub const OP_WW_LDON_UPDATE: u16 = 0x4751;
pub const OP_ADVENTURE_REQUEST: u16 = 0x0150;
pub const OP_ADVENTURE_REQUEST_ACCEPT: u16 = 0x0151;
pub const OP_ADVENTURE_REQUEST_DENY: u16 = 0x0152;
pub const OP_ADVENTURE_REQUEST_CREATE: u16 = 0x0153;
pub const OP_ADVENTURE_DATA: u16 = 0x0154;
pub const OP_ADVENTURE_DATA_CLEAR: u16 = 0x0155;
pub const OP_ADVENTURE_CREATE_DENY: u16 = 0x0156;
pub const OP_ADVENTURE_DATA_REQUEST: u16 = 0x0157;
pub const OP_ADVENTURE_CLICK_DOOR: u16 = 0x0158;
pub const OP_ADVENTURE_CLICK_DOOR_REPLY: u16 = 0x0159;
pub const OP_ADVENTURE_CLICK_DOOR_ERROR: u16 = 0x015a;
pub const OP_ADVENTURE_LEAVE: u16 = 0x015b;
pub const OP_ADVENTURE_LEAVE_REPLY: u16 = 0x015c;
pub const OP_ADVENTURE_LEAVE_DENY: u16 = 0x015d;
pub const OP_ADVENTURE_COUNT_UPDATE: u16 = 0x015e;
pub const OP_ADVENTURE_ASSA_COUNT_UPDATE: u16 = 0x0160;
pub const OP_ADVENTURE_FINISH: u16 = 0x0161;
pub const OP_ADVENTURE_LEADERBOARD: u16 = 0x0162;
pub const OP_BUYER_MESSAGING: u16 = 0x0122;
pub const OP_INSTANCE_UPDATE_TIME: u16 = 0x014f;
pub const OP_WHO_ALL: u16 = 0x0210;
pub const OP_FRIENDS_WHO: u16 = 0x0211;
pub const OP_GET_WORLD_TIME: u16 = 0x200C;
pub const OP_SYNC_WORLD_TIME: u16 = 0x200E;
pub const OP_WHO_ALL_REPLY: u16 = 0x2010;
pub const OP_LS_ZONE_BOOT: u16 = 0x3003;
pub const OP_UCS_SERVER_STATUS_REPLY: u16 = 0x4005;
pub const OP_UCS_SERVER_STATUS_REQUEST: u16 = 0x4006;
pub const OP_SERVER_RELOAD_REQUEST: u16 = 0x4100;
pub const OP_QS_SEND_QUERY: u16 = 0x5000;
pub const OP_PLAYER_EVENT: u16 = 0x5100;
pub const OP_SEND_PLAYER_EVENT_SETTINGS: u16 = 0x5101;

/// What a link reports to the main loop.
#[derive(Debug)]
pub enum LinkEvent {
    /// TCP connected (or a server hello arrived) and the handshake was sent: the C++ calls the
    /// OnConnect callback on both. Frames for the peer go to the sender.
    Connected(UnboundedSender<Vec<u8>>),
    Message(u16, Vec<u8>),
    Disconnected,
}

/// ServertalkClient: connect, send the downgrade handshake, report messages; when down, try again
/// (m_timer(100) calls Connect() whenever there is no connection; here 100 ms, then longer while the
/// link keeps failing or being dropped, see `eq_servertalk::Backoff`).
pub async fn run_link(
    name: &'static str,
    host: String,
    port: u16,
    identifier: &'static str,
    credentials: String,
    events: UnboundedSender<(&'static str, LinkEvent)>,
) {
    if host.is_empty() || port == 0 {
        // Connect() returns at once when the address or port is empty
        return;
    }
    let hs = handshake(identifier, &credentials);
    let mut backoff = eq_servertalk::Backoff::new();
    loop {
        let s = match tokio::net::TcpStream::connect((host.as_str(), port)).await {
            Ok(s) => s,
            Err(_) => {
                eq_clock::real::sleep(backoff.next(None)).await;
                continue;
            }
        };
        let connected_at = eq_clock::real::now();
        let _ = s.set_nodelay(true);
        log!(NetTCP, "Connected to {host}:{port}");
        let (mut r, w) = s.into_split();
        let (tx, writer) = spawn_writer(w);
        if tx.send(hs.clone()).is_err()
            || events
                .send((name, LinkEvent::Connected(tx.clone())))
                .is_err()
        {
            return;
        }
        let mut rd = FrameReader::default();
        let mut buf = vec![0u8; 65536];
        'conn: loop {
            let n = match r.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            let Ok(frames) = rd.push(&buf[..n]) else {
                log!(Error, "[{name}] oversized frame, dropping the link");
                break;
            };
            for (kind, p) in frames {
                match kind {
                    SERVER_HELLO => {
                        // ProcessHello: handshake again, then OnConnect again
                        if tx.send(hs.clone()).is_err()
                            || events
                                .send((name, LinkEvent::Connected(tx.clone())))
                                .is_err()
                        {
                            break 'conn;
                        }
                    }
                    MESSAGE => match parse_message(&p) {
                        Some((op, d)) => {
                            if events
                                .send((name, LinkEvent::Message(op, d.to_vec())))
                                .is_err()
                            {
                                return;
                            }
                        }
                        None => log!(Error, "Error parsing message from server"),
                    },
                    _ => {}
                }
            }
        }
        writer.abort();
        log!(
            NetTCP,
            "Connection lost to {host}:{port}, attempting to reconnect..."
        );
        if events.send((name, LinkEvent::Disconnected)).is_err() {
            return;
        }
        eq_clock::real::sleep(backoff.next(Some(connected_at.elapsed()))).await;
    }
}

/// The zone side of a link: Connected() and SendPacket().
#[derive(Default)]
pub struct Link {
    tx: Option<UnboundedSender<Vec<u8>>>,
}

impl Link {
    pub fn connected(&self) -> bool {
        self.tx.as_ref().is_some_and(|t| !t.is_closed())
    }

    pub fn on_event(&mut self, e: &LinkEvent) {
        match e {
            LinkEvent::Connected(tx) => self.tx = Some(tx.clone()),
            LinkEvent::Disconnected => self.tx = None,
            LinkEvent::Message(..) => {}
        }
    }

    /// ServertalkClient::SendPacket: dropped when there is no connection (InternalSend returns).
    pub fn send(&self, opcode: u16, data: &[u8]) -> bool {
        match &self.tx {
            Some(t) => t.send(eq_servertalk::message(opcode, data)).is_ok(),
            None => false,
        }
    }
}

/// A link for tests: frames written to it come out of the receiver.
#[cfg(test)]
pub fn test_link() -> (Link, tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    (Link { tx: Some(tx) }, rx)
}

#[cfg(test)]
mod backoff_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    /// A peer that accepts and drops every connection at once (the stray second world that fought
    /// rust-world for the loginserver slot) must not see a reconnect every 100 ms.
    #[tokio::test(flavor = "current_thread")]
    async fn a_link_that_is_dropped_at_once_reconnects_with_growing_waits() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicU32::new(0));
        let a = accepts.clone();
        let acceptor = tokio::spawn(async move {
            while let Ok((s, _)) = l.accept().await {
                a.fetch_add(1, Ordering::SeqCst);
                drop(s);
            }
        });
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let link = tokio::spawn(run_link(
            "test",
            "127.0.0.1".into(),
            port,
            "Zone",
            String::new(),
            tx,
        ));
        eq_clock::real::sleep(Duration::from_millis(1200)).await;
        link.abort();
        acceptor.abort();
        let n = accepts.load(Ordering::SeqCst);
        // waits of 100, 200, 400, 800 ms: 4 connections in 1.2 s (about 12 before)
        assert!((2..=5).contains(&n), "{n} connections in 1.2 s");
    }
}
