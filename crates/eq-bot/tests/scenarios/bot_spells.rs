//! B6 of docs/bots-mercs-plan.md against a real database: a bot's spell AI and what it does to its owner's messages
//! and to a bot that was camped dead. In both the owner's group row holds the bot and the owner zones to zone 3
//! (a zone point row, as `bot_zoned.rs`), where the bot is spawned with its owner. In this crate "bot" is the test
//! client: the EQEmu bot is Botone. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

/// The tweaks both scenarios share: the bot tables, `Bots:Enabled`, every class creatable, and a zone point to zone 3.
fn base_tweaks() -> Vec<String> {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    tweaks.push(
        "INSERT INTO {p}zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
         SELECT '{short}', 90, y, x, z, 0, 3, 10, 10, 3, 0, 4294967295 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    );
    tweaks
}

/// A target dummy in zone 3: many hit points, no damage, no aggro radius, and `resist` for every resist.
fn dummy(id: u32, name: &str, resist: u32) -> Vec<String> {
    vec![
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, aggroradius, assistradius, MR, CR, DR, FR, PR, Corrup) \
             VALUES ({id}, '{name}', 1, 1, 1, 100000, 0, 1, 1, 1, 0, 0, {resist}, {resist}, {resist}, {resist}, {resist}, {resist})"
        ),
        format!("INSERT INTO {{p}}spawngroup (id, name) VALUES ({id}, 'botspell{id}')"),
        format!(
            "INSERT INTO {{p}}spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"
        ),
        format!(
            "INSERT INTO {{p}}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
             SELECT {id}, {id}, short_name, 0, 14, 10, 3, 0, 600, 0 FROM {{p}}zone WHERE zoneidnumber = 3 AND version = 0 LIMIT 1"
        ),
    ]
}

/// Creates the bot `Botone` of `class` for the new character `name`, puts both in group `gid`, and returns the
/// owner's connection and the bot's id.
async fn owner_with_bot(
    st: &Stack,
    user: &str,
    name: &str,
    class: u32,
    gid: u32,
) -> (eq_bot::Bot, u32) {
    owner_with_bot_as(st, user, name, class, gid, false).await
}

async fn owner_with_bot_as(
    st: &Stack,
    user: &str,
    name: &str,
    class: u32,
    gid: u32,
    gm: bool,
) -> (eq_bot::Bot, u32) {
    let mut owner = if gm {
        st.new_gm(user, name).await
    } else {
        st.new_character(user, name).await
    };
    st.enter(&mut owner, name).await;
    owner.say(&format!("^create Botone {class} 1 male"));
    owner
        .wait_until(
            |m| {
                m.texts
                    .iter()
                    .any(|t| t.contains("Bot Created | Name: Botone"))
            },
            Duration::from_secs(10),
        )
        .await
        .expect("the bot is created");
    let mut c = st.conn().await;
    let p = st.prefix.clone();
    let cid: u32 = c
        .query_first(format!(
            "SELECT id FROM {p}character_data WHERE name = '{name}'"
        ))
        .await
        .unwrap()
        .unwrap();
    let bot_id: u32 = c
        .query_first(format!(
            "SELECT bot_id FROM {p}bot_data WHERE name = 'Botone'"
        ))
        .await
        .unwrap()
        .unwrap();
    c.query_drop(format!(
        "REPLACE INTO {p}group_leaders (gid, leadername, marknpc, leadershipaa, maintank, assist, puller, mentoree, mentor_percent) \
         VALUES ({gid}, '{name}', '', '', '', '', '', '', 0)"
    ))
    .await
    .unwrap();
    c.query_drop(format!(
        "REPLACE INTO {p}group_id (group_id, name, character_id, bot_id, merc_id) VALUES \
         ({gid}, '{name}', {cid}, 0, 0), ({gid}, 'Botone', 0, {bot_id}, 0)"
    ))
    .await
    .unwrap();
    (owner, bot_id)
}

/// `Bots:ShowResistMessagesToOwner` (spells.cpp:4495): a wizard bot's Frost Bolt on a dummy that resists everything
/// is told to the owner: "<dummy> resisted <bot>'s spell: <spell>."
#[test]
fn a_bot_tells_its_owner_what_its_target_resisted() {
    let mut tweaks = base_tweaks();
    // the wizard bot's (3012) spell list: Frost Bolt (54, level 1) as a nuke, from the real spells
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 54".to_string(),
    );
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3012".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3012, 54, 0, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    tweaks.extend(dummy(1900080, "Dummy_Resist", 32000));
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (owner, bot_id) = owner_with_bot(&st, "spellowner", "Spellowner", 12, 904).await;
        // the bot is created with no mana: it has what a level 1 wizard has
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET mana = 300 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| {
                    m.spawns.values().any(|s| s.info.name.starts_with("Botone"))
                        && m.spawns.values().any(|s| s.info.name.contains("Dummy"))
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the bot and the dummy are in the zone");
        let dummy = owner.with_model(|m| m.spawn_by_name("Dummy_Resist").unwrap().info.id as u16);
        // a bot casts at a target it thinks it would not get aggro from, and whose resists it can beat
        owner.say("^spellaggrochecks 0 0 spawned");
        owner.say("^spellresistlimits 0 0 spawned");
        owner.target_id(dummy);
        owner.say("^attack");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("resisted Botone's spell: Frost Bolt"))
                },
                Duration::from_secs(60),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the owner is told what was resisted: {e:?} {:?} {:?}",
                    owner.with_model(|m| m.texts.clone()),
                    owner.with_model(|m| m.damage_seen.clone())
                )
            });
    });
}

