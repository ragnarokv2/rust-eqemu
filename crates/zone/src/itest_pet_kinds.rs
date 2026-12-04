//! Swarm pets and a charmed NPC with a fake RoF2 client against scratch `zz_` tables: a swarm spell
//! makes two pets that fight the target and expire; a charm spell makes the NPC the caster's pet
//! (OP_Charm), and when the buff runs out it is released.

use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use crate::db::Db;
use crate::itest::{Scratch, db_pool, with_scratch_at};
use crate::itest_pets::{boot, cast, seed, spawn_id, table_list, zone_in};

const SWARM_SPELL: u16 = 912;
const CHARM_SPELL: u16 = 913;
const SWARM_TYPE: &str = "zz_swarm_test";

#[tokio::test]
async fn swarm_pets_fight_and_expire_and_a_charm_makes_a_pet() {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping pet kinds integration");
        return;
    };
    let (id_filter, char_filter, acct_filter) = (
        format!("id = {id}"),
        format!("char_id = {id}"),
        format!("id = {account}"),
    );
    let tables = table_list(&id_filter, &char_filter, &acct_filter);
    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        seed(&db, id, (100000, 1)).await;
        seed_spells(&db, id).await;
        run(db, id, name, account).await;
    })
    .await;
}

async fn seed_spells(db: &Db, id: u32) {
    let mut conn = db.conn().await.unwrap();
    let spells = db.t("spells_new");
    let gems = db.t("character_memmed_spells");
    let pets = db.t("pets");
    let slots = (2..=12)
        .map(|i| format!(",effectid{i}"))
        .collect::<String>();
    let blank = ",254".repeat(11);
    // 2 swarm pets of NPC type 2 for 3 seconds, thrown at the target
    conn.query_drop(format!(
        "INSERT INTO {pets} (type,petpower,npcID,temp,petcontrol,petnaming,monsterflag,equipmentset) VALUES ('{SWARM_TYPE}',0,2,1,0,4,0,-1)"
    )).await.unwrap();
    conn.query_drop(format!(
        "INSERT INTO {spells} (id,name,player_1,teleport_zone,`range`,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,classes6,skill,resisttype,effectid1,effect_base_value1,formula1,max1{slots}) VALUES ({SWARM_SPELL},'Swarm spell','PLAYER_1','{SWARM_TYPE}',100,100,0,0,1,0,5,0,0,1,24,0,152,2,100,3{blank})"
    )).await.unwrap();
    // a charm of 6 seconds that does not break (field209 = no_resist), up to level 60
    conn.query_drop(format!(
        "INSERT INTO {spells} (id,name,player_1,teleport_zone,`range`,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,classes6,skill,resisttype,field209,effectid1,effect_base_value1,formula1,max1{slots}) VALUES ({CHARM_SPELL},'Charm spell','PLAYER_1','',100,100,0,0,1,0,5,3,1,1,24,0,1,22,1,100,60{blank})"
    )).await.unwrap();
    for (slot, spell) in [(1, SWARM_SPELL), (2, CHARM_SPELL)] {
        conn.query_drop(format!(
            "INSERT INTO {gems} (id, slot_id, spell_id) VALUES ({id}, {slot}, {spell})"
        ))
        .await
        .unwrap();
    }
}

async fn run(db: Db, id: u32, name: String, account: u32) {
    let (task, _world, port) = boot(&db, id, &name, account).await;
    let (mut client, myself, spawns) = zone_in(port, &name).await;
    let target = spawns
        .iter()
        .find(|s| s.starts_with(b"Pet_Target_NPC"))
        .map(|s| spawn_id(s))
        .expect("the hostile NPC spawned");

    // the swarm: two pets of the pets-table type go for the target (seen by who hits it)
    client
        .cast_until(
            |c| cast(c, 1, SWARM_SPELL, target),
            &[ops::OP_BeginCast, ops::OP_Action],
        )
        .await;
    let mut swarm: Vec<u32> = vec![];
    for _ in 0..400 {
        if swarm.len() == 2 {
            break;
        }
        let (_, damage) = client.wait_for(ops::OP_Damage).await;
        let d = eq_rof2::pod::read::<eq_rof2::structs::rof2::CombatDamage_Struct>(&damage).unwrap();
        let (source, victim) = (u32::from(d.source), u32::from(d.target));
        if victim == target && source != myself && !swarm.contains(&source) {
            swarm.push(source);
        }
    }
    assert_eq!(swarm.len(), 2, "two swarm pets hit the target");
    // after 3 seconds both are gone
    let mut gone = 0;
    while gone < 2 {
        let (_, del) = client.wait_for(ops::OP_DeleteSpawn).await;
        let sid = u32::from_le_bytes(del[0..4].try_into().unwrap());
        if swarm.contains(&sid) {
            gone += 1;
        }
    }

    // the charm: OP_Charm (owner, pet, 1), then the 6 second buff ends and OP_Charm (.., 0) follows
    client
        .cast_until(
            |c| cast(c, 2, CHARM_SPELL, target),
            &[ops::OP_BeginCast, ops::OP_Action],
        )
        .await;
    let charm = loop {
        let (_, p) = client.wait_for(ops::OP_Charm).await;
        let w = |i: usize| u32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap());
        if w(2) == 1 {
            break (w(0), w(1));
        }
    };
    assert_eq!(
        charm,
        (myself, target),
        "the target is charmed to the caster"
    );
    // the pet appearance (AppearanceType::Pet 25): the NPC's owner is the caster
    loop {
        let (_, p) = client.wait_for(ops::OP_SpawnAppearance).await;
        if u16::from_le_bytes([p[2], p[3]]) == 25 {
            assert_eq!(
                (
                    u32::from(u16::from_le_bytes([p[0], p[1]])),
                    u32::from_le_bytes(p[4..8].try_into().unwrap())
                ),
                (target, myself)
            );
            break;
        }
    }
    loop {
        let (_, p) = client.wait_for(ops::OP_Charm).await;
        if u32::from_le_bytes(p[8..12].try_into().unwrap()) == 0 {
            break;
        }
    }
    client.pump(50).await;
    task.abort();
    let _ = task.await;
}
