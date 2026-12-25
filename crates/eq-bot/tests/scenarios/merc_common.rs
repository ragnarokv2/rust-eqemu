//! What the merc scenarios share: the scratch merc tables with a warrior and a cleric template, a Mercenary
//! Liaison, and the hire of a merc by a GM (`Handle_OP_MercenaryHire`, zone/client_packet.cpp:10650). A merc is the
//! owner's level, so the templates are made for level 1: the merc rows of level 1 in `merc_stats`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_bot::Bot;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

/// The tweaks of a merc scenario, then `extra`. Template 1 is the warrior of `merc_scratch`, template 2 a
/// cleric (class 2) with Minor Healing (200) as its heal and Courage (202) as its buff, template 3 a wizard (class 12) with the one nuke Blast of
/// Cold (372), all for a level 1 owner.
pub fn tweaks(extra: &[&str]) -> Vec<String> {
    let mut t = eq_db_repos::merc_scratch::statements("{p}");
    t.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Mercs:AllowMercs', 'true')"
            .to_string(),
    );
    // the liaison: the first warrior npc type, which the merchant entries name
    t.push(
        "INSERT IGNORE INTO {p}merc_merchant_entries (merc_merchant_entry_id, merc_merchant_template_id, merchant_id) \
         SELECT 1, 1, MIN(id) FROM {p}npc_types WHERE class = 1"
            .to_string(),
    );
    t.push(
        "UPDATE {p}npc_types SET class = 71 WHERE id = (SELECT merchant_id FROM {p}merc_merchant_entries WHERE merc_merchant_entry_id = 1)"
            .to_string(),
    );
    // the cleric: a type, subtype and template, its stance, its level 1 stats (mana for the spell), and the list
    for s in [
        "INSERT IGNORE INTO {p}merc_types (merc_type_id, race_id, proficiency_id, dbstring, clientversion) VALUES (2, 1, 1, '330000100', 0)",
        "INSERT IGNORE INTO {p}merc_subtypes (merc_subtype_id, class_id, tier_id, confidence_id) VALUES (2, 2, 1, 1)",
        "INSERT IGNORE INTO {p}merc_templates (merc_template_id, merc_type_id, merc_subtype_id, merc_npc_type_id, dbstring, name_type_id, clientversion) VALUES (2, 2, 2, 101, '330020105', 0, 0)",
        "INSERT IGNORE INTO {p}merc_stance_entries (merc_stance_entry_id, class_id, proficiency_id, stance_id, isdefault) VALUES (3, 2, 1, 2, 1)",
        "INSERT IGNORE INTO {p}merc_merchant_template_entries (merc_merchant_template_entry_id, merc_merchant_template_id, merc_template_id) VALUES (2, 1, 2)",
        "INSERT IGNORE INTO {p}merc_stats (merc_npc_type_id, clientlevel, level, hp, mana, AC, ATK, mindmg, maxdmg, attack_delay, runspeed, statscale) VALUES (101, 1, 1, 100, 200, 10, 20, 1, 4, 30, 1.25, 100)",
        "INSERT IGNORE INTO {p}merc_armorinfo (merc_npc_type_id, minlevel, maxlevel, texture) VALUES (101, 1, 255, 3)",
        "INSERT IGNORE INTO {p}merc_weaponinfo (merc_npc_type_id, minlevel, maxlevel) VALUES (101, 1, 255)",
        "INSERT IGNORE INTO {p}merc_spell_lists (merc_spell_list_id, class_id, proficiency_id, name) VALUES (1, 2, 1, 'cleric apprentice')",
        // spell_type 2 is SpellType_Heal; stance 0 serves every stance
        "INSERT IGNORE INTO {p}merc_spell_list_entries (merc_spell_list_entry_id, merc_spell_list_id, spell_id, spell_type, stance_id, minlevel, maxlevel, slot, procChance) VALUES (1, 1, 200, 2, 0, 1, 255, 1, 0), (5, 1, 202, 8, 0, 1, 255, 2, 0)",
    ] {
        t.push(s.to_string());
    }
    // the wizard (class 12): the caster DPS template, one nuke, Blast of Cold (372), spell type 1 (Nuke)
    for s in [
        "INSERT IGNORE INTO {p}merc_types (merc_type_id, race_id, proficiency_id, dbstring, clientversion) VALUES (3, 1, 1, '330000100', 0)",
        "INSERT IGNORE INTO {p}merc_subtypes (merc_subtype_id, class_id, tier_id, confidence_id) VALUES (3, 12, 1, 1)",
        "INSERT IGNORE INTO {p}merc_templates (merc_template_id, merc_type_id, merc_subtype_id, merc_npc_type_id, dbstring, name_type_id, clientversion) VALUES (3, 3, 3, 102, '330020105', 0, 0)",
        "INSERT IGNORE INTO {p}merc_stance_entries (merc_stance_entry_id, class_id, proficiency_id, stance_id, isdefault) VALUES (4, 12, 1, 2, 1)",
        "INSERT IGNORE INTO {p}merc_merchant_template_entries (merc_merchant_template_entry_id, merc_merchant_template_id, merc_template_id) VALUES (3, 1, 3)",
        "INSERT IGNORE INTO {p}merc_stats (merc_npc_type_id, clientlevel, level, hp, mana, AC, ATK, mindmg, maxdmg, attack_delay, runspeed, statscale) VALUES (102, 1, 1, 100, 200, 10, 20, 1, 4, 30, 1.25, 100)",
        "INSERT IGNORE INTO {p}merc_armorinfo (merc_npc_type_id, minlevel, maxlevel, texture) VALUES (102, 1, 255, 3)",
        "INSERT IGNORE INTO {p}merc_weaponinfo (merc_npc_type_id, minlevel, maxlevel) VALUES (102, 1, 255)",
        "INSERT IGNORE INTO {p}merc_spell_lists (merc_spell_list_id, class_id, proficiency_id, name) VALUES (2, 12, 1, 'wizard apprentice')",
        "INSERT IGNORE INTO {p}merc_spell_list_entries (merc_spell_list_entry_id, merc_spell_list_id, spell_id, spell_type, stance_id, minlevel, maxlevel, slot, procChance) VALUES (2, 2, 372, 1, 0, 1, 255, 1, 0)",
    ] {
        t.push(s.to_string());
    }
    // a rogue (class 9, melee DPS), and a wizard of proficiency 2 with Blast of Cold for every stance and Frost Bolt (54, the higher slot) for the Burn
    // stance (7) only: its
    // template has the stances Balanced (default) and Burn, so the second stance slot is Burn
    for s in [
        "INSERT IGNORE INTO {p}merc_types (merc_type_id, race_id, proficiency_id, dbstring, clientversion) VALUES (5, 1, 2, '330000100', 0)",
        "INSERT IGNORE INTO {p}merc_subtypes (merc_subtype_id, class_id, tier_id, confidence_id) VALUES (4, 9, 1, 1), (5, 12, 1, 1)",
        "INSERT IGNORE INTO {p}merc_templates (merc_template_id, merc_type_id, merc_subtype_id, merc_npc_type_id, dbstring, name_type_id, clientversion) VALUES (4, 1, 4, 103, '330020105', 0, 0), (5, 5, 5, 104, '330020105', 0, 0)",
        "INSERT IGNORE INTO {p}merc_stance_entries (merc_stance_entry_id, class_id, proficiency_id, stance_id, isdefault) VALUES (5, 9, 1, 2, 1), (6, 12, 2, 2, 1), (7, 12, 2, 7, 0)",
        "INSERT IGNORE INTO {p}merc_merchant_template_entries (merc_merchant_template_entry_id, merc_merchant_template_id, merc_template_id) VALUES (4, 1, 4), (5, 1, 5)",
        "INSERT IGNORE INTO {p}merc_stats (merc_npc_type_id, clientlevel, level, hp, mana, AC, ATK, mindmg, maxdmg, attack_delay, runspeed, statscale) VALUES (103, 1, 1, 100, 0, 10, 20, 1, 4, 30, 1.25, 100), (104, 1, 1, 100, 200, 10, 20, 1, 4, 30, 1.25, 100)",
        // the same casters for a level 20 owner: above level 12 a caster merc keeps its combat range and casts
        "INSERT IGNORE INTO {p}merc_stats (merc_npc_type_id, clientlevel, level, hp, mana, AC, ATK, mindmg, maxdmg, attack_delay, runspeed, statscale) VALUES (102, 20, 20, 500, 800, 30, 60, 3, 12, 30, 1.25, 100), (104, 20, 20, 500, 800, 30, 60, 3, 12, 30, 1.25, 100)",
        "INSERT IGNORE INTO {p}merc_armorinfo (merc_npc_type_id, minlevel, maxlevel, texture) VALUES (103, 1, 255, 3), (104, 1, 255, 3)",
        "INSERT IGNORE INTO {p}merc_weaponinfo (merc_npc_type_id, minlevel, maxlevel) VALUES (103, 1, 255), (104, 1, 255)",
        "INSERT IGNORE INTO {p}merc_spell_lists (merc_spell_list_id, class_id, proficiency_id, name) VALUES (3, 12, 2, 'wizard burn')",
        "INSERT IGNORE INTO {p}merc_spell_list_entries (merc_spell_list_entry_id, merc_spell_list_id, spell_id, spell_type, stance_id, minlevel, maxlevel, slot, procChance) VALUES (3, 3, 372, 1, 0, 1, 255, 1, 0), (4, 3, 54, 1, 7, 1, 255, 2, 0)",
    ] {
        t.push(s.to_string());
    }
    t.push(minor_healing());
    t.extend(extra.iter().map(|s| s.to_string()));
    t
}

