//! A fake RoF2 client casts a pet spell: the pet spawns with its owner, takes /pet commands, fights
//! a hostile NPC for its owner, is saved when the owner camps and comes back at the next zone-in.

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

pub(crate) const ZONE_ID: u32 = 2;
pub(crate) const PET_SPELL: u16 = 911;
pub(crate) const PET_TYPE: &str = "zz_pet_test";

#[tokio::test]
async fn pet_spell_commands_fight_save_and_restore() {
    with_pet_db(run).await;
}

/// `SpellEffect::SummonPet` (spell_effects.cpp) resets the pet buttons for whatever `GetPet()` then is: also a
/// target-locked pet (`petcontrol` 5) that `Mob::MakePoweredPet` (pets.cpp) unsummoned at once, its owner being the
/// target. Before, no button was reset.
#[tokio::test]
async fn a_target_locked_pet_that_leaves_at_once_still_resets_the_pet_buttons() {
    with_pet_db(|db, id, name, account| async move {
        let pets = db.t("pets");
        let mut conn = db.conn().await.unwrap();
        conn.query_drop(format!(
            "UPDATE {pets} SET petcontrol=5 WHERE type='{PET_TYPE}'"
        ))
        .await
        .unwrap();
        drop(conn);
        let (task, _world, port) = boot(&db, id, &name, account).await;
        let (mut client, myself, _) = zone_in(port, &name).await;
        summon_pet(&mut client, myself, &format!("{name}`s_pet")).await;
        // the Follow button on, one of the nine resets
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while client.wait_for(ops::OP_PetCommandState).await.1 != [3, 0, 0, 0, 1, 0, 0, 0] {}
        })
        .await
        .expect("the pet buttons were not reset");
        task.abort();
        let _ = task.await;
    })
    .await;
}

/// The scratch tables with the character made a caster of the pet spell; skips without a database.
async fn with_pet_db<F: std::future::Future<Output = ()> + Send>(
    test: impl FnOnce(Db, u32, String, u32) -> F + Send + 'static,
) {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping pet integration");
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
        test(db, id, name, account).await;
    })
    .await;
}

pub(crate) fn table_list<'a>(
    id_filter: &'a str,
    char_filter: &'a str,
    acct_filter: &'a str,
) -> Vec<(&'a str, &'a str)> {
    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([
        ("character_data", id_filter),
        ("account", acct_filter),
        ("guild_members", char_filter),
        ("character_bind", id_filter),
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
        ("pets", ""),
        ("pets_equipmentset", ""),
        ("pets_equipmentset_entries", ""),
        ("pets_beastlord_data", ""),
        ("character_pet_info", ""),
        ("character_pet_buffs", ""),
        ("character_pet_inventory", ""),
        ("character_pet_name", ""),
    ]);
    tables
}

