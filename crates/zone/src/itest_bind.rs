//! A fake RoF2 client casts Bind Affinity (the character_bind row changes) and a gate (the zone
//! change request to the bind).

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
const BIND: u16 = 911;
const GATE: u16 = 912;

#[tokio::test]
pub(crate) async fn bind_affinity_saves_the_bind_row_and_a_gate_goes_there() {
    scenario(false).await;
}

/// A gate to a bind in another zone saves the character at the exact bind point (not the zone's
/// safe point) for the zone that boots there.
#[tokio::test]
pub(crate) async fn a_gate_to_another_zone_saves_the_exact_bind_coordinates() {
    scenario(true).await;
}

async fn scenario(cross: bool) {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping bind integration");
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
        seed(&db, id, cross).await;
        run(db, id, name, account, cross).await;
    })
    .await;
}

async fn seed(db: &Db, id: u32, cross: bool) {
    let mut conn = db.conn().await.unwrap();
    let zone = db.t("zone");
    let ch = db.t("character_data");
    let gems = db.t("character_memmed_spells");
    let bind = db.t("character_bind");
    let npc = db.t("npc_types");
    let group = db.t("spawngroup");
    let entry = db.t("spawnentry");
    let spawn = db.t("spawn2");
    for sql in [
        format!("UPDATE {zone} SET cancombat=1, canbind=2, ruleset=0 WHERE zoneidnumber={ZONE_ID}"),
        format!(
            "UPDATE {ch} SET level=5, class=6, race=1, gm=0, cur_hp=15, mana=100, zone_id={ZONE_ID}, x=0, y=2, z=3, heading=0 WHERE id={id}"
        ),
        format!("DELETE FROM {bind} WHERE id={id}"),
        // slot 0 in qeynos (zone 1); the safe point of that zone is somewhere else
        if cross {
            format!(
                "INSERT INTO {bind} (id,slot,zone_id,instance_id,x,y,z,heading) VALUES ({id},0,1,0,0,0,9.5,64)"
            )
        } else {
            format!("DELETE FROM {bind} WHERE id={id}")
        },
        format!(
            "INSERT INTO {gems} (id, slot_id, spell_id) VALUES ({id}, 0, {BIND}),({id}, 1, {GATE})"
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
    for (spell, effect, base, limit) in [(BIND, 25, 1, 0), (GATE, 26, 100, 1)] {
        conn.query_drop(format!(
            "INSERT INTO {spells} (id,name,player_1,`range`,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,classes6,skill,resisttype,effectid1,effect_base_value1,effect_limit_value1,formula1{slots}) VALUES ({spell},'Bind test','PLAYER_1',50,100,0,0,1,1,6,0,0,1,24,0,{effect},{base},{limit},100{blank})"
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

/// Does the RoF2 spawn packet carry a position block at (x, y)? (z carries the model offset)
fn spawn_is_at(packet: &[u8], at: [f32; 2]) -> bool {
    use crate::client::float_to_eq19 as eq;
    packet.windows(20).any(|w| {
        let Ok(p) = eq_rof2::pod::read::<eq_rof2::structs::rof2::Spawn_Struct_Position>(w) else {
            return false;
        };
        p.x() == eq(at[0]) && p.y() == eq(at[1])
    })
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

async fn zone_in(port: u16, name: &str) -> (FakeClient, u32) {
    let mut client = FakeClient::connect(port).await;
    client.zone_entry(name.as_bytes());
    client.wait_for(ops::OP_PlayerProfile).await;
    let (_, mine) = client.wait_for(ops::OP_ZoneEntry).await;
    let (_, npc) = client.wait_for(ops::OP_ZoneEntry).await;
    assert!(npc.starts_with(b"Spell_Test_NPC"));
    client.wait_for(ops::OP_NewZone).await;
    client.send(ops::OP_ReqClientSpawn, &[]);
    client.wait_for(ops::OP_WorldObjectsSent).await;
    client.send(ops::OP_WorldObjectsSent, &[]);
    client.wait_for(ops::OP_SpawnAppearance).await;
    client.send(ops::OP_ClientReady, &[]);
    // the zone-in puts the client where the character row says
    assert!(spawn_is_at(&mine, [0.0, 2.0]), "spawned elsewhere");
    (client, spawn_id(&mine))
}

async fn run(db: Db, id: u32, name: String, account: u32, cross: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(zone.startup().await);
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

    let (mut client, myself) = zone_in(port, &name).await;
    if cross {
        client
            .cast_until(
                |c| cast(c, 1, GATE, myself),
                &[ops::OP_RequestClientZoneChange],
            )
            .await;
        let mut zc: eq_rof2::structs::rof2::ZoneChange_Struct = eq_rof2::pod::zeroed();
        pod::strn0cpy(&mut zc.char_name, name.as_bytes());
        zc.zoneID = 1;
        // the next zone reads more than the character row: a row only the whole save writes
        let currency = db.t("character_currency");
        let mut conn = db.conn().await.unwrap();
        conn.query_drop(format!("DELETE FROM {currency} WHERE id={id}"))
            .await
            .unwrap();
        client.send(ops::OP_ZoneChange, eq_rof2::pod::bytes(&zc));
        // the client goes to world on the OP_PreLogoutReply (wire opcode 0): by then the row names
        // the new zone and world was asked, or world would send the client back to this zone
        let zero = eq_rof2::opcodes().eq_to_emu(0);
        eq_clock::real::timeout(std::time::Duration::from_secs(30), client.wait_for(zero))
            .await
            .expect("no OP_PreLogoutReply");
        world.expect_any(OP_ZONE_TO_ZONE_REQUEST).await;
        let saved: Option<u32> = conn
            .query_first(format!("SELECT COUNT(*) FROM {currency} WHERE id={id}"))
            .await
            .unwrap();
        assert_eq!(saved, Some(1), "world was asked before the whole save");
        let query = format!(
            "SELECT zone_id, x, y, z, heading FROM {} WHERE id={id}",
            db.t("character_data")
        );
        let row: Option<(u32, f32, f32, f32, f32)> = conn.query_first(&query).await.unwrap();
        assert_eq!(
            row,
            Some((1, 0.0, 0.0, 9.5, 64.0)),
            "the character was not saved in the bind zone before the logout reply"
        );
        task.abort();
        let _ = task.await;
        return;
    }
    client
        .cast_until(|c| cast(c, 0, BIND, myself), &[ops::OP_Action])
        .await;
    client.wait_for(ops::OP_Damage).await;
    let mut conn = db.conn().await.unwrap();
    let query = format!(
        "SELECT zone_id, x, y, z FROM {} WHERE id={id} AND slot=0",
        db.t("character_bind")
    );
    eq_clock::real::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let row: Option<(u32, f32, f32, f32)> = conn.query_first(&query).await.unwrap();
            if let Some(row) = row {
                assert_eq!(row, (ZONE_ID, 0.0, 2.0, 3.0));
                break;
            }
            client.pump(50).await;
        }
    })
    .await
    .expect("the bind row was not saved");
    client
        .cast_until(
            |c| cast(c, 1, GATE, myself),
            &[ops::OP_RequestClientZoneChange],
        )
        .await;
    task.abort();
    let _ = task.await;
}

/// `Client::UnmemSpellAll` (a death with `Character:UnmemSpellsOnDeath`) goes through `UnmemSpell`, which deletes the
/// saved row of the gem at once: a gem that stayed saved came back memorized at the zone-in of the respawn.
#[tokio::test]
pub(crate) async fn a_death_deletes_the_saved_gems() {
    let tables = [("character_memmed_spells", "")];
    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        let t = db.t("character_memmed_spells");
        let mut c = db.conn().await.unwrap();
        c.query_drop(format!(
            "INSERT INTO {t} (id, slot_id, spell_id) VALUES (7, 0, 200), (7, 3, 300), (8, 0, 200)"
        ))
        .await
        .unwrap();
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        // `IsValidSpell`: a gem whose spell is not in the data is left alone (and so is its saved row)
        for sp in [200, 300] {
            s.spells
                .insert_for_test(crate::spell_data::SpellData::from_row(
                    eq_db_repos::tables::spells_new::SpellsNew::default(),
                    sp,
                ));
        }
        let mut cl = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        cl.character_id = 7;
        cl.pp.mem_spells = [u32::MAX; 12];
        cl.pp.mem_spells[0] = 200;
        cl.pp.mem_spells[3] = 300;
        let id = s.entity.add_client(cl);
        s.unmem_spell_all(id, false).await;
        let gems = s.entity.clients[&id].pp.mem_spells;
        assert_eq!(gems, [u32::MAX; 12]);
        let left: Vec<(u32, u32)> = c
            .query(format!("SELECT id, slot_id FROM {t} ORDER BY id, slot_id"))
            .await
            .unwrap();
        assert_eq!(left, vec![(8, 0)], "only the other character's gem is left");
    })
    .await;
}