/// `Bot::Bot` (bot.cpp:448): a bot camped dead (0 hit points in `bot_data`) rises with `Bots:ResurrectionSickness`
/// on a fifth of its hit points.
#[test]
fn a_bot_camped_dead_rises_with_a_fifth_of_its_health() {
    let tweaks = base_tweaks();
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (owner, bot_id) = owner_with_bot(&st, "deadowner", "Deadowner", 1, 905).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET hp = 0, mana = 0 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(15),
            )
            .await
            .expect("the bot zoned in with its owner");
        let pct = owner.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.name.starts_with("Botone"))
                .unwrap()
                .info
                .hp_pct
        });
        assert!(
            (15..=25).contains(&pct),
            "the bot rises with a fifth of its hit points: {pct}%"
        );
    });
}

/// An NPC's script casts a self buff (the real spell 5050 "Test6", formula 11, 5 tics) with `Mob:CastSpell`
/// (NPC::CastSpell, SpellFinished, SpellOnTarget, AddBuff): the NPC has the buff after the cast. Only the dummy
/// casts: the script runs for every NPC of the zone, and SpellOnTarget refuses an untargetable one (body type 11).
#[test]
fn an_npc_script_casts_a_self_buff_and_has_it() {
    const SCRIPT: &str = r#"
local step = 0
function event_spawn(e)
  if e.self:GetName():find("Dummy_Buff") then
    eq.set_timer("t", 1000)
  end
end
function event_timer(e)
  step = step + 1
  if step == 1 then
    e.self:CastSpell(5050, e.self:GetID(), 10, 4000)
  elseif step == 25 then
    eq.zone_emote(13, "selfbuff " .. tostring(e.self:FindBuff(5050)) .. " " .. #e.self:GetBuffs())
    eq.stop_timer("t")
  end
end
"#;
    let mut tweaks = base_tweaks();
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 5050".to_string(),
    );
    tweaks.extend(dummy(1900081, "Dummy_Buff", 0));
    run_with_quests(
        tweaks,
        &[("global/global_npc.lua", SCRIPT.to_string())],
        |st| async move {
            if st.zid == 3 {
                eq_bot::skip("start zone 3 is the zone the owner zones to");
                return;
            }
            let mut owner = st.new_character("buffowner", "Buffowner").await;
            st.enter(&mut owner, "Buffowner").await;
            owner.zone_to(3, 0);
            owner
                .wait_until(
                    |m| m.me.zone_id == 3 && m.zoned_in(),
                    Duration::from_secs(30),
                )
                .await
                .expect("the owner zoned");
            owner
                .wait_until(
                    |m| m.texts.iter().any(|t| t.contains("selfbuff")),
                    Duration::from_secs(40),
                )
                .await
                .unwrap_or_else(|e| {
                    panic!(
                        "the NPC reports: {e:?} {:?}",
                        owner.with_model(|m| m.texts.clone())
                    )
                });
            let said = owner.with_model(|m| {
                m.texts
                    .iter()
                    .find(|t| t.contains("selfbuff"))
                    .cloned()
                    .unwrap()
            });
            assert!(
                said.contains("selfbuff true"),
                "the NPC has the buff: {said}"
            );
        },
    );
}

/// `Bot::BotCastBuff` (botspellsai.cpp:2020): an idle cleric bot buffs its owner with Courage (the real spell, as a buff
/// of its list); the owner is sent the buff (OP_BuffCreate): the client renders the spell's own text.
#[test]
fn a_cleric_bot_buffs_its_owner() {
    let mut tweaks = base_tweaks();
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 202".to_string(),
    );
    // a new bot has no mana to speak of and regains it slowly: Courage costs none here (the scenario was timing on it)
    tweaks.push("UPDATE {p}spells_new SET mana = 0 WHERE id = 202".to_string());
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3002".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3002, 202, 3, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (owner, bot_id) = owner_with_bot(&st, "buffbotowner", "Buffbotowner", 2, 907).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 5, mana = 300 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        let creates = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BuffCreate.0)
                .copied()
                .unwrap_or(0)
        };
        let before = owner.with_model(creates);
        owner
            .wait_until(|m| creates(m) > before, Duration::from_secs(90))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot buffs its owner: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
    });
}

