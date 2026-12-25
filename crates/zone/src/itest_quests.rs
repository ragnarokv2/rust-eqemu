//! Lua quests in a real zone: a fake world boots Felwith B (felwitheb) from scratch table copies,
//! the quest directory is a temp dir with tiny original scripts, and a fake RoF2 client zones in,
//! targets Merchant_Tyslin and hails her. Checks EVENT_SPAWN, EVENT_TIMER (eq.set_timer),
//! EVENT_ENTER_ZONE (player.lua), EVENT_SAY (e.self:Say, AddEXP, SummonItem) and that a Lua error
//! in a handler does not stop the zone. EVENT_CONNECT and the guild member list come at a login
//! (`character_data.ingame`), not at a zone change.

use std::time::Duration;

use eq_rof2::ops;
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::db::Db;
use crate::itest::*;
use crate::itest_client::FakeClient;
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::*;

const ZONE: u32 = 62;
const SWORD: u32 = 1003;
const SAYLINK_ITEM: u32 = 0xF_FFFF;

fn rof2_spawn(b: &[u8]) -> Option<(Vec<u8>, u32)> {
    let n = b.iter().position(|&c| c == 0)?;
    let id = b.get(n + 1..n + 5)?;
    Some((
        b[..n].to_vec(),
        u32::from_le_bytes([id[0], id[1], id[2], id[3]]),
    ))
}

fn has(got: &[(eq_rof2::EmuOp, Vec<u8>)], op: eq_rof2::EmuOp, needle: &str) -> bool {
    got.iter()
        .any(|(o, d)| *o == op && d.windows(needle.len()).any(|w| w == needle.as_bytes()))
}

fn count(got: &[(eq_rof2::EmuOp, Vec<u8>)], needle: &str) -> usize {
    got.iter()
        .filter(|g| has(std::slice::from_ref(*g), ops::OP_SpecialMesg, needle))
        .count()
}

/// World's admission, then a zone-in up to OP_ClientReady.
async fn enter(w: &mut FakeWorld, ch: &(u32, String, u32), port: u16) -> FakeClient {
    w.send(OP_ZONE_INC_CLIENT, &incoming(ch)).await;
    eq_clock::real::sleep(Duration::from_millis(200)).await;
    let mut a = FakeClient::connect(port).await;
    a.zone_entry(ch.1.as_bytes());
    a.wait_for(ops::OP_NewZone).await;
    a.send(ops::OP_ReqClientSpawn, &[]);
    a.wait_for(ops::OP_WorldObjectsSent).await;
    a.send(ops::OP_WorldObjectsSent, &[]);
    a.wait_for(ops::OP_SpawnAppearance).await;
    a.got.clear();
    a.send(ops::OP_ClientReady, &[]);
    a.pump(1000).await;
    a
}

fn incoming(ch: &(u32, String, u32)) -> Vec<u8> {
    let mut inc: ServerZoneIncomingClient_Struct = pod::zeroed();
    inc.zoneid = ZONE;
    inc.accid = ch.2;
    inc.charid = ch.0;
    inc.lsid = 1000;
    inc.wid = 50;
    pod::strn0cpy(&mut inc.charname, ch.1.as_bytes());
    pod::strn0cpy(&mut inc.lskey, b"lskey");
    pod::to_vec(&inc)
}