pub(crate) async fn seed(db: &Db, id: u32, target: (u32, u32)) {
    let mut conn = db.conn().await.unwrap();
    let zone = db.t("zone");
    let ch = db.t("character_data");
    let skills = db.t("character_skills");
    let gems = db.t("character_memmed_spells");
    let npc = db.t("npc_types");
    let group = db.t("spawngroup");
    let entry = db.t("spawnentry");
    let spawn = db.t("spawn2");
    let pets = db.t("pets");
    for sql in [
        format!("UPDATE {zone} SET cancombat=1, ruleset=0 WHERE zoneidnumber={ZONE_ID}"),
        format!(
            "UPDATE {ch} SET level=5, class=6, race=1, gm=1, cur_hp=15, mana=100, zone_id={ZONE_ID}, x=1, y=2, z=3, heading=0 WHERE id={id}"
        ),
        format!(
            "INSERT INTO {skills} (id, skill_id, value) VALUES ({id}, {}, 200)",
            eq_formulas::mob::skill::DEFENSE
        ),
        // a caster that holds its concentration: the hostile NPC's hits during the 100 ms cast must not decide the
        // test (with no skill a hit breaks the cast 7 times in 10, so a loaded run that lets the NPC swing first fails)
        format!(
            "INSERT INTO {skills} (id, skill_id, value) VALUES ({id}, {}, 400)",
            eq_formulas::mob::skill::CHANNELING
        ),
        format!("INSERT INTO {gems} (id, slot_id, spell_id) VALUES ({id}, 0, {PET_SPELL})"),
        // the hostile NPC (a sturdy target) and the pet's NPC type
        format!(
            "INSERT INTO {npc} (id,name,level,race,class,hp,mindmg,maxdmg,attack_delay,Accuracy,npc_faction_id,bodytype) VALUES (1,'Pet_Target_NPC',{},1,1,{},1,2,8,10000,0,1)",
            target.1, target.0
        ),
        format!(
            "INSERT INTO {npc} (id,name,level,race,class,hp,mindmg,maxdmg,attack_delay,Accuracy,npc_faction_id,bodytype,size) VALUES (2,'Pet_Base',5,42,1,5000,10,15,8,10000,0,1,6)"
        ),
        format!("INSERT INTO {group} (id,name) VALUES (1,'Pet test')"),
        format!("INSERT INTO {entry} (spawngroupID,npcID,chance) VALUES (1,1,100)"),
        format!(
            "INSERT INTO {spawn} (id,spawngroupID,zone,x,y,z,respawntime,variance) VALUES (1,1,'qeynos2',1.1,6,3,60,0)"
        ),
        format!(
            "INSERT INTO {pets} (type,petpower,npcID,temp,petcontrol,petnaming,monsterflag,equipmentset) VALUES ('{PET_TYPE}',0,2,0,2,0,0,-1)"
        ),
    ] {
        conn.query_drop(sql).await.unwrap();
    }
    let spells = db.t("spells_new");
    let slots = (2..=12)
        .map(|i| format!(",effectid{i}"))
        .collect::<String>();
    let blank = ",254".repeat(11);
    // SE_SummonPet on ST_Self, the pet type in teleport_zone
    conn.query_drop(format!(
        "INSERT INTO {spells} (id,name,player_1,teleport_zone,`range`,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,classes6,skill,resisttype,effectid1,effect_base_value1,formula1{slots}) VALUES ({PET_SPELL},'Pet spell','PLAYER_1','{PET_TYPE}',50,100,0,0,1,1,6,0,0,1,24,0,33,1,100{blank})"
    )).await.unwrap();
}

pub(crate) fn cast(client: &mut FakeClient, slot: u32, spell: u16, target: u32) {
    let mut packet: eq_rof2::structs::rof2::CastSpell_Struct = eq_rof2::pod::zeroed();
    packet.slot = slot;
    packet.spell_id = u32::from(spell);
    packet.target_id = target;
    client.send(ops::OP_CastSpell, eq_rof2::pod::bytes(&packet));
}