/// `Bot::BotCastSlow` (botspellsai.cpp): an engaged shaman bot slows its target with Drowsy (the real spell, as a slow of
/// its list): the owner sees the bot begin casting (OP_BeginCast) while the fight is on.
#[test]
fn a_shaman_bot_casts_its_slow_at_the_target() {
    let mut tweaks = base_tweaks();
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 270".to_string(),
    );
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3010".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3010, 270, 13, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    tweaks.extend(dummy(1900082, "Dummy_Slow", 0));
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (owner, bot_id) = owner_with_bot(&st, "slowowner", "Slowowner", 10, 908).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 5, mana = 300 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| {
                    m.spawns.values().any(|s| s.info.name.starts_with("Botone"))
                        && m.spawns
                            .values()
                            .any(|s| s.info.name.contains("Dummy_Slow"))
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the bot and the dummy are in the zone");
        let dummy = owner.with_model(|m| m.spawn_by_name("Dummy_Slow").unwrap().info.id as u16);
        owner.say("^spellaggrochecks 13 0 spawned");
        owner.say("^spellresistlimits 13 0 spawned");
        let begins = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BeginCast.0)
                .copied()
                .unwrap_or(0)
        };
        let before = owner.with_model(begins);
        owner.target_id(dummy);
        owner.say("^attack");
        owner
            .wait_until(|m| begins(m) > before, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot begins casting its slow: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
    });
}

/// `Bot::BotCastSnare` (botspellsai.cpp): an engaged druid bot snares its target with Snare (the real spell, as the snare of
/// its list): the owner sees the bot begin casting (OP_BeginCast) while the fight is on.
#[test]
fn a_druid_bot_casts_its_snare_at_the_target() {
    let mut tweaks = base_tweaks();
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 242".to_string(),
    );
    // a new bot has no mana to speak of and regains it slowly: the snare costs none here
    tweaks.push("UPDATE {p}spells_new SET mana = 0 WHERE id = 242".to_string());
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3006".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3006, 242, 7, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    tweaks.extend(dummy(1900085, "Dummy_Snare", 0));
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (owner, bot_id) = owner_with_bot(&st, "snareowner", "Snareowner", 6, 911).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 5, mana = 300 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| {
                    m.spawns.values().any(|s| s.info.name.starts_with("Botone"))
                        && m.spawns
                            .values()
                            .any(|s| s.info.name.contains("Dummy_Snare"))
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the bot and the dummy are in the zone");
        let dummy = owner.with_model(|m| m.spawn_by_name("Dummy_Snare").unwrap().info.id as u16);
        owner.say("^spellaggrochecks 7 0 spawned");
        owner.say("^spellresistlimits 7 0 spawned");
        let begins = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BeginCast.0)
                .copied()
                .unwrap_or(0)
        };
        let before = owner.with_model(begins);
        owner.target_id(dummy);
        owner.say("^attack");
        owner
            .wait_until(|m| begins(m) > before, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot begins casting its snare: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
    });
}

/// `Bot::BotCastCure` (botspellsai.cpp): a cleric bot cures its poisoned owner with Cure Poison (the real spell, as the
/// cure of its list). The owner is poisoned by a GM cast of Spider Venom (a real damage over time with a poison
/// counter); the bot then begins casting (OP_BeginCast, the only spell its list has).
#[test]
fn a_cleric_bot_cures_a_poisoned_owner() {
    let mut tweaks = base_tweaks();
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (203, 6621)"
            .to_string(),
    );
    // the level 1 owner could resist the poison by chance
    tweaks.push("UPDATE {p}spells_new SET resisttype = 0 WHERE id = 6621".to_string());
    // a new bot has no mana to speak of and regains it slowly: the cure costs none here
    tweaks.push("UPDATE {p}spells_new SET mana = 0 WHERE id = 203".to_string());
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3002".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3002, 203, 15, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (owner, bot_id) = owner_with_bot_as(&st, "cureowner", "Cureowner", 2, 910, true).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 5, mana = 300 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(15),
            )
            .await
            .expect("the bot zoned in with its owner");
        let creates = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BuffCreate.0)
                .copied()
                .unwrap_or(0)
        };
        let begins = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BeginCast.0)
                .copied()
                .unwrap_or(0)
        };
        // the owner is poisoned
        let me = owner.with_model(|m| m.me.id);
        owner.target_id(me);
        let (c0, b0) = owner.with_model(|m| (creates(m), begins(m)));
        owner.say("#castspell 6621");
        owner
            .wait_until(|m| creates(m) > c0, Duration::from_secs(20))
            .await
            .expect("the owner is poisoned");
        // counted from before the poison: the bot can begin its cure before this task looks again
        owner
            .wait_until(|m| begins(m) > b0, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot begins casting its cure: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
    });
}

/// `Bot::BotCastMez` (botspellsai.cpp): an enchanter bot fighting one dummy mesmerizes an add that has its owner on its
/// hate list, with Mesmerize (the real spell, as the mez of its list): the owner, who hits the add while the bot fights
/// the other dummy, sees the bot begin casting.
#[test]
fn an_enchanter_bot_mesmerizes_an_add_that_the_owner_hit() {
    let mut tweaks = base_tweaks();
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 292".to_string(),
    );
    // a new bot has no mana to speak of and regains it slowly: the mez costs none here
    tweaks.push("UPDATE {p}spells_new SET mana = 0 WHERE id = 292".to_string());
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3014".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3014, 292, 11, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    tweaks.extend(dummy(1900083, "Dummy_Target", 0));
    tweaks.extend(dummy(1900084, "Dummy_Add", 0));
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (owner, bot_id) = owner_with_bot_as(&st, "mezowner", "Mezowner", 14, 909, true).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 5, mana = 300 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| {
                    m.spawns.values().any(|s| s.info.name.starts_with("Botone"))
                        && m.spawn_by_name("Dummy_Target").is_some()
                        && m.spawn_by_name("Dummy_Add").is_some()
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the bot and both dummies are in the zone");
        let (target, add) = owner.with_model(|m| {
            (
                m.spawn_by_name("Dummy_Target").unwrap().info.id as u16,
                m.spawn_by_name("Dummy_Add").unwrap().info.id as u16,
            )
        });
        owner.say("^spellaggrochecks 11 0 spawned");
        owner.say("^spellresistlimits 11 0 spawned");
        let begins = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BeginCast.0)
                .copied()
                .unwrap_or(0)
        };
        let before = owner.with_model(begins);
        // the bot fights the target, the owner hits the add
        owner.target_id(target);
        owner.say("^attack");
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        // (a mob a group member is attacking is engaged: the GM owner hurts the add once, which puts it on the add's hate list)
        owner.target_id(add);
        owner.say("#damage 1");
        owner
            .wait_until(|m| begins(m) > before, Duration::from_secs(90))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot begins casting its mez: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
    });
}