#[tokio::test]
async fn lua_quests_spawn_timer_enter_zone_say_and_errors() {
    let Some(pool) = db_pool().await else { return };
    let chars: Vec<(u32, String, u32)> = {
        let mut c = pool.get_conn().await.unwrap();
        c.query("SELECT id, name, account_id FROM character_data WHERE deleted_at IS NULL ORDER BY id LIMIT 1")
            .await
            .unwrap()
    };
    pool.disconnect().await.ok();
    let Some(ch) = chars.first().cloned() else {
        eprintln!("need a character in character_data, skipping");
        return;
    };
    let w_char = format!("id = {}", ch.0);
    let groups = "SELECT spawngroupID FROM spawn2 WHERE zone = 'felwitheb'".to_string();
    let tables: Vec<(&str, String)> = vec![
        ("account", format!("id = {}", ch.2)),
        ("character_data", w_char.clone()),
        ("guild_members", format!("char_id = {}", ch.0)),
        ("guilds", String::new()),
        ("guild_ranks", ".".into()),
        ("guild_permissions", String::new()),
        ("character_currency", w_char.clone()),
        ("character_bind", w_char.clone()),
        ("character_skills", w_char.clone()),
        ("character_spells", ".".into()),
        ("character_memmed_spells", ".".into()),
        ("character_languages", w_char.clone()),
        ("character_material", w_char.clone()),
        ("character_bandolier", ".".into()),
        ("character_potionbelt", ".".into()),
        ("character_leadership_abilities", w_char.clone()),
        ("zone_flags", format!("charID = {}", ch.0)),
        ("data_buckets", format!("character_id = {}", ch.0)),
        ("trader", String::new()),
        ("spells_new", ".".into()),
        ("items", ".".into()),
        ("inventory", ".".into()),
        ("character_item_recast", ".".into()),
        ("character_evolving_items", ".".into()),
        ("inventory_snapshots", ".".into()),
        ("sharedbank", ".".into()),
        ("spawn2", "zone = 'felwitheb'".into()),
        ("spawngroup", format!("id IN ({groups})")),
        ("spawnentry", format!("spawngroupID IN ({groups})")),
        (
            "npc_types",
            format!("id IN (SELECT npcID FROM spawnentry WHERE spawngroupID IN ({groups}))"),
        ),
        ("npc_types_tint", "*".into()),
        (
            "spawn2_disabled",
            "spawn2_id IN (SELECT id FROM spawn2 WHERE zone = 'felwitheb')".into(),
        ),
        ("spawn_conditions", "zone = 'felwitheb'".into()),
        ("spawn_condition_values", "zone = 'felwitheb'".into()),
        ("spawn_events", "zone = 'felwitheb'".into()),
        ("grid", format!("zoneid = {ZONE}")),
        ("grid_entries", format!("zoneid = {ZONE}")),
        ("saylink", ".".into()),
    ];
    let mut all: Vec<(&str, &str)> = BOOT_TABLES.to_vec();
    all.extend(
        tables
            .iter()
            .map(|(t, w)| (*t, if w == "." { "" } else { w.as_str() })),
    );
    with_scratch(&all, move |db| async move { run(db, ch).await }).await;
}