/// RoF2 PetCommand_Struct { command, target, unknown }
pub(crate) fn pet_command(client: &mut FakeClient, command: u32, target: u32) {
    let mut b = command.to_le_bytes().to_vec();
    b.extend(target.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    client.send(ops::OP_PetCommands, &b);
}

pub(crate) fn spawn_id(packet: &[u8]) -> u32 {
    let offset = packet.iter().position(|&b| b == 0).unwrap() + 1;
    u32::from_le_bytes(packet[offset..offset + 4].try_into().unwrap())
}

pub(crate) async fn admit(world: &mut FakeWorld, id: u32, name: &str, account: u32) {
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

/// Zone in; returns the client, its spawn id and every OP_ZoneEntry body (spawns) seen.
pub(crate) async fn zone_in(port: u16, name: &str) -> (FakeClient, u32, Vec<Vec<u8>>) {
    let mut client = FakeClient::connect(port).await;
    client.zone_entry(name.as_bytes());
    client.wait_for(ops::OP_PlayerProfile).await;
    let (_, mine) = client.wait_for(ops::OP_ZoneEntry).await;
    // the other spawns come as OP_ZoneEntry too, before OP_NewZone
    let mut spawns = vec![];
    loop {
        let (_, (op, body)) = client
            .wait_for_any(&[ops::OP_ZoneEntry, ops::OP_NewZone])
            .await;
        if op == ops::OP_NewZone {
            break;
        }
        spawns.push(body);
    }
    client.send(ops::OP_ReqClientSpawn, &[]);
    client.wait_for(ops::OP_WorldObjectsSent).await;
    client.send(ops::OP_WorldObjectsSent, &[]);
    client.wait_for(ops::OP_SpawnAppearance).await;
    client.send(ops::OP_ClientReady, &[]);
    (client, spawn_id(&mine), spawns)
}

pub(crate) fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Boot the zone against a fake world and admit the character.
pub(crate) async fn boot(
    db: &Db,
    id: u32,
    name: &str,
    account: u32,
) -> (tokio::task::JoinHandle<i32>, FakeWorld, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    assert!(zone.startup().await);
    assert!(zone.spells.is_valid(u32::from(PET_SPELL)));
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
    admit(&mut world, id, name, account).await;
    loop {
        let (op, body) = world.msg().await;
        if op == OP_SET_ZONE && body[2] != 0 {
            break;
        }
    }
    (task, world, port)
}

async fn run(db: Db, id: u32, name: String, account: u32) {
    let (task, mut world, port) = boot(&db, id, &name, account).await;
    let (mut client, myself, spawns) = zone_in(port, &name).await;
    let target = spawns
        .iter()
        .find(|s| s.starts_with(b"Pet_Target_NPC"))
        .map(|s| spawn_id(s))
        .expect("the hostile NPC spawned");

    // cast the pet spell: the pet spawns next to us under "<owner>`s_pet"
    let pet_name = format!("{name}`s_pet");
    let pet = summon_pet(&mut client, myself, &pet_name).await;
    assert_ne!(pet, 0);
    // the summon resets the pet buttons (follow on)
    let (_, button) = client.wait_for(ops::OP_PetCommandState).await;
    assert_eq!(button.len(), 8);

    // /pet leader: "My leader is <owner>" from the pet (an owner link)
    pet_command(&mut client, 1, 0);
    let (_, say) = client.wait_for(ops::OP_FormattedMessage).await;
    assert!(
        contains(&say, name.as_bytes()),
        "leader message names the owner"
    );

    // /pet taunt turns the taunt button on
    pet_command(&mut client, 12, 0);
    loop {
        let (_, state) = client.wait_for(ops::OP_PetCommandState).await;
        if state == vec![5, 0, 0, 0, 1, 0, 0, 0] {
            break;
        }
    }

    // /pet attack the hostile NPC: the pet damages it
    pet_command(&mut client, 2, target);
    let mut hit = None;
    for _ in 0..80 {
        let (_, damage) = client.wait_for(ops::OP_Damage).await;
        let d = eq_rof2::pod::read::<eq_rof2::structs::rof2::CombatDamage_Struct>(&damage).unwrap();
        let (source, victim, amount) = (d.source, d.target, d.damage);
        if source == pet as u16 && victim == target as u16 {
            hit = Some(amount);
            break;
        }
    }
    assert!(hit.is_some(), "the pet never damaged the NPC");

    // /pet back off ends the fight
    pet_command(&mut client, 28, 0);
    client.pump(200).await;

    // camp: the pet is saved
    client.send(ops::OP_Logout, &[]);
    client.wait_for(ops::OP_CancelTrade).await;
    let mut conn = db.conn().await.unwrap();
    let saved = format!(
        "SELECT spell_id, petname FROM {} WHERE char_id={id} AND pet=0",
        db.t("character_pet_info")
    );
    let row = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let row: Option<(i32, String)> = conn.query_first(&saved).await.unwrap();
            if let Some(r) = row {
                break r;
            }
            client.pump(50).await;
        }
    })
    .await
    .expect("the pet was not saved on logout");
    assert_eq!(row.0, i32::from(PET_SPELL));
    assert!(row.1.starts_with(&pet_name), "saved name {}", row.1);
    drop(conn);

    // zone in again: the saved pet is restored next to us
    admit(&mut world, id, &name, account).await;
    client.pump(100).await;
    let (mut client, _, spawns) = zone_in(port, &name).await;
    assert!(
        spawns.iter().any(|s| s.starts_with(pet_name.as_bytes())),
        "the pet came back with its owner"
    );
    // and it still takes commands: /pet get lost sends it away and clears the saved row
    // (a relog still lists the previous session's pet for a moment, deleted right after the zone-in: the live one is
    // the newest)
    let pet_id = spawns
        .iter()
        .rev()
        .find(|s| s.starts_with(pet_name.as_bytes()))
        .map(|s| spawn_id(s))
        .unwrap();
    pet_command(&mut client, 29, 0);
    let (_, line) = client.wait_for(ops::OP_FormattedMessage).await;
    assert!(!line.is_empty());
    // and the pet is really gone for the client (soak finding "pet stayed after /pet get lost": the bot waits for
    // this packet), not only said goodbye to
    loop {
        let (_, del) = client.wait_for(ops::OP_DeleteSpawn).await;
        if u32::from_le_bytes(del[0..4].try_into().unwrap()) == pet_id {
            break;
        }
    }
    client.send(ops::OP_Logout, &[]);
    client.wait_for(ops::OP_CancelTrade).await;
    let mut conn = db.conn().await.unwrap();
    let count = format!(
        "SELECT COUNT(*) FROM {} WHERE char_id={id} AND pet=0",
        db.t("character_pet_info")
    );
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let n: Option<i64> = conn.query_first(&count).await.unwrap();
            if n == Some(0) {
                break;
            }
            client.pump(50).await;
        }
    })
    .await
    .expect("the saved pet row stayed after /pet get lost");
    task.abort();
    let _ = task.await;
}

