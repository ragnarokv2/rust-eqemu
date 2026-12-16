//! An aura with a fake RoF2 client against scratch `zz_` tables: casting the aura spell (SE_PersistentEffect)
//! reads the `auras` row, adds the aura to the caster's window (OP_UpdateAura), spawns the aura NPC for the
//! caster, and the client closing it (OP_UpdateAura, action 1) removes it and is answered.

use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use crate::db::Db;
use crate::itest::{Scratch, db_pool, with_scratch_at};
use crate::itest_pets::{boot, cast, seed, table_list, zone_in};

const AURA_SPELL: u16 = 914;
const BUFF_SPELL: u16 = 915;

#[tokio::test]
async fn an_aura_spawns_for_its_caster_and_the_client_can_close_it() {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping aura integration");
        return;
    };
    let (id_filter, char_filter, acct_filter) = (
        format!("id = {id}"),
        format!("char_id = {id}"),
        format!("id = {account}"),
    );
    let mut tables = table_list(&id_filter, &char_filter, &acct_filter);
    tables.push(("auras", "type = 0"));
    tables.push(("character_auras", id_filter.as_str()));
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
    let auras = db.t("auras");
    let slots = (2..=12)
        .map(|i| format!(",effectid{i}"))
        .collect::<String>();
    let blank = ",254".repeat(11);
    // the aura spell: SE_PersistentEffect on self
    conn.query_drop(format!(
        "INSERT INTO {spells} (id,name,player_1,teleport_zone,`range`,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,classes6,skill,resisttype,effectid1,effect_base_value1,formula1,max1{slots}) VALUES ({AURA_SPELL},'Test Aura Spell','PLAYER_1','',0,100,0,0,1,2,6,0,0,1,24,0,351,0,100,0{blank})"
    )).await.unwrap();
    // what the aura casts: an armor class buff
    conn.query_drop(format!(
        "INSERT INTO {spells} (id,name,player_1,teleport_zone,`range`,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,classes6,skill,resisttype,effectid1,effect_base_value1,formula1,max1{slots}) VALUES ({BUFF_SPELL},'Test Aura Buff','PLAYER_1','',0,0,0,0,1,2,5,3,100,1,24,0,1,10,100,0{blank})"
    )).await.unwrap();
    conn.query_drop(format!(
        "INSERT INTO {auras} (type,npc_type,name,spell_id,distance,aura_type,spawn_type,movement,duration,icon,cast_time) VALUES ({AURA_SPELL},2,'Test_Aura',{BUFF_SPELL},60,1,0,0,600,-1,0)"
    )).await.unwrap();
    conn.query_drop(format!(
        "INSERT INTO {gems} (id, slot_id, spell_id) VALUES ({id}, 1, {AURA_SPELL})"
    ))
    .await
    .unwrap();
}

async fn run(db: Db, id: u32, name: String, account: u32) {
    let (task, _world, port) = boot(&db, id, &name, account).await;
    let (mut client, myself, _spawns) = zone_in(port, &name).await;
    client
        .cast_until(
            |c| cast(c, 1, AURA_SPELL, myself),
            &[ops::OP_BeginCast, ops::OP_Action],
        )
        .await;
    // the window entry: AuraCreate_Struct { action 0, type 1, name[64], entity_id, icon }
    let (_, create) = client.wait_for(ops::OP_UpdateAura).await;
    assert_eq!(create.len(), 80);
    assert_eq!(u32::from_le_bytes(create[0..4].try_into().unwrap()), 0);
    assert!(create[8..].starts_with(b"Test Aura\0"));
    let aura = u32::from_le_bytes(create[72..76].try_into().unwrap());
    // the aura NPC spawns for its caster at the next process
    let spawned = loop {
        // RoF2 sends a new spawn as OP_ZoneEntry
        let (_, s) = client.wait_for(ops::OP_ZoneEntry).await;
        if s.starts_with(b"Test Aura") || s.starts_with(b"Test_Aura") {
            break s;
        }
    };
    assert_eq!(crate::itest_pets::spawn_id(&spawned), aura);
    // the client closes it: removed, and the packet comes back
    let mut close = 1u32.to_le_bytes().to_vec();
    close.extend(aura.to_le_bytes());
    client.send(ops::OP_UpdateAura, &close);
    let (_, echo) = client.wait_for(ops::OP_UpdateAura).await;
    assert_eq!(echo, close);
    client.pump(50).await;
    task.abort();
    let _ = task.await;
}