/// A bot of `class` with `spell` (a real spell, free of mana) as its only `spell_type` spell fights a dummy its owner
/// told it to attack: the owner sees the bot begin casting (OP_BeginCast). A new bot has almost no mana and regains
/// it slowly, so the spell costs none here; the type's aggro check and resist limit are off.
#[allow(clippy::too_many_arguments)]
fn engaged_cast(
    user: &'static str,
    class: u32,
    list: u32,
    spell: u32,
    spell_type: u32,
    level: u32,
    gid: u32,
    dummy_id: u32,
    commanded: bool,
) {
    let mut tweaks = base_tweaks();
    tweaks.push(format!(
        "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id IN ({spell}, 202)"
    ));
    tweaks.push(format!(
        "UPDATE {{p}}spells_new SET mana = 0 WHERE id = {spell}"
    ));
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(format!(
        "INSERT IGNORE INTO {{p}}npc_spells SELECT * FROM npc_spells WHERE id = {list}"
    ));
    tweaks.push(format!(
        "INSERT INTO {{p}}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES ({list}, {spell}, {spell_type}, 1, 255, -1, -1, 1)"
    ));
    tweaks.extend(dummy(dummy_id, "Dummy_Engaged", 0));
    run_with(tweaks, move |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        // a character name starts with a capital
        let name = format!("{}{}", user[..1].to_uppercase(), &user[1..]);
        let (owner, bot_id) =
            owner_with_bot_as(&st, user, &name, class, gid, spell_type == 9).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = {level}, mana = 300 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| {
                    m.spawns.values().any(|s| s.info.name.starts_with("Botone"))
                        && m.spawn_by_name("Dummy_Engaged").is_some()
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the bot and the dummy are in the zone");
        let dummy = owner.with_model(|m| m.spawn_by_name("Dummy_Engaged").unwrap().info.id as u16);
        owner.say(&format!("^spellaggrochecks {spell_type} 0 spawned"));
        owner.say(&format!("^spellresistlimits {spell_type} 0 spawned"));
        // some types are held by default (the stock settings of the class): let this one go
        owner.say(&format!("^spellholds {spell_type} 0 spawned"));
        // a debuff is cast on a target of 20 to 99 percent of its hit points by default: any target will do
        owner.say(&format!("^spellmaxthresholds {spell_type} 100 spawned"));
        // and one for the bot's own hit points (an escape is for a bot in danger): any will do
        owner.say(&format!("^spellminhppct {spell_type} 0 spawned"));
        owner.say(&format!("^spellmaxhppct {spell_type} 100 spawned"));
        // a type without an engaged priority of its own (a fear, a charm) is never cast in a fight until it has one
        owner.say(&format!("^spellengagedpriority {spell_type} 1 spawned"));
        // an area spell needs targets in its range: one will do
        if (33..=46).contains(&spell_type) {
            owner.say(&format!("^spelltargetcount {spell_type} 1 spawned"));
        }
        let begins = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BeginCast.0)
                .copied()
                .unwrap_or(0)
        };
        owner.target_id(dummy);
        if spell_type == 9 {
            // a dispel needs a buff on its target: the GM owner puts Courage (202) on the dummy (a GM may cast on anything)
            owner.say("#castspell 202");
            eq_bot::time::sleep(Duration::from_secs(3)).await;
        }
        let before = owner.with_model(begins);
        if commanded {
            // a charm, a fear and the like are cast only when the owner commands it (`^cast <spell type>`)
            owner.say(&format!("^cast {spell_type}"));
        } else {
            owner.say("^attack");
        }
        owner
            .wait_until(|m| begins(m) > before, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot begins casting spell {spell} of type {spell_type}: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
    });
}

/// `Bot::BotCastLifetap`-type nukes (botspellsai.cpp): a necromancer bot casts its Lifetap (341) at its target.
#[test]
fn a_necromancer_bot_casts_its_lifetap() {
    engaged_cast("lifetapowner", 11, 3011, 341, 6, 5, 912, 1900086, false);
}

/// A wizard bot roots its target with Root (230, wizard level 3), the root of its list (type 2).
#[test]
fn a_wizard_bot_casts_its_root() {
    engaged_cast("rootowner", 12, 3012, 230, 2, 5, 913, 1900087, false);
}