/// Cast the pet spell until the pet's spawn arrives (RoF2 sends a new spawn as OP_ZoneEntry). A fizzle is cast
/// again, also when the spawn of another mob came first: that spawn says nothing about the cast.
///
/// `Mob::MakePet` sends the owner no OP_PetBuffWindow (only a buff that lands on the pet does, `Mob::AddBuff`):
/// one before the pet's spawn fails the test. Before, the zone sent an empty one when it made the pet.
async fn summon_pet(client: &mut FakeClient, myself: u32, pet_name: &str) -> u32 {
    cast(client, 0, PET_SPELL, myself);
    for _ in 0..64 {
        let (_, (op, body)) = client
            .wait_for_any(&[
                ops::OP_ZoneEntry,
                ops::OP_SimpleMessage,
                ops::OP_InterruptCast,
                ops::OP_PetBuffWindow,
            ])
            .await;
        assert_ne!(
            op,
            ops::OP_PetBuffWindow,
            "no pet buff window for a new pet"
        );
        if op == ops::OP_InterruptCast {
            eprintln!("the pet cast was interrupted: casting again");
            cast(client, 0, PET_SPELL, myself);
        } else if op == ops::OP_SimpleMessage {
            // only the fizzle line (SPELL_FIZZLE, 173) means the cast failed
            if body.get(..4) == Some(&173u32.to_le_bytes()[..]) {
                eprintln!("the pet cast fizzled: casting again");
                cast(client, 0, PET_SPELL, myself);
            }
        } else if body.starts_with(pet_name.as_bytes()) {
            return spawn_id(&body);
        }
    }
    panic!("no spawn of {pet_name} after 64 spawns and fizzles");
}

#[tokio::test]
async fn pet_kills_credit_the_owner_with_xp_and_a_corpse() {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool.get_conn().await.unwrap().query_first(
        "SELECT c.id, c.name, c.account_id FROM character_data c JOIN account a ON a.id = c.account_id WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
    ).await.unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping pet integration");
        return;
    };
    let (id_filter, char_filter, acct_filter) = (
        format!("id = {id}"),
        format!("char_id = {id}"),
        format!("id = {account}"),
    );
    let tables = table_list(&id_filter, &char_filter, &acct_filter);
    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        // a level 5 NPC the pet can kill in a few swings
        seed(&db, id, (25, 5)).await;
        let (task, mut world, port) = boot(&db, id, &name, account).await;
        let (mut client, myself, spawns) = zone_in(port, &name).await;
        let target = spawns
            .iter()
            .find(|s| s.starts_with(b"Pet_Target_NPC"))
            .map(|s| spawn_id(s))
            .expect("the hostile NPC spawned");
        let pet_name = format!("{name}`s_pet");
        let pet = summon_pet(&mut client, myself, &pet_name).await;
        pet_command(&mut client, 2, target);
        // the pet's kill: OP_Death from the NPC with the pet as the killer, then XP to the owner
        let death = loop {
            let (_, d) = client.wait_for(ops::OP_Death).await;
            let victim = u32::from_le_bytes(d[0..4].try_into().unwrap());
            if victim == target {
                break d;
            }
        };
        assert_eq!(u32::from_le_bytes(death[4..8].try_into().unwrap()), pet);
        client.wait_for(ops::OP_ExpUpdate).await;
        // the NPC leaves a corpse the owner may loot; the pet itself leaves none when it goes
        client.wait_for(ops::OP_MobRename).await;
        let _ = &mut world;
        task.abort();
        let _ = task.await;
    })
    .await;
}
