//! A fake RoF2 client casts, saves its buff, reconnects and observes the buff tick and fade.

use eq_formulas::mob::skill;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::db::Db;
use crate::itest::{BOOT_TABLES, FakeWorld, Scratch, db_pool, server, with_scratch_at};
use crate::itest_client::FakeClient;
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::{ServerConnectInfo, ServerZoneIncomingClient_Struct};

const ZONE_ID: u32 = 2;

#[tokio::test]
pub(crate) async fn casts_damage_heal_and_persistent_hot() {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping spell integration");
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
        ("base_data", "level = 5 AND class = 6"),
        ("npc_faction", ""),
        ("faction_list", ""),
        ("faction_list_mod", ""),
        ("faction_values", ""),
        ("skill_caps", ""),
        ("character_currency", ""),
        ("character_buffs", ""),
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
    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        seed(&db, id).await;
        run(db, id, name, account).await;
    })
    .await;
}

const DD: u16 = 901;
const HEAL: u16 = 902;
const HOT: u16 = 903;

async fn seed(db: &Db, id: u32) {
    let mut conn = db.conn().await.unwrap();
    let zone = db.t("zone");
    let ch = db.t("character_data");
    let skills = db.t("character_skills");
    let gems = db.t("character_memmed_spells");
    let npc = db.t("npc_types");
    let group = db.t("spawngroup");
    let entry = db.t("spawnentry");
    let spawn = db.t("spawn2");
    for sql in [
        format!("UPDATE {zone} SET cancombat=1, ruleset=0 WHERE zoneidnumber={ZONE_ID}"),
        format!(
            "UPDATE {ch} SET level=5, class=6, race=1, gm=1, cur_hp=15, mana=100, zone_id={ZONE_ID}, x=1, y=2, z=3, heading=0 WHERE id={id}"
        ),
        format!(
            "INSERT INTO {skills} (id, skill_id, value) VALUES ({id}, {}, 200)",
            skill::DEFENSE
        ),
        // a caster that holds its concentration: the hostile NPC's hits during a cast must not decide the test
        format!(
            "INSERT INTO {skills} (id, skill_id, value) VALUES ({id}, {}, 400)",
            skill::CHANNELING
        ),
        format!(
            "INSERT INTO {gems} (id, slot_id, spell_id) VALUES ({id}, 0, {DD}),({id}, 1, {HEAL}),({id}, 2, {HOT})"
        ),
        format!(
            "INSERT INTO {npc} (id,name,level,race,class,hp,mindmg,maxdmg,attack_delay,Accuracy,npc_faction_id,bodytype) VALUES (1,'Spell_Test_NPC',1,1,1,200,1,2,8,10000,0,1)"
        ),
        format!("INSERT INTO {group} (id,name) VALUES (1,'Spell test')"),
        format!("INSERT INTO {entry} (spawngroupID,npcID,chance) VALUES (1,1,100)"),
        format!(
            "INSERT INTO {spawn} (id,spawngroupID,zone,x,y,z,respawntime,variance) VALUES (1,1,'qeynos2',1.1,6,3,60,0)"
        ),
    ] {
        conn.query_drop(sql).await.unwrap();
    }
    let spells = db.t("spells_new");
    let slots = (2..=12)
        .map(|i| format!(",effectid{i}"))
        .collect::<String>();
    let blank = ",254".repeat(11);
    for (spell, effect, power, good, target, duration) in [
        (DD, 0, -5, 0, 5, 0),
        (HEAL, 0, 12, 1, 6, 0),
        (HOT, 100, 4, 1, 6, 1),
    ] {
        let formula = if duration == 0 { 0 } else { 3 };
        conn.query_drop(format!(
            "INSERT INTO {spells} (id,name,player_1,`range`,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,classes6,skill,resisttype,effectid1,effect_base_value1,formula1,short_buff_box{slots}) VALUES ({spell},'Spell test','PLAYER_1',50,100,0,0,1,{good},{target},{formula},{duration},1,24,0,{effect},{power},100,0{blank})"
        )).await.unwrap();
    }
}

fn cast(client: &mut FakeClient, slot: u32, spell: u16, target: u32) {
    let mut packet: eq_rof2::structs::rof2::CastSpell_Struct = eq_rof2::pod::zeroed();
    packet.slot = slot;
    packet.spell_id = u32::from(spell);
    packet.target_id = target;
    client.send(ops::OP_CastSpell, eq_rof2::pod::bytes(&packet));
}

fn spawn_id(packet: &[u8]) -> u32 {
    let offset = packet.iter().position(|&b| b == 0).unwrap() + 1;
    u32::from_le_bytes(packet[offset..offset + 4].try_into().unwrap())
}

async fn admit(world: &mut FakeWorld, id: u32, name: &str, account: u32) {
    let mut incoming: ServerZoneIncomingClient_Struct = pod::zeroed();
    incoming.zoneid = ZONE_ID;
    incoming.accid = account;
    incoming.charid = id;
    incoming.lsid = 1000;
    incoming.wid = 50;
    pod::strn0cpy(&mut incoming.charname, name.as_bytes());
    pod::strn0cpy(&mut incoming.lskey, b"lskey");
    world.send(OP_ZONE_INC_CLIENT, pod::bytes(&incoming)).await;
}