/// A shaman bot casts Malaise (110, shaman level 18), the debuff of its list (type 14), at its target.
#[test]
fn a_shaman_bot_casts_its_debuff() {
    engaged_cast("debuffowner", 10, 3010, 110, 14, 20, 914, 1900088, false);
}

/// A cleric bot buffs in combat: Courage (202, the real spell) is the in-combat buff of its list (type 10), cast while the
/// bot, below its stop melee level, fights.
#[test]
fn a_cleric_bot_casts_its_in_combat_buff() {
    engaged_cast("combatbuffowner", 2, 3002, 202, 10, 5, 915, 1900089, false);
}

/// A cleric bot stuns its target with Stun (216, cleric level 2), the stun of its list (type 23).
#[test]
fn a_cleric_bot_casts_its_stun() {
    engaged_cast("stunowner", 2, 3002, 216, 23, 5, 916, 1900090, false);
}

/// A necromancer bot fears its target with Fear (229, necromancer level 2), the fear of its list (type 22).
#[test]
fn a_necromancer_bot_casts_its_fear() {
    engaged_cast("fearowner", 11, 3011, 229, 22, 5, 917, 1900091, true);
}

/// An enchanter bot charms its target with Charm (300, enchanter level 11), the charm of its list (type 12).
#[test]
fn an_enchanter_bot_casts_its_charm() {
    engaged_cast("charmowner", 14, 3014, 300, 12, 12, 920, 1900094, true);
}

/// A wizard bot casts Icestrike (377, wizard level 6, an area spell that lasts 7500 ms), the area rain of its list
/// (type 34), at its target when the owner commands it.
#[test]
fn a_wizard_bot_casts_its_ae_rain() {
    engaged_cast("aerainowner", 12, 3012, 377, 34, 8, 933, 1900098, true);
}

/// A necromancer bot casts Clinging Darkness (344, necromancer level 4), the damage over time of its list (type 8).
#[test]
fn a_necromancer_bot_casts_its_dot() {
    engaged_cast("dotowner", 11, 3011, 344, 8, 6, 928, 1900096, false);
}

/// A wizard bot casts Column of Frost (380, wizard level 8), the area nuke of its list (type 33), at its target when the owner commands it (an area spell otherwise wants mobs that have the owner on their hate list).
#[test]
fn a_wizard_bot_casts_its_ae_nuke() {
    engaged_cast("aenukeowner", 12, 3012, 380, 33, 10, 929, 1900097, true);
}

/// A cleric bot (level 60, in a group with its GM owner) with `spell` (a real spell, free of mana) as its only
/// `spell_type` spell, a group type that needs one member in need (`^spelltargetcount`): the owner is hurt (`#damage`)
/// or poisoned (`ailment`, a real spell: Tainted Breath, 277, a poison on the owner), and the owner sees the bot begin casting (OP_BeginCast).
fn group_cast(user: &'static str, spell: u32, spell_type: u32, gid: u32, ailment: Option<u32>) {
    let mut tweaks = base_tweaks();
    tweaks.push(format!(
        "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id IN ({spell}, {})",
        ailment.unwrap_or(0)
    ));
    tweaks.push(format!(
        "UPDATE {{p}}spells_new SET mana = 0 WHERE id = {spell}"
    ));
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3002".to_string(),
    );
    tweaks.push(format!(
        "INSERT INTO {{p}}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3002, {spell}, {spell_type}, 1, 255, -1, -1, 1)"
    ));
    // the poison must land and stay: the level 1 owner could resist it. The owner poisons itself, so its duration is
    // the PvP one (CalcBuffDuration, spells.cpp:2968), which was one tick (formula 7: its level)
    if let Some(id) = ailment {
        tweaks.push(format!(
            "UPDATE {{p}}spells_new SET resisttype = 0, pvp_duration = 3, pvp_duration_cap = 30 WHERE id = {id}"
        ));
    }
    run_with(tweaks, move |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let name = format!("{}{}", user[..1].to_uppercase(), &user[1..]);
        let (owner, bot_id) = owner_with_bot_as(&st, user, &name, 2, gid, true).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 60, mana = 1000 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(15),
            )
            .await
            .expect("the bot zoned in with its owner");
        owner.say(&format!("^spelltargetcount {spell_type} 1 spawned"));
        owner.say(&format!("^spellholds {spell_type} 0 spawned"));
        owner.say(&format!("^spellmaxthresholds {spell_type} 100 spawned"));
        owner.say(&format!("^spellaggrochecks {spell_type} 0 spawned"));
        let begins = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BeginCast.0)
                .copied()
                .unwrap_or(0)
        };
        let me = owner.with_model(|m| m.me.id);
        owner.target_id(me);
        let b0 = owner.with_model(begins);
        owner.say(&match ailment {
            Some(id) => format!("#castspell {id}"),
            None => "#damage 6".to_string(),
        });
        owner
            .wait_until(|m| begins(m) > b0, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot begins casting spell {spell} of type {spell_type}: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
    });
}

/// `Bot::BotCastHeal` (botspellsai.cpp:514): a cleric bot heals its hurt group with Word of Healing (136), the group heal of
/// its list (type 29).
#[test]
fn a_cleric_bot_casts_its_group_heal() {
    group_cast("grphealowner", 136, 29, 921, None);
}