/// An npc type that stands still: many hit points, no damage and no aggro radius (the dummy of `bot_fight.rs`).
pub fn dummy_type(id: u32, name: &str) -> String {
    format!(
        "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, aggroradius, assistradius) \
         VALUES ({id}, '{name}', 1, 1, 1, 100000, 0, 1, 0, 0, 0, 0)"
    )
}

/// The GM spawns the npc type at its feet (`#npctypespawn`), and the id of the new spawn.
pub async fn spawn_npc(gm: &mut Bot, npc_type: u32) -> u16 {
    let known: std::collections::HashSet<u16> =
        gm.with_model(|m| m.spawns.keys().copied().collect());
    gm.say(&format!("#npctypespawn {npc_type}"));
    // an NPC, not just any new spawn: another bot can arrive in between
    let npc = |m: &eq_bot::model::Model| {
        m.spawns
            .iter()
            .find(|(k, s)| s.info.is_npc && !known.contains(k))
            .map(|(k, _)| *k)
    };
    gm.wait_until(|m| npc(m).is_some(), Duration::from_secs(10))
        .await
        .expect("the npc spawns");
    gm.with_model(npc).unwrap()
}

/// A GM in the zone who hires the merc of `template`: the id and the name of its spawn, once the group lists it.
pub async fn hire(st: &Stack, user: &str, name: &str, template: u32) -> (Bot, u16, String) {
    hire_at(st, user, name, template, 1).await
}