async fn zone_in(port: u16, name: &str) -> (FakeClient, Vec<u8>, u32, u32) {
    let mut client = FakeClient::connect(port).await;
    client.zone_entry(name.as_bytes());
    let (_, profile) = client.wait_for(ops::OP_PlayerProfile).await;
    let (_, mine) = client.wait_for(ops::OP_ZoneEntry).await;
    let (_, npc) = client.wait_for(ops::OP_ZoneEntry).await;
    assert!(npc.starts_with(b"Spell_Test_NPC"));
    client.wait_for(ops::OP_NewZone).await;
    client.send(ops::OP_ReqClientSpawn, &[]);
    client.wait_for(ops::OP_WorldObjectsSent).await;
    client.send(ops::OP_WorldObjectsSent, &[]);
    client.wait_for(ops::OP_SpawnAppearance).await;
    client.send(ops::OP_ClientReady, &[]);
    (client, profile, spawn_id(&mine), spawn_id(&npc))
}

async fn run(db: Db, id: u32, name: String, account: u32) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(zone.startup().await);
    assert!(zone.spells.is_valid(u32::from(HOT)));
    zone.rules.set("Logging:PlayerEventsQSProcess", "false");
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
    admit(&mut world, id, &name, account).await;
    loop {
        let (op, body) = world.msg().await;
        if op == OP_SET_ZONE && body[2] != 0 {
            break;
        }
    }

    let (mut client, _, myself, npc) = zone_in(port, &name).await;
    client
        .cast_until(|c| cast(c, 0, DD, npc), &[ops::OP_BeginCast])
        .await;
    client.wait_for(ops::OP_Action).await;
    let (_, damage) = client.wait_for(ops::OP_Damage).await;
    let hit = eq_rof2::pod::read::<eq_rof2::structs::rof2::CombatDamage_Struct>(&damage).unwrap();
    let (source, target, amount) = (hit.source, hit.target, hit.damage);
    assert_eq!((source, target, amount), (myself as u16, npc as u16, 5));
    client.wait_for(ops::OP_ManaChange).await;
    let (_, retaliation) = client.wait_for(ops::OP_Damage).await;
    let hit =
        eq_rof2::pod::read::<eq_rof2::structs::rof2::CombatDamage_Struct>(&retaliation).unwrap();
    let (source, target) = (hit.source, hit.target);
    assert_eq!((source, target), (npc as u16, myself as u16));

    client
        .cast_until(|c| cast(c, 1, HEAL, myself), &[ops::OP_Action])
        .await;
    let (_, hp) = client.wait_for(ops::OP_HPUpdate).await;
    assert!(u32::from_le_bytes(hp[2..6].try_into().unwrap()) > 15);
    client.wait_for(ops::OP_ManaChange).await;

    // the mana is taken first (OP_ManaChange), then the buff lands (the buff list, OP_BuffCreate): upstream sends no
    // OP_Buff duration packet to a RoF2 client when a buff is added (spell_effects.cpp:3869)
    client
        .cast_until(|c| cast(c, 2, HOT, myself), &[ops::OP_ManaChange])
        .await;
    // the buff list that holds the HoT (earlier buff lists may still be on their way)
    loop {
        let (_, list) = client.wait_for(ops::OP_BuffCreate).await;
        if list.windows(4).any(|w| w == u32::from(HOT).to_le_bytes()) {
            break;
        }
    }
    client.send(ops::OP_Logout, &[]);
    client.wait_for(ops::OP_CancelTrade).await;
    let mut conn = db.conn().await.unwrap();
    let saved = format!(
        "SELECT spell_id,ticsremaining FROM {} WHERE character_id={id} AND spell_id={HOT}",
        db.t("character_buffs")
    );
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let row: Option<(u16, i32)> = conn.query_first(&saved).await.unwrap();
            if row.is_some_and(|(spell, ticks)| spell == HOT && ticks >= 0) {
                break;
            }
            client.pump(50).await;
        }
    })
    .await
    .expect("HoT was not saved on logout");
    drop(conn);
    admit(&mut world, id, &name, account).await;
    client.pump(100).await;

    let (mut client, profile, _, _) = zone_in(port, &name).await;
    let mut needle = vec![5];
    needle.extend(u32::from(HOT).to_le_bytes());
    needle.push(2);
    assert!(profile.windows(needle.len()).any(|b| b == needle));
    client.wait_for(ops::OP_HPUpdate).await;
    let start = std::time::Instant::now();
    loop {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(20),
            "HoT never faded"
        );
        client.pump(100).await;
        if client.got.iter().any(|(op, body)| {
            *op == ops::OP_Buff
                && eq_rof2::pod::read::<eq_rof2::structs::rof2::SpellBuffPacket_Struct>(body)
                    .is_ok_and(|p| p.bufffade == 1 && p.buff.spellid == u32::from(HOT))
        }) {
            break;
        }
    }
    task.abort();
    let _ = task.await;
}
