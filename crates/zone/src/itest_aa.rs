//! A fake RoF2 client zones in with purchased alternate abilities, receives the AA table, points
//! and PlayerProfile entries, buys ranks (one refused for a missing prerequisite) and logs out;
//! the saved rows are checked in the scratch tables (zz_<pid>_*).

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
async fn aa_table_profile_purchase_and_save() {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping AA integration");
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
        ("base_data", "level = 60 AND class = 1"),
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
        ("aa_ability", ""),
        ("aa_ranks", ""),
        ("aa_rank_effects", ""),
        ("aa_rank_prereqs", ""),
        ("character_alternate_abilities", ""),
        ("timers", ""),
    ]);
    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        seed(&db, id).await;
        run(db, id, name, account).await;
    })
    .await;
}

/// ability 1001: ranks 5001 (cost 2) and 5002 (cost 3); ability 1002: rank 5101 (cost 1) needing
/// ability 1001 at rank 2; ability 1003: rank 5201, class 2 only. The character owns 5001.
async fn seed(db: &Db, id: u32) {
    let mut conn = db.conn().await.unwrap();
    let ch = db.t("character_data");
    let abilities = db.t("aa_ability");
    let ranks = db.t("aa_ranks");
    let effects = db.t("aa_rank_effects");
    let prereqs = db.t("aa_rank_prereqs");
    let owned = db.t("character_alternate_abilities");
    let timers = db.t("timers");
    for sql in [
        format!(
            "UPDATE {ch} SET level=60, class=1, race=1, gm=0, mana=0, zone_id={ZONE_ID}, x=1, y=2, z=3, heading=0, aa_points=5, aa_points_spent=2, aa_exp=0 WHERE id={id}"
        ),
        format!(
            "INSERT INTO {abilities} (id,name,category,classes,races,deities,drakkin_heritage,status,type,charges,grant_only,first_rank_id,enabled) VALUES \
             (1001,'Test One',1,65535,65535,131071,127,0,1,0,0,5001,1),\
             (1002,'Test Two',1,65535,65535,131071,127,0,1,0,0,5101,1),\
             (1003,'Test Three',1,2,65535,131071,127,0,1,0,0,5201,1),             (1010,'Test Hotkey',1,65535,65535,131071,127,0,1,0,0,6001,1),             (1011,'Test Charged',1,65535,65535,131071,127,0,1,2,0,6101,1),             (1012,'Test Toggle',1,65535,65535,131071,127,0,1,0,0,6201,1),             (1020,'Test Grant',1,65535,65535,131071,127,0,1,0,0,6301,1)"
        ),
        format!(
            "INSERT INTO {ranks} (id,upper_hotkey_sid,lower_hotkey_sid,title_sid,desc_sid,cost,level_req,spell,spell_type,recast_time,expansion,prev_id,next_id) VALUES \
             (5001,-1,-1,501,502,2,5,-1,0,0,0,-1,5002),\
             (5002,-1,-1,503,504,3,5,-1,0,0,0,5001,-1),\
             (5101,-1,-1,511,512,1,5,-1,0,0,0,-1,-1),\
             (5201,-1,-1,521,522,1,5,-1,0,0,0,-1,-1),             (6001,-1,-1,601,602,0,5,7001,4,300,0,-1,-1),             (6101,-1,-1,611,612,0,5,7001,5,0,0,-1,-1),             (6201,-1,-1,621,622,0,5,7002,6,0,0,-1,6202),             (6202,-1,-1,623,624,0,5,7003,6,0,0,6201,-1),             (6301,-1,-1,631,632,4,5,-1,0,0,0,-1,6302),             (6302,-1,-1,633,634,2,5,-1,0,0,0,6301,-1)"
        ),
        format!(
            "INSERT INTO {effects} (rank_id,slot,effect_id,base1,base2) VALUES (5001,1,1,10,0),(6202,1,1,3,0)"
        ),
        format!("INSERT INTO {prereqs} (rank_id,aa_id,points) VALUES (5101,1001,2)"),
        format!(
            "INSERT INTO {owned} (id,aa_id,aa_value,charges) VALUES ({id},5001,1,0),({id},6001,1,0),({id},6101,1,2),({id},6201,1,0)"
        ),
        // the spell of the two hotkey AAs: instant, on the caster
        format!(
            "INSERT INTO {} (id,name,player_1,`range`,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,skill,resisttype,effectid1,effect_base_value1,formula1) VALUES (7001,'Test AA spell','PLAYER_1',0,0,0,0,0,1,6,0,0,24,0,1,5,100),(7002,'Test toggle off','PLAYER_1',0,0,0,0,0,1,6,0,0,24,0,472,1,100),(7003,'Test toggle on','PLAYER_1',0,0,0,0,0,1,6,0,0,24,0,1,5,100)",
            db.t("spells_new")
        ),
        // a running AA re-use timer (shared timer number 7), and one that has run out
        format!(
            "INSERT INTO {timers} (char_id,type,start,duration,enable) VALUES ({id},1007,UNIX_TIMESTAMP()-5,600,1),({id},1008,UNIX_TIMESTAMP()-500,100,1)"
        ),
    ] {
        conn.query_drop(sql).await.unwrap();
    }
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

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn aa_action(action: u32, ability: u32) -> Vec<u8> {
    let mut b = vec![];
    for v in [action, ability, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    b
}

async fn run(db: Db, id: u32, name: String, account: u32) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    // a player script that grants AAs on a say and reports the AA events
    let quest_dir = std::env::temp_dir().join(format!("zz_rustaa_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&quest_dir);
    std::fs::create_dir_all(quest_dir.join("qeynos2")).unwrap();
    std::fs::create_dir_all(quest_dir.join("global")).unwrap();
    std::fs::write(
        quest_dir.join("qeynos2").join("player.lua"),
        r#"
function event_say(e)
  if e.message == "grant" then e.self:GrantAlternateAdvancementAbility(1020, 2, true) end
  if e.message == "grantall" then e.self:GrantAllAAPoints() end
end
function event_aa_buy(e)
  e.self:Message(15, "aa_buy " .. e.aa_cost .. "," .. e.aa_id .. "," .. e.aa_previous_id .. "," .. e.aa_next_id)
end
"#,
    )
    .unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    zone.cfg.dir = std::path::PathBuf::from(std::env::var("EQEMU_SERVER_DIR").unwrap());
    zone.cfg.map_dir = "maps".into();
    zone.cfg.quest_dir = quest_dir.to_string_lossy().into_owned();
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

    let mut client = FakeClient::connect(port).await;
    client.zone_entry(name.as_bytes());
    let (_, profile) = client.wait_for(ops::OP_PlayerProfile).await;
    // the PlayerProfile AA array: (rank id 5001, value 1, charges 0) from the character's row
    let mut entry = 5001u32.to_le_bytes().to_vec();
    entry.extend(1u32.to_le_bytes());
    entry.extend(0u32.to_le_bytes());
    let at = profile
        .windows(entry.len())
        .position(|w| w == entry)
        .expect("PlayerProfile AA entry");
    assert!(
        (900..1500).contains(&at),
        "AA entry at offset {at}, not in the AA array"
    );
    client.wait_for(ops::OP_ZoneEntry).await;
    client.wait_for(ops::OP_NewZone).await;
    client.send(ops::OP_ReqClientSpawn, &[]);
    client.wait_for(ops::OP_WorldObjectsSent).await;

    // the connecting-state requests of the client: the AA table and the AA points
    client.send(ops::OP_SendAATable, &[]);
    client.send(ops::OP_UpdateAA, &[]);
    client.pump(500).await;
    let points = client
        .got
        .iter()
        .find(|(op, _)| *op == ops::OP_RespondAA)
        .expect("OP_RespondAA")
        .1
        .clone();
    let table: Vec<_> = client
        .got
        .iter()
        .filter(|(op, _)| *op == ops::OP_SendAATable)
        .map(|(_, b)| u32_at(b, 0))
        .collect();
    // ability 1001 at rank 1 and the next rank, ability 1002's first rank; class 2's is not sent
    let mut sorted = table.clone();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        vec![5001, 5002, 5101, 6001, 6101, 6201, 6202, 6301],
        "AA table ranks {table:?}"
    );
    // RoF2 AATable_Struct: spent, assigned, 4 totals, then (id, total cost, charges) entries
    assert_eq!(u32_at(&points, 0), 2);
    assert_eq!((u32_at(&points, 24), u32_at(&points, 28)), (5001, 2));

    client.send(ops::OP_WorldObjectsSent, &[]);
    client.wait_for(ops::OP_SpawnAppearance).await;
    client.send(ops::OP_ClientReady, &[]);
    // level 60: the AA experience bar and unspent points (5)
    let (_, stats) = client.wait_for(ops::OP_AAExpUpdate).await;
    assert_eq!(u16::from_le_bytes([stats[4], stats[5]]), 5);
    // the stored AA timer is sent at zone-in (begin, shared timer number, now); the expired one is not
    client.pump(300).await;
    let timers: Vec<_> = client
        .got
        .iter()
        .filter(|(op, _)| *op == ops::OP_AAAction)
        .map(|(_, b)| (u32_at(b, 4), u32_at(b, 0), u32_at(b, 8)))
        .collect();
    assert_eq!(timers.len(), 1, "AA timers sent: {timers:?}");
    assert_eq!(timers[0].0, 7);
    assert!(
        (5..=15).contains(&(timers[0].2 - timers[0].1)),
        "running for about 5 seconds"
    );

    // a rank whose prerequisite is not met is refused (no reply), then 5002 is bought
    client.send(ops::OP_AAAction, &aa_action(3, 5101));
    client.pump(300).await;
    assert!(!client.got.iter().any(|(op, _)| *op == ops::OP_RespondAA));
    client.send(ops::OP_AAAction, &aa_action(3, 5002));
    let (_, points) = client.wait_for(ops::OP_RespondAA).await;
    // 5 - 3 points left; the spent total is the rank's total cost (2 + 3)
    assert_eq!(u32_at(&points, 0), 5);
    let (_, stats) = client.wait_for(ops::OP_AAExpUpdate).await;
    assert_eq!(u16::from_le_bytes([stats[4], stats[5]]), 2);
    // now the prerequisite is met
    client.send(ops::OP_AAAction, &aa_action(3, 5101));
    let (_, points) = client.wait_for(ops::OP_RespondAA).await;
    assert_eq!(u32_at(&points, 0), 6);

    // the rows are in the database as soon as the purchase is answered
    let mut conn = db.conn().await.unwrap();
    let rows: Vec<(u16, u16)> = conn
        .query(format!(
            "SELECT aa_id, aa_value FROM {} WHERE id = {id} ORDER BY aa_id",
            db.t("character_alternate_abilities")
        ))
        .await
        .unwrap();
    assert_eq!(
        rows,
        vec![(5001, 2), (5101, 1), (6001, 1), (6101, 1), (6201, 1)]
    );

    // the hotkey AAs: the first activation casts the spell, tells the client the timer runs and
    // stores it; a second one is refused with the time left
    client.got.retain(|(op, _)| *op != ops::OP_AAAction);
    client.send(ops::OP_AAAction, &aa_action(0, 6001));
    let (_, timer) = client.wait_for(ops::OP_AAAction).await;
    // begin 0, shared timer number 4, end 0
    assert_eq!(
        (u32_at(&timer, 0), u32_at(&timer, 4), u32_at(&timer, 8)),
        (0, 4, 0)
    );
    client.got.clear();
    client.send(ops::OP_AAAction, &aa_action(0, 6001));
    client.pump(300).await;
    let again = client.got.iter().any(|(op, b)| {
        *op == ops::OP_SpecialMesg && String::from_utf8_lossy(b).contains("again in")
    });
    assert!(again, "the second activation says when it works again");
    assert!(!client.got.iter().any(|(op, _)| *op == ops::OP_AAAction));
    // the expendable one: two charges, then the row is gone
    let charges_q = format!(
        "SELECT charges FROM {} WHERE id = {id} AND aa_id = 6101",
        db.t("character_alternate_abilities")
    );
    client.send(ops::OP_AAAction, &aa_action(0, 6101));
    eq_clock::real::timeout(std::time::Duration::from_secs(30), async {
        while conn.query_first::<u32, _>(&charges_q).await.unwrap() != Some(1) {
            client.pump(50).await;
        }
    })
    .await
    .expect("one charge spent");
    client.send(ops::OP_AAAction, &aa_action(0, 6101));
    eq_clock::real::timeout(std::time::Duration::from_secs(30), async {
        while conn
            .query_first::<u32, _>(&charges_q)
            .await
            .unwrap()
            .is_some()
        {
            client.pump(50).await;
        }
    })
    .await
    .expect("the spent ability's row is removed");

    // the toggle hotkey: the disabled rank's spell buys the next rank, the enabled one switches back
    let toggle_q = format!(
        "SELECT aa_value FROM {} WHERE id = {id} AND aa_id = 6201",
        db.t("character_alternate_abilities")
    );
    client.send(ops::OP_AAAction, &aa_action(0, 6201));
    eq_clock::real::timeout(std::time::Duration::from_secs(30), async {
        while conn.query_first::<u32, _>(&toggle_q).await.unwrap() != Some(2) {
            client.pump(50).await;
        }
    })
    .await
    .expect("the toggle enabled the ability");
    client.send(ops::OP_AAAction, &aa_action(0, 6202));
    eq_clock::real::timeout(std::time::Duration::from_secs(30), async {
        while conn.query_first::<u32, _>(&toggle_q).await.unwrap() != Some(1) {
            client.pump(50).await;
        }
    })
    .await
    .expect("the toggle disabled it again");

    // a script grants an ability (both ranks, for free): the rows, the events, the packets
    let grant_q = format!(
        "SELECT aa_value FROM {} WHERE id = {id} AND aa_id = 6301",
        db.t("character_alternate_abilities")
    );
    client.got.clear();
    client.say(8, b"", b"grant");
    eq_clock::real::timeout(std::time::Duration::from_secs(30), async {
        while conn.query_first::<u32, _>(&grant_q).await.unwrap() != Some(2) {
            client.pump(50).await;
        }
    })
    .await
    .expect("the grant bought both ranks");
    client.pump(300).await;
    let said: Vec<String> = client
        .got
        .iter()
        .filter(|(op, _)| *op == ops::OP_SpecialMesg)
        .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
        .collect();
    // EVENT_AA_BUY per rank: the (free) cost, the rank, the previous and the next rank
    assert!(
        said.iter().any(|m| m.contains("aa_buy 0,6301,-1,6302")),
        "{said:?}"
    );
    assert!(
        said.iter().any(|m| m.contains("aa_buy 0,6302,6301,-1")),
        "{said:?}"
    );
    // GrantAllAAPoints: the client's AA window is cleared and sent again
    client.got.clear();
    client.say(8, b"", b"grantall");
    client.wait_for(ops::OP_ClearAA).await;
    client.pump(300).await;
    assert!(client.got.iter().any(|(op, _)| *op == ops::OP_SendAATable));
    assert!(client.got.iter().any(|(op, _)| *op == ops::OP_RespondAA));

    // logout saves the unspent and spent points (the granted ranks add their total cost, 6)
    client.send(ops::OP_Logout, &[]);
    client.wait_for(ops::OP_CancelTrade).await;
    let saved = format!(
        "SELECT aa_points, aa_points_spent FROM {} WHERE id = {id}",
        db.t("character_data")
    );
    eq_clock::real::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let row: Option<(u32, u32)> = conn.query_first(&saved).await.unwrap();
            if row == Some((1, 12)) {
                break;
            }
            client.pump(50).await;
        }
    })
    .await
    .expect("AA points were not saved on logout");
    // the unexpired timer is still in the table after the save; the expired row is left alone (the
    // C++ drops an expired row at load without deleting it)
    let left: Vec<u32> = conn
        .query(format!(
            "SELECT type FROM {} WHERE char_id = {id} ORDER BY type",
            db.t("timers")
        ))
        .await
        .unwrap();
    // 1004: the timer the hotkey AA started
    assert_eq!(left, vec![1004, 1007, 1008]);
    task.abort();
    let _ = task.await;
    let _ = std::fs::remove_dir_all(&quest_dir);
}
