//! The zone-in integration test: a fake world (TCP) and two fake RoF2 clients (UDP) through
//! boot -> incoming client -> zone-in -> spawns -> movement -> say/ooc -> /who all -> camp/logout,
//! with the rows the zone writes checked in scratch copies (itest::PREFIX). The packet order is the
//! C++'s (Handle_Connect_OP_ZoneEntry, ReqClientSpawn, WorldObjectsSent, CompleteConnect).

use std::time::Duration;

use eq_rof2::{EmuOp, ops};
use eq_stream::Connection;
use tokio::net::{TcpListener, UdpSocket};

use crate::db::Db;
use crate::itest::*;
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::*;

/// A RoF2 client: eq-stream in client mode, wire opcodes from eq-rof2's patch_RoF2.conf.
pub struct FakeClient {
    sock: UdpSocket,
    conn: Connection,
    pub got: Vec<(EmuOp, Vec<u8>)>,
}

impl FakeClient {
    pub async fn connect(port: u16) -> FakeClient {
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        sock.connect(("127.0.0.1", port)).await.unwrap();
        let conn = Connection::new_client(rand::random(), eq_clock::real::now());
        let mut c = FakeClient {
            sock,
            conn,
            got: vec![],
        };
        let t0 = eq_clock::real::now();
        while c.conn.status != eq_stream::Status::Connected {
            assert!(
                t0.elapsed() < Duration::from_secs(30),
                "session not established"
            );
            c.pump(50).await;
        }
        c
    }

    /// Send what is queued, read datagrams for up to `ms`, collect app packets.
    pub async fn pump(&mut self, ms: u64) {
        let end = eq_clock::real::now() + Duration::from_millis(ms);
        let mut buf = vec![0u8; 4096];
        loop {
            self.conn.tick(eq_clock::real::now());
            for d in self.conn.outgoing.drain(..) {
                let _ = self.sock.send(&d).await;
            }
            let left = end.saturating_duration_since(eq_clock::real::now());
            if left.is_zero() {
                break;
            }
            let wait = left.min(Duration::from_millis(20));
            if let Ok(Ok(n)) = eq_clock::real::timeout(wait, self.sock.recv(&mut buf)).await {
                self.conn.process_packet(&buf[..n], eq_clock::real::now());
            }
            while let Some(app) = self.conn.incoming.pop_front() {
                let wire = u16::from_le_bytes([app[0], app[1]]);
                self.got
                    .push((eq_rof2::opcodes().eq_to_emu(wire), app[2..].to_vec()));
            }
        }
    }

    pub fn send(&mut self, op: EmuOp, body: &[u8]) {
        let mut app = eq_rof2::opcodes().emu_to_eq(op).to_le_bytes().to_vec();
        app.extend_from_slice(body);
        self.conn.queue_packet(&app, eq_clock::real::now());
    }

    /// Wait until `op` arrives; returns what came before it (in order) and its body.
    pub async fn wait_for(&mut self, op: EmuOp) -> (Vec<EmuOp>, Vec<u8>) {
        let t0 = eq_clock::real::now();
        loop {
            if let Some(i) = self.got.iter().position(|(o, _)| *o == op) {
                let before: Vec<EmuOp> = self.got.drain(..i).map(|(o, _)| o).collect();
                let (_, d) = self.got.remove(0);
                return (before, d);
            }
            let seen: Vec<EmuOp> = self.got.iter().map(|g| g.0).collect();
            assert!(
                t0.elapsed() < Duration::from_secs(30),
                "no {op:?}; got {seen:?}"
            );
            self.pump(30).await;
        }
    }

    /// Pump until `read` (a database read, say) returns `want`, up to 10 s; returns the last value. The write-behind
    /// queue lands a save some time after the packet that caused it, which depends on the load of the run.
    pub async fn pump_until<T: PartialEq, Fut: std::future::Future<Output = T>>(
        &mut self,
        mut read: impl FnMut() -> Fut,
        want: T,
    ) -> T {
        for _ in 0..100 {
            self.pump(100).await;
            let v = read().await;
            if v == want {
                return v;
            }
        }
        read().await
    }