/// `Bot::BotCastCure`: a cleric bot cures its poisoned group with Word of Restoration (1521), the group cure of its
/// list (type 25).
#[test]
fn a_cleric_bot_casts_its_group_cure() {
    group_cast("grpcureowner", 1521, 25, 922, Some(277));
}

/// A magician bot dispels the buff of its target with Cancel Magic (48, magician level 10), the dispel of its list (type 9).
#[test]
fn a_magician_bot_casts_its_dispel() {
    engaged_cast("dispelowner", 13, 3013, 48, 9, 12, 923, 1900095, false);
}

/// `Bot::BotCastResurrect`-type commanded cast (bot_cast.cpp): a second player is killed by the GM owner (`#kill`), who targets its
/// corpse and commands the cleric bot to resurrect it (`^cast 16`) with Reanimation (2168, cleric level 12), the
/// resurrection of its list (type 16): the owner sees the bot begin casting (OP_BeginCast).
#[test]
fn a_cleric_bot_resurrects_a_players_corpse() {
    let mut tweaks = base_tweaks();
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 2168".to_string(),
    );
    tweaks.push("UPDATE {p}spells_new SET mana = 0 WHERE id = 2168".to_string());
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3002".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3002, 2168, 16, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (owner, bot_id) = owner_with_bot_as(&st, "rezowner", "Rezowner", 2, 924, true).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 20, mana = 1000 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(15),
            )
            .await
            .expect("the bot zoned in with its owner");
        // a second player comes to the zone and is killed by the GM: its corpse stays (the player is sent to its bind)
        let mut victim = st.new_character("rezvictim", "Rezvictim").await;
        st.enter(&mut victim, "Rezvictim").await;
        victim.zone_to(3, 0);
        victim
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the victim zoned");
        owner
            .wait_until(
                |m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name.starts_with("Rezvictim"))
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the owner sees the victim");
        let victim_id = owner.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.name.starts_with("Rezvictim"))
                .unwrap()
                .info
                .id as u16
        });
        // where the victim dies is where its corpse lies, and where the resurrection puts it back
        let (x0, y0) = victim.with_model(|m| (m.me.x, m.me.y));
        owner.target_id(victim_id);
        owner.say("#kill");
        owner
            .wait_until(
                move |m| m.dead.contains_key(&victim_id),
                Duration::from_secs(20),
            )
            .await
            .expect("the victim died");
        // the corpse keeps the entity id of the dead player (Corpse::Corpse)
        let corpse = victim_id;
        owner.target_id(corpse);
        let begins = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BeginCast.0)
                .copied()
                .unwrap_or(0)
        };
        let before = owner.with_model(begins);
        owner.say("^cast 16");
        owner
            .wait_until(|m| begins(m) > before, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot begins casting its resurrection: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
        // the spell lands: the dead player is asked to accept the resurrection (OP_RezzRequest)
        victim
            .wait_until(|m| !m.last_rezz_request.is_empty(), Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the victim is asked to accept the resurrection: {e:?} {:?}",
                    victim.with_model(|m| (m.me.zone_id, m.texts.clone()))
                )
            });
        // the offer back with action 1 (RoF2 Resurrect_Struct: action at 224): the player stands at the corpse again
        let mut answer = victim.with_model(|m| m.last_rezz_request.clone());
        assert!(
            answer.len() >= 228,
            "the offer is a Resurrect_Struct: {}",
            answer.len()
        );
        answer[224..228].copy_from_slice(&1u32.to_le_bytes());
        victim.send_raw(eq_rof2::ops::OP_RezzAnswer, answer);
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        victim
            .wait_until(|m| m.zoned_in(), Duration::from_secs(30))
            .await
            .expect("the victim is back in the zone");
        eq_bot::time::sleep(Duration::from_secs(2)).await;
        let (x1, y1) = victim.with_model(|m| (m.me.x, m.me.y));
        assert!(
            ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt() < 30.0,
            "the victim stands at the corpse again: ({x1}, {y1}) from ({x0}, {y0})"
        );
        // and the corpse is marked resurrected in the table (MarkCorpseAsResurrected)
        let mut rezzed: Option<u8> = None;
        for _ in 0..10 {
            rezzed = c
                .query_first(format!(
                    "SELECT is_rezzed FROM {p}character_corpses WHERE charname = 'Rezvictim'"
                ))
                .await
                .unwrap();
            if rezzed == Some(1) {
                break;
            }
            eq_bot::time::sleep(Duration::from_secs(1)).await;
        }
        assert_eq!(rezzed, Some(1), "the corpse is marked resurrected");
    });
}