async fn run(db: Db, ch: (u32, String, u32)) {
    let mut c = db.conn().await.unwrap();
    // a synthetic sword for SummonItem
    c.query_drop(format!(
        "INSERT INTO {PREFIX}items (id, Name, idfile, nodrop, norent, slots, classes, races, itemtype, size, damage, delay) \
         VALUES ({SWORD}, 'Test Sword', 'IT63', 1, 1, 24576, 65535, 65535, 0, 2, 5, 20)"
    ))
    .await
    .unwrap();
    c.query_drop(format!(
        "UPDATE {PREFIX}zone SET zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE}"
    ))
    .await
    .unwrap();
    // the character stands next to Merchant_Tyslin (spawn 8820; Range:Say is 15)
    let (sx, sy, sz): (f32, f32, f32) = c
        .query_first(format!(
            "SELECT x, y, z FROM {PREFIX}spawn2 WHERE id = 8820"
        ))
        .await
        .unwrap()
        .expect("spawn2 8820");
    c.query_drop(format!(
        "UPDATE {PREFIX}character_data SET zone_id = {ZONE}, x = {}, y = {}, z = {sz}, heading = 0, exp = 1000, e_percent_to_aa = 0, ingame = 1, last_login = 12345",
        sx + 3.0,
        sy
    ))
    .await
    .unwrap();

    // a guild of its own, for the member list a login gets
    for q in [
        format!("DELETE FROM {PREFIX}guild_members"),
        format!(
            "INSERT INTO {PREFIX}guilds (id, name, leader, motd, motd_setter, channel, url) VALUES (1, 'Testers', {}, '', '', '', '')",
            ch.0
        ),
        format!(
            "INSERT INTO {PREFIX}guild_members (char_id, guild_id, `rank`, public_note) VALUES ({}, 1, 1, '')",
            ch.0
        ),
    ] {
        c.query_drop(q).await.unwrap();
    }

    // original quest scripts in a temp dir (a spawn log file, a repeating timer, hail, an error)
    let dir = std::env::temp_dir().join(format!("zz_rustquests_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let zdir = dir.join("felwitheb");
    std::fs::create_dir_all(&zdir).unwrap();
    let log = dir.join("spawn.log");
    let lua_log = log.to_string_lossy().replace('\\', "/");
    std::fs::write(
        zdir.join("Merchant_Tyslin.lua"),
        format!(
            r#"
function event_spawn(e)
  local f = io.open("{lua_log}", "a")
  f:write("spawn " .. e.self:GetName() .. "\n")
  f:close()
  eq.set_timer("tick", 400)
end
function event_timer(e)
  e.self:Emote("timer fired " .. e.timer)
end
function event_say(e)
  if e.message:findi("boom") then
    error("deliberate test error")
  elseif e.message == "move" then
    e.other:MovePC(61, 0, 0, 0, 0)
  elseif e.message == "the quest" then
    e.self:Say("Quest accepted")
  elseif e.message:findi("links") then
    e.self:Say("Ask about [the quest] now")
    e.other:Message(315, "Merchant Tyslin whispers, '[the whisper] and [ not one]'")
  elseif e.message:findi("hail") then
    e.self:Say("Greetings, " .. e.other:GetName() .. "! Level " .. e.other:GetLevel())
    e.self:Say("Take this [" .. eq.item_link({SWORD}) .. "]")
    e.other:AddEXP(150)
    e.other:SummonItem({SWORD})
  end
end
"#
        ),
    )
    .unwrap();
    // string.findi: a case-insensitive find, what the stock quests/global/script_init.lua provides
    std::fs::create_dir_all(dir.join("global")).unwrap();
    std::fs::write(
        dir.join("global").join("script_init.lua"),
        "function string.findi(s, p) return string.find(string.lower(s), string.lower(p), 1, true) end
",
    )
    .unwrap();
    std::fs::write(
        zdir.join("player.lua"),
        "function event_enter_zone(e) e.self:Message(15, 'Welcome to the test, ' .. e.self:GetName()) end
function event_connect(e) e.self:Message(15, 'Connected, ' .. e.self:GetName() .. ', last ' .. e.last_login) end\n",
    )
    .unwrap();

    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let wport = l.local_addr().unwrap().port();
    let (mut s, rx) = server(wport, db.clone(), vec![]);
    s.cfg.dir = std::path::PathBuf::from(std::env::var("EQEMU_SERVER_DIR").unwrap());
    s.cfg.map_dir = "maps".into();
    s.cfg.quest_dir = dir.to_string_lossy().into_owned();
    assert!(s.startup().await);
    let task = tokio::spawn(serve(s, rx, ".".into(), 0));
    let mut w = FakeWorld::accept(&l).await;
    w.frame().await;
    while w.msg().await.0 != OP_LS_ZONE_BOOT {}
    let port = {
        let u = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        u.local_addr().unwrap().port()
    };
    let mut sci: ServerConnectInfo = pod::zeroed();
    sci.port = port;
    w.send(OP_SET_CONNECT_INFO, pod::bytes(&sci)).await;
    w.send(OP_ZONE_INC_CLIENT, &incoming(&ch)).await;
    loop {
        let (op, d) = w.msg().await;
        if op == OP_SET_ZONE && d[2] != 0 {
            break;
        }
    }
    eq_clock::real::sleep(Duration::from_millis(200)).await;

    // EVENT_SPAWN ran for the NPCs as they spawned at boot
    let spawned = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        spawned.contains("spawn Merchant_Tyslin000"),
        "event_spawn wrote its log: {spawned:?}"
    );

    // ---- zone in
    let mut a = FakeClient::connect(port).await;
    a.zone_entry(ch.1.as_bytes());
    a.wait_for(ops::OP_ZoneEntry).await;
    let mut tyslin = None;
    loop {
        let (_, (o, b)) = a.wait_for_any(&[ops::OP_ZoneEntry, ops::OP_NewZone]).await;
        if o == ops::OP_NewZone {
            break;
        }
        if let Some((n, id)) = rof2_spawn(&b)
            && n.starts_with(b"Merchant_Tyslin")
        {
            tyslin = Some(id);
        }
    }
    let tyslin = tyslin.expect("Merchant_Tyslin spawned") as u16;
    a.send(ops::OP_ReqClientSpawn, &[]);
    a.wait_for(ops::OP_WorldObjectsSent).await;
    a.send(ops::OP_WorldObjectsSent, &[]);
    a.wait_for(ops::OP_SpawnAppearance).await;
    a.send(ops::OP_ClientReady, &[]);
    a.pump(300).await;

    // EVENT_ENTER_ZONE: player.lua's Message
    let welcome = format!("Welcome to the test, {}", ch.1);
    // a login (world set `ingame`): EVENT_CONNECT once, and the guild member list
    let connected = format!("Connected, {}", ch.1);
    assert_eq!(count(&a.got, &connected), 1, "event_connect at login");
    // the script gets the row's value as loaded, not this entry's stamp
    let last = format!("{connected}, last 12345");
    assert!(has(&a.got, ops::OP_SpecialMesg, &last), "e.last_login");
    assert!(a.got.iter().any(|g| g.0 == ops::OP_GuildMemberList));
    assert!(
        has(&a.got, ops::OP_SpecialMesg, &welcome),
        "enter_zone message; got {:?}",
        a.got.iter().map(|g| g.0).collect::<Vec<_>>()
    );

    // EVENT_TIMER: the spawn event's repeating timer emotes at the client (GENERIC_EMOTE)
    let t0 = eq_clock::real::now();
    while !has(&a.got, ops::OP_FormattedMessage, "timer fired tick")
        && t0.elapsed() < Duration::from_secs(30)
    {
        a.pump(100).await;
    }
    assert!(
        has(&a.got, ops::OP_FormattedMessage, "timer fired tick"),
        "event_timer emote"
    );
    assert!(has(&a.got, ops::OP_FormattedMessage, "Merchant Tyslin"));
    a.got.clear();

    // ---- EVENT_SAY: target her and hail (/say)
    a.send(ops::OP_TargetMouse, &(tyslin as u32).to_le_bytes());
    a.pump(100).await;
    a.say(8, b"", b"Hail, Merchant Tyslin");
    let t0 = eq_clock::real::now();
    let greeting = format!("Greetings, {}! Level", ch.1);
    while !(has(&a.got, ops::OP_FormattedMessage, &greeting)
        && a.got.iter().any(|g| g.0 == ops::OP_ItemPacket))
        && t0.elapsed() < Duration::from_secs(30)
    {
        a.pump(100).await;
    }
    assert!(
        has(&a.got, ops::OP_FormattedMessage, &greeting),
        "the NPC answered via e.self:Say"
    );
    // the sword is in no inventory of the zone yet (SummonItem runs after the event): the link
    // is read from the items table, not empty
    assert!(
        has(&a.got, ops::OP_FormattedMessage, "Test Sword"),
        "eq.item_link of an item the zone had not read"
    );
    assert!(
        a.got
            .iter()
            .any(|(o, d)| *o == ops::OP_SimpleMessage && d[..4] == 138u32.to_le_bytes()),
        "GAIN_XP after AddEXP"
    );
    assert!(
        a.got.iter().any(|g| g.0 == ops::OP_ItemPacket),
        "SummonItem put the sword on the cursor"
    );
    a.got.clear();

    // ---- [brackets] in Say and Message become saylinks (Chat:AutoInjectSaylinksTo*); a click says the text
    a.say(8, b"", b"links");
    let t0 = eq_clock::real::now();
    while !has(&a.got, ops::OP_SpecialMesg, "the whisper") && t0.elapsed() < Duration::from_secs(5)
    {
        a.pump(100).await;
    }
    let link = |op, text: &str| {
        a.got.iter().filter(|(o, _)| *o == op).find_map(|(_, d)| {
            let s = String::from_utf8_lossy(d).into_owned();
            let at = s.find("\u{12}0FFFFF")?;
            let body = s.get(at + 1..at + 57)?.to_string();
            s[at + 57..]
                .starts_with(&format!("{text}\u{12}"))
                .then_some(body)
        })
    };
    let body = link(ops::OP_FormattedMessage, "the quest").expect("Say carries a saylink");
    link(ops::OP_SpecialMesg, "the whisper").expect("Message carries a saylink");
    assert!(
        has(&a.got, ops::OP_SpecialMesg, "[ not one]"),
        "a space touching a bracket stays text"
    );
    assert!(!has(&a.got, ops::OP_FormattedMessage, "[the quest]"));
    a.got.clear();
    // the click: item 0xFFFFF with the saylink id in the first augment says the phrase to the NPC
    let mut click = [0u8; 52];
    click[..4].copy_from_slice(&SAYLINK_ITEM.to_le_bytes());
    let say_id = u32::from_str_radix(&body[6..11], 16).unwrap();
    click[4..8].copy_from_slice(&say_id.to_le_bytes());
    a.send(ops::OP_ItemLinkClick, &click);
    let t0 = eq_clock::real::now();
    while !has(&a.got, ops::OP_FormattedMessage, "Quest accepted")
        && t0.elapsed() < Duration::from_secs(5)
    {
        a.pump(100).await;
    }
    assert!(
        has(&a.got, ops::OP_FormattedMessage, "Quest accepted"),
        "clicking the link fired event_say with its text"
    );
    a.got.clear();

    // ---- a Lua error in the handler: logged, the zone and the quests keep working
    a.say(8, b"", b"boom");
    a.pump(300).await;
    a.say(8, b"", b"hail again");
    let t0 = eq_clock::real::now();
    while !has(&a.got, ops::OP_FormattedMessage, &greeting)
        && t0.elapsed() < Duration::from_secs(30)
    {
        a.pump(100).await;
    }
    assert!(
        has(&a.got, ops::OP_FormattedMessage, &greeting),
        "still answers after a Lua error"
    );

    // ---- zoning: the leaving zone writes `ingame` = 0, so the next zone-in is no login
    let ingame = format!(
        "SELECT ingame FROM {PREFIX}character_data WHERE id = {}",
        ch.0
    );
    a.say(8, b"", b"move");
    a.wait_for(ops::OP_RequestClientZoneChange).await;
    let mut zc: eq_rof2::structs::rof2::ZoneChange_Struct = eq_rof2::pod::zeroed();
    pod::strn0cpy(&mut zc.char_name, ch.1.as_bytes());
    zc.zoneID = 61;
    a.got.clear();
    a.send(ops::OP_ZoneChange, eq_rof2::pod::bytes(&zc));
    a.pump(500).await;
    let mut ztz: ZoneToZone_Struct =
        pod::read(&w.expect_any(OP_ZONE_TO_ZONE_REQUEST).await).unwrap();
    ztz.response = 1;
    w.send(OP_ZONE_TO_ZONE_REQUEST, pod::bytes(&ztz)).await;
    a.wait_for(ops::OP_ZoneChange).await;
    assert_eq!(c.query_first::<u8, _>(&ingame).await.unwrap(), Some(0));
    drop(a);
    c.query_drop(format!(
        "UPDATE {PREFIX}character_data SET zone_id = {ZONE} WHERE id = {}",
        ch.0
    ))
    .await
    .unwrap();
    let mut a = enter(&mut w, &ch, port).await;
    assert!(has(&a.got, ops::OP_SpecialMesg, &welcome), "enter_zone");
    assert_eq!(
        count(&a.got, &connected),
        0,
        "no event_connect at a zone change"
    );
    assert!(!a.got.iter().any(|g| g.0 == ops::OP_GuildMemberList));
    a.got.clear();

    // ---- the experience and the items reach the database (logout saves the character)
    a.send(ops::OP_Logout, &[]);
    let t0 = eq_clock::real::now();
    let (mut exp, mut items) = (0u32, 0u32);
    while t0.elapsed() < Duration::from_secs(30) {
        a.pump(100).await;
        exp = c
            .query_first(format!(
                "SELECT exp FROM {PREFIX}character_data WHERE id = {}",
                ch.0
            ))
            .await
            .unwrap()
            .unwrap_or(0);
        items = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {PREFIX}inventory WHERE character_id = {} AND item_id = {SWORD}",
                ch.0
            ))
            .await
            .unwrap()
            .unwrap_or(0);
        if exp > 1000 && items == 2 {
            break;
        }
    }
    // AddEXP goes through the kill-experience path (race/class/level modifiers and caps apply)
    assert!(exp > 1000, "AddEXP raised the saved experience: {exp}");
    assert_eq!(items, 2, "two swords summoned");

    // ---- camp and log in again: world sets `ingame`, EVENT_CONNECT fires again
    assert_eq!(c.query_first::<u8, _>(&ingame).await.unwrap(), Some(0));
    c.query_drop(format!(
        "UPDATE {PREFIX}character_data SET ingame = 1 WHERE id = {}",
        ch.0
    ))
    .await
    .unwrap();
    drop(a);
    let a = enter(&mut w, &ch, port).await;
    assert_eq!(
        count(&a.got, &connected),
        1,
        "event_connect at the next login"
    );
    assert!(a.got.iter().any(|g| g.0 == ops::OP_GuildMemberList));
    drop(c);
    w.send(OP_SHUTDOWN_ALL, &[0]).await;
    let _ = eq_clock::real::timeout(Duration::from_secs(10), task).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// EVENT_DEATH and EVENT_DEATH_COMPLETE after a kill by a fake client (the combat test's setup:
/// a level 1 character punching a 9 hp NPC in North Qeynos), and a Lua error in a death handler.
#[tokio::test]
async fn lua_quests_death_events_after_a_kill() {
    use eq_formulas::mob::skill;
    const ZONE_ID: u32 = 2;
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping");
        return;
    };
    let id_filter = format!("id = {id}");
    let char_filter = format!("char_id = {id}");
    let acct_filter = format!("id = {account}");
    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([
        ("character_data", id_filter.as_str()),
        ("account", acct_filter.as_str()),
        ("guild_members", char_filter.as_str()),
        ("character_bind", id_filter.as_str()),
        ("base_data", "level = 1 AND class = 1"),
        ("npc_faction", ""),
        ("faction_list", ""),
        ("faction_list_mod", ""),
        ("faction_values", ""),
        ("skill_caps", ""),
        ("character_currency", ""),
        ("character_skills", ""),
        ("character_spells", ""),
        ("character_memmed_spells", ""),
        ("character_languages", ""),
        ("character_material", ""),
        ("character_bandolier", ""),
        ("character_potionbelt", ""),
        ("character_leadership_abilities", ""),
        ("zone_flags", ""),
        ("data_buckets", ""),
        ("trader", ""),
        ("spells_new", ""),
        ("inventory", ""),
        ("sharedbank", ""),
        ("items", ""),
        ("character_item_recast", ""),
        ("character_evolving_items", ""),
        ("inventory_snapshots", ""),
    ]);
    with_scratch(&tables, move |db| async move {
        let mut c = db.conn().await.unwrap();
        let (character, zone, spawn, group, entry, npc, skills, rules) = (
            db.t("character_data"),
            db.t("zone"),
            db.t("spawn2"),
            db.t("spawngroup"),
            db.t("spawnentry"),
            db.t("npc_types"),
            db.t("character_skills"),
            db.t("rule_values"),
        );
        for statement in [
            format!("UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"),
            format!("UPDATE {character} SET level = 1, class = 1, race = 1, gm = 0, exp = 100, e_percent_to_aa = 0, exp_enabled = 1, cur_hp = 200, zone_id = {ZONE_ID}, x = 1, y = 2, z = 3, heading = 0 WHERE id = {id}"),
            format!("UPDATE {rules} SET rule_value = '100' WHERE rule_name = 'Aggro:ClientAggroCheckIdleInterval'"),
            format!("INSERT INTO {skills} (id, skill_id, value) VALUES ({id}, {}, 100), ({id}, {}, 45)", skill::OFFENSE, skill::HAND_TO_HAND),
            format!("INSERT INTO {npc} (id, name, level, race, class, hp, mindmg, maxdmg, attack_delay, Accuracy, AGI, npc_faction_id, bodytype, spawn_limit) VALUES (1, 'Combat_Test_NPC', 1, 1, 1, 9, 1, 1, 30, 10000, 1, 0, 1, 1)"),
            format!("INSERT INTO {group} (id, name) VALUES (1, 'Combat test group')"),
            format!("INSERT INTO {entry} (spawngroupID, npcID, chance) VALUES (1, 1, 100)"),
            format!("INSERT INTO {spawn} (id, spawngroupID, zone, x, y, z, respawntime, variance) VALUES (1, 1, 'qeynos2', 1.1, 6, 3, 60, 0)"),
        ] {
            c.query_drop(statement).await.unwrap();
        }
        drop(c);

        let dir = std::env::temp_dir().join(format!("zz_rustquests_d_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("qeynos2")).unwrap();
        let log = dir.join("death.log");
        let lua_log = log.to_string_lossy().replace('\\', "/");
        // death logs the event fields; death_complete (which gets no `e.killed`, attack.cpp:2992) logs the
        // corpse, messages the killer and then
        // raises an error (the zone must carry on)
        std::fs::write(
            dir.join("qeynos2").join("Combat_Test_NPC.lua"),
            format!(
                r#"
local function log(line)
  local f = io.open("{lua_log}", "a")
  f:write(line .. "\n")
  f:close()
end
function event_death(e)
  log("death killer=" .. e.killer_id .. " other=" .. e.other:GetName() .. " damage>0=" .. tostring(e.damage > 0))
end
function event_death_complete(e)
  log("complete killer=" .. e.killer_id .. " entity=" .. e.killed_entity_id .. " corpse=" .. e.corpse:GetID())
  e.other:Message(15, "You slew " .. e.self:GetName() .. " killed " .. tostring(e.killed))
  log("spawned missing type valid=" .. tostring(eq.spawn2(987654, 0, 0, 1, 2, 3, 0).valid))
  log("spawned known type valid=" .. tostring(eq.spawn2(1, 0, 0, 1, 2, 3, 0).valid))
  error("deliberate error in death_complete")
end
"#
            ),
        )
        .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
        zone.cfg.quest_dir = dir.to_string_lossy().into_owned();
        assert!(zone.startup().await);
        zone.rules.set("Combat:UseRevampHandToHand", "false");
        let task = tokio::spawn(serve(zone, rx, ".".into(), 0));
        let mut world = FakeWorld::accept(&listener).await;
        world.frame().await;
        world.expect_any(OP_LS_ZONE_BOOT).await;
        let port = UdpSocket::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut connect: ServerConnectInfo = pod::zeroed();
        connect.port = port;
        world.send(OP_SET_CONNECT_INFO, pod::bytes(&connect)).await;
        let mut incoming: ServerZoneIncomingClient_Struct = pod::zeroed();
        incoming.zoneid = ZONE_ID;
        incoming.accid = account;
        incoming.charid = id;
        incoming.lsid = 1000;
        incoming.wid = 50;
        pod::strn0cpy(&mut incoming.charname, name.as_bytes());
        pod::strn0cpy(&mut incoming.lskey, b"lskey");
        world.send(OP_ZONE_INC_CLIENT, pod::bytes(&incoming)).await;
        loop {
            let (op, body) = world.msg().await;
            if op == OP_SET_ZONE && body[2] != 0 {
                break;
            }
        }
        let mut client = FakeClient::connect(port).await;
        client.zone_entry(name.as_bytes());
        let (_, self_spawn) = client.wait_for(ops::OP_ZoneEntry).await;
        let (_, npc_spawn) = client.wait_for(ops::OP_ZoneEntry).await;
        assert!(npc_spawn.starts_with(b"Combat_Test_NPC"));
        let spawn_id = |b: &[u8]| {
            let off = b.iter().position(|&c| c == 0).unwrap() + 1;
            u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
        };
        let (myself, target) = (spawn_id(&self_spawn), spawn_id(&npc_spawn));
        client.wait_for(ops::OP_NewZone).await;
        client.send(ops::OP_ReqClientSpawn, &[]);
        client.wait_for(ops::OP_WorldObjectsSent).await;
        client.send(ops::OP_WorldObjectsSent, &[]);
        client.wait_for(ops::OP_SpawnAppearance).await;
        client.send(ops::OP_ClientReady, &[]);
        client.send(ops::OP_TargetMouse, &target.to_le_bytes());
        client.wait_for(ops::OP_MobHealth).await;
        client.send(ops::OP_AutoAttack, &[1, 0, 0, 0]);
        // the NPC hits for 1 every 3 s, so the level 1 player outlives the 50 s below
        let start = eq_clock::real::now();
        loop {
            assert!(start.elapsed() < Duration::from_secs(50), "NPC did not die");
            let (_, (op, body)) = client
                .wait_for_any(&[ops::OP_Damage, ops::OP_HPUpdate, ops::OP_Death])
                .await;
            if op == ops::OP_Death {
                // Death_Struct: the spawn id of who died comes first
                let dead = u32::from_le_bytes(body[..4].try_into().unwrap());
                assert_eq!(dead, target, "the NPC is the one that died (the player is {myself})");
                break;
            }
        }
        client.send(ops::OP_AutoAttack, &[0, 0, 0, 0]);
        // the killer's message from event_death_complete (queued before that handler's error)
        let t0 = eq_clock::real::now();
        while !has(&client.got, ops::OP_SpecialMesg, "You slew Combat_Test_NPC000 killed nil")
            && t0.elapsed() < Duration::from_secs(30)
        {
            client.pump(100).await;
        }
        let lines = std::fs::read_to_string(&log).unwrap_or_default();
        // what the script logged and what did arrive tell a handler that never ran from a message that
        // was lost
        let seen: Vec<_> = client.got.iter().map(|(o, _)| *o).collect();
        assert!(
            has(&client.got, ops::OP_SpecialMesg, "You slew Combat_Test_NPC000 killed nil"),
            "the killer got the message from event_death_complete; the script logged {lines:?}; the {} packets after the death: {seen:?}",
            seen.len()
        );
        let want_death = format!("death killer={myself} other={name} damage>0=true");
        let want_complete = format!("complete killer={myself} entity={target} corpse={target}");
        assert!(lines.contains(&want_death), "event_death: {lines:?}");
        assert!(
            lines.contains(&want_complete),
            "event_death_complete: {lines:?}"
        );
        // QuestManager::spawn2 answers nil for a type without a npc_types row
        assert!(
            lines.contains("spawned missing type valid=false")
                && lines.contains("spawned known type valid=true"),
            "eq.spawn2: {lines:?}"
        );
        assert!(
            lines.find(&want_death) < lines.find(&want_complete),
            "death comes first"
        );
        task.abort();
        let _ = task.await;
        let _ = std::fs::remove_dir_all(&dir);
    })
    .await;
}