    /// Cast with `send` and wait for one of `want`. A fizzle (the SPELL_FIZZLE line) is answered by casting again, as a
    /// player does: the fizzle roll is random and which draw a cast gets shifts with the timing of the run.
    pub async fn cast_until(
        &mut self,
        send: impl Fn(&mut FakeClient),
        want: &[EmuOp],
    ) -> (Vec<EmuOp>, (EmuOp, Vec<u8>)) {
        let mut ops = want.to_vec();
        // the fizzle line (SPELL_FIZZLE, 173): upstream sends no OP_InterruptCast for a fizzle; a cast that is
        // interrupted (a hit from the mob it fights, say) does
        ops.push(ops::OP_SimpleMessage);
        ops.push(ops::OP_InterruptCast);
        for attempt in 1..=8 {
            send(self);
            loop {
                let (before, (op, body)) = self.wait_for_any(&ops).await;
                if op == ops::OP_InterruptCast {
                    eprintln!("the cast was interrupted (attempt {attempt}): casting again");
                    break;
                }
                if op != ops::OP_SimpleMessage {
                    return (before, (op, body));
                }
                if body.get(..4) == Some(&173u32.to_le_bytes()[..]) {
                    eprintln!("the cast fizzled (attempt {attempt}): casting again");
                    break;
                }
            }
        }
        panic!("the cast was interrupted 8 times in a row");
    }

    /// Wait until one of `ops` arrives; returns what came before it and the packet.
    pub async fn wait_for_any(&mut self, ops: &[EmuOp]) -> (Vec<EmuOp>, (EmuOp, Vec<u8>)) {
        let t0 = eq_clock::real::now();
        loop {
            if let Some(i) = self.got.iter().position(|(o, _)| ops.contains(o)) {
                let before: Vec<EmuOp> = self.got.drain(..i).map(|(o, _)| o).collect();
                return (before, self.got.remove(0));
            }
            if t0.elapsed() >= Duration::from_secs(30) {
                // what did arrive tells a fight that never started from one that never ended
                let tail = self.got.len().saturating_sub(40);
                let seen: Vec<EmuOp> = self.got[tail..].iter().map(|(o, _)| *o).collect();
                panic!(
                    "none of {ops:?} in 30 s; the last {} of {} packets that came: {seen:?}",
                    seen.len(),
                    self.got.len()
                );
            }
            self.pump(30).await;
        }
    }

    /// RoF2 OP_ZoneEntry: ClientZoneEntry_Struct (76 bytes), the name at offset 4.
    pub fn zone_entry(&mut self, name: &[u8]) {
        let mut b = vec![0u8; 76];
        b[4..4 + name.len()].copy_from_slice(name);
        self.send(ops::OP_ZoneEntry, &b);
    }

    /// RoF2 OP_ChannelMessage: sender, target, 4 bytes, language, channel, 5 bytes, skill, text.
    pub fn say(&mut self, chan: u32, target: &[u8], msg: &[u8]) {
        let mut b = b"\0".to_vec();
        b.extend_from_slice(target);
        b.push(0);
        b.extend([0u8; 4]);
        b.extend(0u32.to_le_bytes());
        b.extend(chan.to_le_bytes());
        b.extend([0u8; 5]);
        b.extend(100u32.to_le_bytes());
        b.extend_from_slice(msg);
        b.push(0);
        self.send(ops::OP_ChannelMessage, &b);
    }
}

/// OP_ClientUpdate from the client (PlayerPositionUpdateClient_Struct; the emu layout is RoF2's).
fn client_update(spawn_id: u16, x: f32, y: f32, z: f32, heading12: u32) -> Vec<u8> {
    let mut u: PlayerPositionUpdateClient_Struct = pod::zeroed();
    u.spawn_id = spawn_id;
    u.x_pos = x;
    u.y_pos = y;
    u.z_pos = z;
    u.set_heading(heading12);
    pod::to_vec(&u)
}

/// The characters to zone in with: the first two rows of the real character_data (read only).
async fn test_characters(pool: &mysql_async::Pool) -> Vec<(u32, String, u32)> {
    use mysql_async::prelude::Queryable;
    let mut c = pool.get_conn().await.unwrap();
    c.query("SELECT id, name, account_id FROM character_data WHERE deleted_at IS NULL ORDER BY id LIMIT 2")
        .await
        .unwrap()
}

#[tokio::test]
async fn zone_in_move_chat_who_and_camp() {
    zone_in_flow(false).await;
}

/// The same flow with the write-behind queue in the background: OP_ZoneEntry reads on a task and the
/// zone loop finishes the zone-in when the "zone_entry" event arrives (zone_entry.rs).
#[tokio::test]
async fn zone_in_with_the_reads_on_a_task() {
    zone_in_flow(true).await;
}