/// `Bot::BotCastPet` (botspellsai.cpp:380): a necromancer bot summons its pet by itself with Cavorting Bones (338,
/// SE_NecPet, the `skel_pet_1_` of the pets table), the pet spell of its list (type 5): a new NPC appears. `^petremove target`
/// (bot_pet.cpp) takes it away again and sets the bot for charming.
#[test]
fn a_necromancer_bot_summons_its_pet_and_lets_it_go() {
    let mut tweaks = base_tweaks();
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 338".to_string(),
    );
    tweaks.push("UPDATE {p}spells_new SET mana = 0 WHERE id = 338".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_types SELECT * FROM npc_types WHERE id IN (SELECT npcID FROM pets WHERE type = 'skel_pet_1_')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}npc_types SET hp = 400, mindmg = 1, maxdmg = 2 WHERE id IN (SELECT npcID FROM {p}pets WHERE type = 'skel_pet_1_')".to_string());
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3011".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3011, 338, 5, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (owner, bot_id) = owner_with_bot(&st, "necpetowner", "Necpetowner", 11, 925).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 10, mana = 500 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        let before = owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(15),
            )
            .await
            .map(|_| {
                owner.with_model(|m| {
                    m.spawns
                        .keys()
                        .copied()
                        .collect::<std::collections::BTreeSet<u16>>()
                })
            })
            .expect("the bot zoned in with its owner");
        // the necromancer casts its pet spell by itself: a new NPC appears (it is the only spawn the bot's cast makes)
        let b = before.clone();
        owner
            .wait_until(
                move |m| m.spawns.keys().any(|id| !b.contains(id)),
                Duration::from_secs(60),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the necromancer summoned a pet: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
        let pet = owner.with_model(|m| {
            m.spawns
                .values()
                .filter(|s| !before.contains(&(s.info.id as u16)))
                .map(|s| (s.info.id as u16, s.info.is_npc))
                .next()
                .unwrap()
        });
        assert!(pet.1, "the new spawn is an NPC: {pet:?}");
        // `^petremove` lets the pet go
        let bot = owner.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.name.starts_with("Botone"))
                .unwrap()
                .info
                .id as u16
        });
        owner.target_id(bot);
        owner.say("^petremove target");
        let id = pet.0;
        owner
            .wait_until(
                move |m| !m.spawns.contains_key(&id),
                Duration::from_secs(30),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "^petremove took the pet away: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
    });
}

/// A cleric bot with `spell` (a real spell, free of mana) as its only `spell_type` spell and the pet of its GM owner:
/// the GM's own cast of Cavorting Bones (338) summons the pet (`skel_pet_1_` of the pets table), `#damage` hurts it
/// when `hurt`; the owner sees the bot begin casting (OP_BeginCast).
fn owner_pet_cast(user: &'static str, gid: u32, spell: u32, spell_type: u32, hurt: bool) {
    let mut tweaks = base_tweaks();
    tweaks.push(format!(
        "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id IN ({spell}, 338)"
    ));
    tweaks.push(format!(
        "UPDATE {{p}}spells_new SET mana = 0 WHERE id = {spell}"
    ));
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_types SELECT * FROM npc_types WHERE id IN (SELECT npcID FROM pets WHERE type = 'skel_pet_1_')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}npc_types SET hp = 400, mindmg = 1, maxdmg = 2 WHERE id IN (SELECT npcID FROM {p}pets WHERE type = 'skel_pet_1_')".to_string());
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3002".to_string(),
    );
    tweaks.push(format!(
        "INSERT INTO {{p}}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3002, {spell}, {spell_type}, 1, 255, -1, -1, 1)"
    ));
    run_with(tweaks, move |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let (owner, bot_id) = owner_with_bot_as(
            &st,
            user,
            &format!("{}{}", user[..1].to_uppercase(), &user[1..]),
            2,
            gid,
            true,
        )
        .await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 10, mana = 500 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(15),
            )
            .await
            .expect("the bot zoned in with its owner");
        owner.say(&format!("^spellholds {spell_type} 0 spawned"));
        owner.say(&format!("^spellmaxthresholds {spell_type} 100 spawned"));
        owner.say(&format!("^spellaggrochecks {spell_type} 0 spawned"));
        // the GM summons a pet with the necromancer's spell
        let before: std::collections::BTreeSet<u16> =
            owner.with_model(|m| m.spawns.keys().copied().collect());
        let me = owner.with_model(|m| m.me.id);
        owner.target_id(me);
        owner.say("#castspell 338");
        let b = before.clone();
        owner
            .wait_until(
                move |m| m.spawns.keys().any(|id| !b.contains(id)),
                Duration::from_secs(20),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the GM's pet appeared: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
        let pet = owner.with_model(|m| {
            m.spawns
                .keys()
                .copied()
                .find(|id| !before.contains(id))
                .unwrap()
        });
        let begins = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BeginCast.0)
                .copied()
                .unwrap_or(0)
        };
        let b0 = owner.with_model(begins);
        if hurt {
            owner.target_id(pet);
            owner.say("#damage 300");
        }
        owner
            .wait_until(|m| begins(m) > b0, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot begins casting {spell} on the pet: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
    });
}

/// `Bot::BotCastHeal` for a pet (botspellsai.cpp:2123): a cleric bot heals the hurt pet of its GM owner with Minor
/// Healing (200), the pet regular heal of its list (type 48).
#[test]
fn a_cleric_bot_heals_its_owners_pet() {
    owner_pet_cast("petheal", 926, 200, 48, true);
}

/// A cleric bot heals its hurt owner with Minor Healing (200), the regular heal of its list (type 1).
#[test]
fn a_cleric_bot_casts_its_regular_heal() {
    group_cast("regheal", 200, 1, 930, None);
}

/// A cleric bot heals its hurt owner with Light Healing (17), the fast heal of its list (type 27).
#[test]
fn a_cleric_bot_casts_its_fast_heal() {
    group_cast("fastheal", 17, 27, 931, None);
}