/// `hire` for an owner of `level` (the merc takes the stats rows of its owner's level).
pub async fn hire_at(
    st: &Stack,
    user: &str,
    name: &str,
    template: u32,
    level: u8,
) -> (Bot, u16, String) {
    hire_prepared(st, user, name, template, level, &[]).await
}

/// `hire_at` with `before_enter`: statements run before the owner enters the zone (`{p}` is the table prefix, `{id}`
/// the owner's character id), for what the zone reads when the character loads.
pub async fn hire_prepared(
    st: &Stack,
    user: &str,
    name: &str,
    template: u32,
    level: u8,
    before_enter: &[&str],
) -> (Bot, u16, String) {
    let mut gm = st.new_gm(user, name).await;
    for q in before_enter {
        let p = &st.prefix;
        let id: u32 = st
            .conn()
            .await
            .query_first(format!(
                "SELECT id FROM {p}character_data WHERE name = '{name}'"
            ))
            .await
            .unwrap()
            .expect("the owner's row");
        st.conn()
            .await
            .query_drop(q.replace("{p}", p).replace("{id}", &id.to_string()))
            .await
            .unwrap();
    }
    if level != 1 {
        let p = &st.prefix;
        st.conn()
            .await
            .query_drop(format!(
                "UPDATE {p}character_data SET level = {level} WHERE name = '{name}'"
            ))
            .await
            .unwrap();
    }
    st.enter(&mut gm, name).await;
    let p = st.prefix.clone();
    let mut c = st.conn().await;
    let liaison_type: u32 = c
        .query_first(format!(
            "SELECT merchant_id FROM {p}merc_merchant_entries WHERE merc_merchant_entry_id = 1"
        ))
        .await
        .unwrap()
        .expect("the liaison's npc type");
    let liaison = spawn_npc(&mut gm, liaison_type).await;
    let known: std::collections::HashSet<u16> =
        gm.with_model(|m| m.spawns.keys().copied().collect());
    // OP_MercenaryHire: MercenaryMerchantRequest_Struct {MercID (the template), MercMerchantID, 2 unknown}
    let mut body = Vec::new();
    for v in [template, u32::from(liaison), 0, 0] {
        body.extend_from_slice(&v.to_le_bytes());
    }
    gm.send_raw(ops::OP_MercenaryHire, body);
    let last_name = format!("{name}'s Mercenary");
    gm.wait_until(
        |m| {
            m.spawns
                .iter()
                .any(|(k, s)| !known.contains(k) && s.info.last_name == last_name)
        },
        Duration::from_secs(15),
    )
    .await
    .expect("the hired mercenary spawns");
    let (id, merc_name) = gm.with_model(|m| {
        let (k, s) = m
            .spawns
            .iter()
            .find(|(k, s)| !known.contains(k) && s.info.last_name == last_name)
            .unwrap();
        (*k, s.info.name.clone())
    });
    gm.wait_until(
        |m| m.group_members.iter().any(|n| n == &merc_name),
        Duration::from_secs(15),
    )
    .await
    .expect("the group update lists the mercenary");
    (gm, id, merc_name)
}