async fn zone_in_flow(background_writer: bool) {
    let Some(pool) = db_pool().await else { return };
    let chars = test_characters(&pool).await;
    pool.disconnect().await.ok();
    if chars.len() < 2 {
        eprintln!("need two characters in character_data, skipping");
        return;
    }
    let ids = format!("{},{}", chars[0].0, chars[1].0);
    let accts = format!("{},{}", chars[0].2, chars[1].2);
    let w_char = format!("id IN ({ids})");
    let tables: Vec<(&str, String)> = vec![
        ("account", format!("id IN ({accts})")),
        ("character_data", w_char.clone()),
        ("guild_members", format!("char_id IN ({ids})")),
        ("character_currency", w_char.clone()),
        ("character_bind", w_char.clone()),
        ("character_skills", w_char.clone()),
        ("character_spells", w_char.clone()),
        ("character_memmed_spells", w_char.clone()),
        ("character_languages", w_char.clone()),
        ("character_material", w_char.clone()),
        ("character_bandolier", w_char.clone()),
        ("character_potionbelt", w_char.clone()),
        ("character_leadership_abilities", w_char.clone()),
        ("zone_flags", format!("charID IN ({ids})")),
        ("data_buckets", format!("character_id IN ({ids})")),
        ("trader", String::new()),
        // no inventory rows: GetInventory finds none and the zone sends no OP_CharInventory
        ("inventory", String::new()),
        ("sharedbank", String::new()),
        ("character_item_recast", String::new()),
        ("character_evolving_items", String::new()),
        ("inventory_snapshots", String::new()),
        (
            "items",
            format!(
                "id IN (SELECT item_id FROM character_bandolier WHERE id IN ({ids}) UNION SELECT item_id FROM character_potionbelt WHERE id IN ({ids}))"
            ),
        ),
        (
            "spells_new",
            format!(
                "id IN (SELECT spell_id FROM character_spells WHERE id IN ({ids}) UNION SELECT spell_id FROM character_memmed_spells WHERE id IN ({ids})) OR id = (SELECT m FROM (SELECT MAX(id) AS m FROM spells_new) t)"
            ),
        ),
    ];
    let mut all: Vec<(&str, &str)> = BOOT_TABLES.to_vec();
    all.extend(tables.iter().map(|(t, w)| (*t, w.as_str())));
    let names = [chars[0].1.clone(), chars[1].1.clone()];
    let cids = [chars[0].0, chars[1].0];
    let aids = [chars[0].2, chars[1].2];
    with_scratch(&all, move |db| async move {
        run_zone_in(db, names, cids, aids, background_writer).await;
    })
    .await;
}

