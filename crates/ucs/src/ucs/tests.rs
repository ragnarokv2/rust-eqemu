//! Tests of the chat and mail core.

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