/// A cleric bot heals its hurt owner with Complete Heal (13), the complete heal of its list (type 26).
#[test]
fn a_cleric_bot_casts_its_complete_heal() {
    group_cast("compheal", 13, 26, 932, None);
}

/// A cleric bot heals its hurt owner over time with Celestial Remedy (2502), the heal over time of its list (type 32).
#[test]
fn a_cleric_bot_casts_its_heal_over_time() {
    group_cast("hotheal", 2502, 32, 934, None);
}

/// A cleric bot heals its hurt group over time with Ethereal Elixir (2180), the group heal over time of its list (type 31).
#[test]
fn a_cleric_bot_casts_its_group_heal_over_time() {
    group_cast("ghotheal", 2180, 31, 935, None);
}

/// An enchanter bot mesmerizes a group with Mesmerization (307, enchanter level 16), the area mez of its list (type 35),
/// at its target when the owner commands it.
#[test]
fn an_enchanter_bot_casts_its_ae_mez() {
    engaged_cast("aemezowner", 14, 3014, 307, 35, 18, 937, 1900099, true);
}

/// A cleric bot stuns a group with Sacred Word (2504, cleric level 39), the area stun of its list (type 36), at its
/// target when the owner commands it.
#[test]
fn a_cleric_bot_casts_its_ae_stun() {
    engaged_cast("aestunowner", 2, 3002, 2504, 36, 42, 938, 1900100, true);
}

/// A wizard bot snares a group with Bonds of Force (636, wizard level 27), the area snare of its list (type 39), at its
/// target when the owner commands it.
#[test]
fn a_wizard_bot_casts_its_ae_snare() {
    engaged_cast("aesnareowner", 12, 3012, 636, 39, 30, 939, 1900101, true);
}

/// A magician bot casts Fire Flux (313, magician level 1), the point blank area nuke of its list (type 46), when the
/// owner commands it.
#[test]
fn a_magician_bot_casts_its_pbae_nuke() {
    engaged_cast("pbaeowner", 13, 3013, 313, 46, 5, 940, 1900102, true);
}

/// A bot of `class` with `spell` (a real spell, free of mana) as its only `spell_type` spell, a beneficial utility
/// type: the owner targets itself and commands `^cast <spell_type>`; the owner sees the bot begin casting (OP_BeginCast).
#[allow(clippy::too_many_arguments)]
fn utility_cast(
    user: &'static str,
    class: u32,
    list: u32,
    spell: u32,
    spell_type: u32,
    level: u32,
    gid: u32,
) {
    let mut tweaks = base_tweaks();
    tweaks.push(format!(
        "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id = {spell}"
    ));
    tweaks.push(format!(
        "UPDATE {{p}}spells_new SET mana = 0 WHERE id = {spell}"
    ));
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(format!(
        "INSERT IGNORE INTO {{p}}npc_spells SELECT * FROM npc_spells WHERE id = {list}"
    ));
    tweaks.push(format!(
        "INSERT INTO {{p}}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES ({list}, {spell}, {spell_type}, 1, 255, -1, -1, 1)"
    ));
    run_with(tweaks, move |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let name = format!("{}{}", user[..1].to_uppercase(), &user[1..]);
        let (owner, bot_id) = owner_with_bot(&st, user, &name, class, gid).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = {level}, mana = 1000 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(15),
            )
            .await
            .expect("the bot zoned in with its owner");
        let begins = |m: &eq_bot::model::Model| {
            m.op_counts
                .get(&eq_rof2::ops::OP_BeginCast.0)
                .copied()
                .unwrap_or(0)
        };
        let me = owner.with_model(|m| m.me.id);
        owner.target_id(me);
        let before = owner.with_model(begins);
        owner.say(&format!("^cast {spell_type}"));
        owner
            .wait_until(|m| begins(m) > before, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot begins casting spell {spell} of type {spell_type}: {e:?} {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
    });
}

/// A druid bot casts Shield of Thistles (256, druid level 7), the damage shield of its list (type 54), on its owner.
#[test]
fn a_druid_bot_casts_its_damage_shield() {
    utility_cast("dshieldowner", 6, 3006, 256, 54, 10, 941);
}

/// A druid bot casts Resist Fire (60, druid level 20), the resist buff of its list (type 55), on its owner.
#[test]
fn a_druid_bot_casts_its_resist_buff() {
    utility_cast("resistowner", 6, 3006, 60, 55, 25, 942);
}

/// An enchanter bot casts Invisibility (42, enchanter level 4), the invisibility of its list (type 109), on its owner.
#[test]
fn an_enchanter_bot_casts_its_invisibility() {
    utility_cast("invisowner", 14, 3014, 42, 109, 10, 943);
}

/// An enchanter bot casts Rune I (481, enchanter level 13), the rune of its list (type 106), on its owner.
#[test]
fn an_enchanter_bot_casts_its_rune() {
    utility_cast("runeowner", 14, 3014, 481, 106, 20, 944);
}

/// A wizard bot casts Evacuate: North (602, wizard level 26), the succor of its list (type 102).
#[test]
fn a_wizard_bot_casts_its_succor() {
    utility_cast("succorowner", 12, 3012, 602, 102, 30, 946);
}