async fn run_zone_in(
    db: Db,
    names: [String; 2],
    cids: [u32; 2],
    aids: [u32; 2],
    background_writer: bool,
) {
    use mysql_async::prelude::Queryable;
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let wport = l.local_addr().unwrap().port();
    let (mut s, rx) = server(wport, db.clone(), vec![]);
    s.writer.set_sync(!background_writer);
    assert!(s.startup().await);
    // both characters in one spot of the scratch copy, so they are inside each other's spawn range
    {
        let mut c = db.conn().await.unwrap();
        c.query_drop(format!(
            "UPDATE {PREFIX}character_data SET x = 1, y = 2, z = 3, heading = 0, ingame = 1"
        ))
        .await
        .unwrap();
        // the first is a GM, whatever the characters copied are: a GM camps at once (Handle_OP_Camp),
        // which keeps the test short
        c.query_drop(format!(
            "UPDATE {PREFIX}character_data SET gm = 1 WHERE id = {}",
            cids[0]
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "UPDATE {PREFIX}account SET status = 255 WHERE id = {}",
            aids[0]
        ))
        .await
        .unwrap();
    }
    let zone_id = 151u32;
    assert!(
        s.store.zone_name(zone_id).is_some(),
        "bazaar (151) is in the zone table"
    );
    let task = tokio::spawn(serve(s, rx, ".".into(), 0));
    let mut w = FakeWorld::accept(&l).await;
    w.frame().await;
    while w.msg().await.0 != OP_LS_ZONE_BOOT {}
    // world assigns a free UDP port
    let port = {
        let u = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        u.local_addr().unwrap().port()
    };
    let mut sci: ServerConnectInfo = pod::zeroed();
    sci.port = port;
    w.send(OP_SET_CONNECT_INFO, pod::bytes(&sci)).await;
    // two incoming clients; the first boots the zone
    for i in 0..2 {
        let mut inc: ServerZoneIncomingClient_Struct = pod::zeroed();
        inc.zoneid = zone_id;
        inc.accid = aids[i];
        inc.charid = cids[i];
        inc.lsid = 1000 + i as u32;
        inc.wid = 50 + i as u32;
        pod::strn0cpy(&mut inc.charname, names[i].as_bytes());
        pod::strn0cpy(&mut inc.lskey, b"lskey");
        w.send(OP_ZONE_INC_CLIENT, pod::bytes(&inc)).await;
    }
    loop {
        let (op, d) = w.msg().await;
        if op == OP_SET_ZONE && d[2] != 0 {
            break;
        }
    }
    eq_clock::real::sleep(Duration::from_millis(200)).await;

    // ---- client A zones in (Handle_Connect_OP_ZoneEntry .. CompleteConnect)
    let mut a = FakeClient::connect(port).await;
    a.zone_entry(names[0].as_bytes());
    let (before, pp) = a.wait_for(ops::OP_PlayerProfile).await;
    assert!(before.is_empty(), "{before:?}");
    assert!(pp.len() > 1000, "RoF2 player profile");
    let (before, ze) = a.wait_for(ops::OP_ZoneEntry).await;
    assert!(before.is_empty(), "{before:?}");
    assert_eq!(
        &ze[..names[0].len()],
        names[0].as_bytes(),
        "our own spawn first, by name"
    );
    // then TimeOfDay, XTargetResponse, Weather, NewZone (no other spawns yet); no
    // OP_CharInventory: the character has no inventory rows (loaditems is false)
    let (before, tod) = a.wait_for(ops::OP_TimeOfDay).await;
    assert!(before.is_empty(), "{before:?}");
    assert_eq!(tod.len(), 8);
    let (before, xt) = a.wait_for(ops::OP_XTargetResponse).await;
    // DoTributeUpdate comes right after TimeOfDay: the tribute update, then its timer
    assert_eq!(
        before,
        vec![ops::OP_TributeUpdate, ops::OP_TributeTimer],
        "{before:?}"
    );
    assert_eq!(&xt[..4], &5u32.to_le_bytes());
    let (_, ws) = a.wait_for(ops::OP_Weather).await;
    assert_eq!(&ws[..4], &0xFFu32.to_le_bytes());
    let (before, nz) = a.wait_for(ops::OP_NewZone).await;
    assert!(before.is_empty());
    assert!(
        nz.windows(7).any(|w| w == b"bazaar\0"),
        "NewZone names the zone"
    );
    // ReqClientSpawn: zone points, AA stats, ZoneServerReady, SendExpZonein, ClientReady,
    // WorldObjectsSent. OP_ZoneServerReady is 0x0000 in patch_RoF2.conf: it goes out with wire
    // opcode 0 (as from the C++), which the test client cannot name, so it is skipped here.
    a.send(ops::OP_ReqClientSpawn, &[]);
    let (b1, _) = a.wait_for(ops::OP_SendZonepoints).await;
    assert!(b1.is_empty());
    a.wait_for(ops::OP_SendAAStats).await;
    let zero = a.got.remove(0);
    assert_eq!(
        zero.0,
        eq_rof2::opcodes().eq_to_emu(0),
        "the opcode-0 ZoneServerReady"
    );
    for op in [
        ops::OP_SendExpZonein,
        ops::OP_ClientReady,
        ops::OP_WorldObjectsSent,
    ] {
        let (b, _) = a.wait_for(op).await;
        assert!(b.is_empty(), "{op:?} after {b:?}");
    }
    // OP_WorldObjectsSent from the client: the echo, then SendZoneInPackets
    a.send(ops::OP_WorldObjectsSent, &[]);
    a.wait_for(ops::OP_WorldObjectsSent).await;
    // SpawnAppearance_Struct {spawn_id 0, type AppearanceType::SpawnID (16), parameter = our id}
    let (_, sa) = a.wait_for(ops::OP_SpawnAppearance).await;
    assert_eq!(&sa[..4], &[0, 0, 16, 0]);
    let my_id = u32::from_le_bytes([sa[4], sa[5], sa[6], sa[7]]) as u16;
    assert!(my_id >= 1);
    a.wait_for(ops::OP_RaidUpdate).await;
    a.send(ops::OP_ClientReady, &[]);
    a.pump(200).await;
    // SendMobPositions: the client gets its own position (row 1, 2, 3) in an OP_ClientUpdate at zone-in; without
    // it the RoF2 client sends a spot with no floor to the safe point
    let own = a
        .got
        .iter()
        .filter(|(o, _)| *o == ops::OP_ClientUpdate)
        .filter_map(|(_, b)| pod::read::<PlayerPositionUpdateServer_Struct>(b))
        .find(|u| u.spawn_id == my_id)
        .expect("OP_ClientUpdate of the client itself at zone-in");
    assert_eq!((own.x_pos(), own.y_pos(), own.z_pos()), (8, 16, 24));
    // CompleteConnect: the who-list entry and the tell queue request go to world
    let cl: ServerClientList_Struct = pod::read(&w.expect_any(OP_CLIENT_LIST).await).unwrap();
    assert_eq!(pod::cstr(&cl.name), names[0].as_bytes());
    assert_eq!((cl.remove, { cl.zone }, { cl.wid }), (0, zone_id, 50));
    let tq = w.expect_any(OP_REQUEST_TELL_QUEUE).await;
    assert_eq!(&tq[..names[0].len()], names[0].as_bytes());
    let mut c = db.conn().await.unwrap();
    let ingame: Option<u8> = c
        .query_first(format!(
            "SELECT ingame FROM {PREFIX}character_data WHERE id = {}",
            cids[0]
        ))
        .await
        .unwrap();
    assert_eq!(
        ingame,
        Some(1),
        "world's ingame stays while the client is in"
    );

    // ---- client B zones in and gets A's spawn; A gets B's OP_NewSpawn
    let mut b = FakeClient::connect(port).await;
    b.zone_entry(names[1].as_bytes());
    b.wait_for(ops::OP_ZoneEntry).await;
    // OP_ZoneSpawns goes out as one RoF2 OP_ZoneEntry per spawn
    let (_, spawn_a) = b.wait_for(ops::OP_ZoneEntry).await;
    assert_eq!(
        &spawn_a[..names[0].len()],
        names[0].as_bytes(),
        "B gets A's spawn"
    );
    b.wait_for(ops::OP_NewZone).await;
    b.send(ops::OP_ReqClientSpawn, &[]);
    b.wait_for(ops::OP_WorldObjectsSent).await;
    b.send(ops::OP_WorldObjectsSent, &[]);
    b.wait_for(ops::OP_SpawnAppearance).await;
    b.send(ops::OP_ClientReady, &[]);
    b.pump(200).await;
    // OP_NewSpawn is encoded like OP_ZoneSpawns: a RoF2 OP_ZoneEntry. A's zone spawns (the zone controller)
    // are RoF2 OP_ZoneEntry packets too and come first.
    let mut seen = vec![];
    loop {
        let (_, ns) = a.wait_for(ops::OP_ZoneEntry).await;
        if ns.windows(names[1].len()).any(|w| w == names[1].as_bytes()) {
            break;
        }
        seen.push(String::from_utf8_lossy(&ns[..ns.len().min(24)]).into_owned());
        assert!(seen.len() < 8, "A gets B's spawn (got {seen:?})");
    }
    eq_clock::real::sleep(Duration::from_millis(100)).await;

    // ---- movement: A moves; B (within Range:ClientPositionUpdates) gets the update
    a.send(
        ops::OP_ClientUpdate,
        &client_update(my_id, 10.5, -20.25, 3.0, 512),
    );
    a.pump(100).await;
    // B's own zone-in positions of the mobs (SendMobPositions) come first
    let u = loop {
        let (_, upd) = b.wait_for(ops::OP_ClientUpdate).await;
        let u: PlayerPositionUpdateServer_Struct = pod::read(&upd).unwrap();
        if u.x_pos() == 84 {
            break u;
        }
    };
    // FloatToEQ19(x) = x * 8, heading kept as the EQ12 value
    assert_eq!(
        ({ u.spawn_id }, u.x_pos(), u.y_pos(), u.z_pos(), u.heading()),
        (my_id, 84, -162, 24, 512)
    );

    // ---- say reaches B (in range); OOC goes to world, world's relay reaches both
    a.say(8, b"", b"hello there");
    a.pump(100).await;
    let (_, cm) = b.wait_for(ops::OP_ChannelMessage).await;
    assert!(cm.windows(11).any(|w| w == b"hello there"));
    a.say(5, b"", b"ooc text");
    a.pump(100).await;
    let scm = w.expect_any(OP_CHANNEL_MESSAGE).await;
    let sc: ServerChannelMessage_Struct = pod::read(&scm).unwrap();
    assert_eq!(
        ({ sc.chan_num }, pod::cstr(&sc.from)),
        (5, names[0].as_bytes().to_vec())
    );
    assert_eq!(
        scm.len(),
        203 + 9,
        "sizeof(ServerChannelMessage_Struct) + strlen + 1"
    );
    assert_eq!(&scm[203..], b"ooc text\0");
    w.send(OP_CHANNEL_MESSAGE, &scm).await;
    let (_, cm) = b.wait_for(ops::OP_ChannelMessage).await;
    assert!(cm.windows(8).any(|w| w == b"ooc text"));
    // A heard its own say first (EntityList::ChannelMessage includes the sender)
    let (_, cm) = a.wait_for(ops::OP_ChannelMessage).await;
    assert!(cm.windows(11).any(|w| w == b"hello there"));
    let (_, cm) = a.wait_for(ops::OP_ChannelMessage).await;
    assert!(cm.windows(8).any(|w| w == b"ooc text"));

    // ---- /who all goes to world as ServerOP_Who; the reply goes back to the asker
    let mut who: eq_rof2::structs::rof2::Who_All_Struct = eq_rof2::pod::zeroed();
    who.r#type = 3;
    who.wrace = u32::MAX;
    who.wclass = u32::MAX;
    who.lvllow = u32::MAX;
    who.lvlhigh = u32::MAX;
    who.gmlookup = u32::MAX;
    who.guildid = u32::MAX;
    a.send(ops::OP_WhoAllRequest, eq_rof2::pod::bytes(&who));
    a.pump(100).await;
    let sw: ServerWhoAll_Struct = pod::read(&w.expect_any(OP_WHO).await).unwrap();
    assert_eq!(
        ({ sw.fromid }, pod::cstr(&sw.from)),
        (my_id as u32, names[0].as_bytes().to_vec())
    );
    let mut reply = vec![0u8; 64];
    reply[..4].copy_from_slice(&(my_id as u32).to_le_bytes());
    w.send(OP_WHO_ALL_REPLY, &reply).await;
    let (_, sm) = a.wait_for(ops::OP_SimpleMessage).await;
    assert_eq!(&sm[..4], &5029u32.to_le_bytes(), "WHOALL_NO_RESULTS");

    // ---- camp (at once for a GM, which disconnects it: `OnDisconnect`, an OP_Logout after it is not read): the
    // OP_LogoutReply, who-list removal, despawn, saved position. Both logout replies are 0x0000 in patch_RoF2.conf, so
    // they arrive with wire opcode 0.
    a.send(ops::OP_Camp, &[]);
    a.pump(400).await;
    let zero = eq_rof2::opcodes().eq_to_emu(0);
    a.wait_for(zero).await;
    let rm: ServerClientList_Struct = pod::read(&w.expect_any(OP_CLIENT_LIST).await).unwrap();
    assert_eq!(
        (rm.remove, pod::cstr(&rm.name)),
        (2, names[0].as_bytes().to_vec())
    );
    let (_, del) = b.wait_for(ops::OP_DeleteSpawn).await;
    assert_eq!(&del[..2], &my_id.to_le_bytes(), "B sees A despawn");
    eq_clock::real::sleep(Duration::from_millis(200)).await;
    let row: Option<(f32, f32, f32, f32, u32, u8)> = c
        .query_first(format!(
            "SELECT x, y, z, heading, zone_id, ingame FROM {PREFIX}character_data WHERE id = {}",
            cids[0]
        ))
        .await
        .unwrap();
    // EQ12toFloat(512) = 128
    assert_eq!(row, Some((10.5, -20.25, 3.0, 128.0, zone_id, 0)));
    drop(c);
    // ---- logout: SendLogoutPackets (OP_CancelTrade, OP_PreLogoutReply), then OP_LogoutReply
    b.send(ops::OP_Logout, &[]);
    b.pump(100).await;
    b.wait_for(ops::OP_CancelTrade).await;
    b.wait_for(zero).await;
    b.wait_for(zero).await;
    w.send(OP_SHUTDOWN_ALL, &[0]).await;
    let _ = eq_clock::real::timeout(Duration::from_secs(10), task).await;
}