/// Watch the player's hit point percent for `secs`: true when it jumps by `jump` points or more between two
/// looks half a second apart. Natural regeneration moves it about 5 points every 6 seconds, a heal of Minor Healing
/// about 15 at once, so a jump is a heal and a slow rise is not.
pub async fn sees_heal(b: &Bot, jump: u8, secs: u64) -> bool {
    let mut prev = b.with_model(|m| m.me.hp_pct);
    for _ in 0..secs * 2 {
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        let cur = b.with_model(|m| m.me.hp_pct);
        if cur >= prev.saturating_add(jump) {
            return true;
        }
        prev = cur;
    }
    false
}

/// Minor Healing (200), Courage (202), Blast of Cold (372) and Frost Bolt (54) from the real spell table: the scratch copy keeps only a few
/// spell rows.
pub fn minor_healing() -> String {
    "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (54, 200, 202, 372)"
        .to_string()
}

/// `spawn_npc` for a dummy of `dummy_type(_, name)`: the id of the spawn of that name (any other spawn that turns up
/// in the zone meanwhile is not it).
pub async fn spawn_dummy(gm: &mut Bot, npc_type: u32, name: &str) -> u16 {
    gm.say(&format!("#npctypespawn {npc_type}"));
    gm.wait_until(|m| m.spawn_by_name(name).is_some(), Duration::from_secs(10))
        .await
        .expect("the dummy spawns");
    gm.with_model(|m| m.spawn_by_name(name).unwrap().info.id as u16)
}

/// The GM targets the dummy and auto-attacks it: the merc takes up the fight (a warrior within two seconds; a
/// caster casts when its spell chance and timers come round, which has taken up to about a minute).
pub fn engage(gm: &Bot, dummy: u16) {
    gm.target_id(dummy);
    gm.auto_attack(true);
}
