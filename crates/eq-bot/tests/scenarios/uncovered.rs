//! Scenarios for the systems the soak and the older coverage scenarios did not drive: item clicks that
//! scribe a spell scroll and train a discipline tome, worn effects, charm and its break, area spells with a
//! crowd, the dynamic zone removal timer and the queued quest reload. Each runs a real stack (scratch
//! tables) with bots speaking the RoF2 wire; they skip without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

/// Poll `sql` (a `SELECT COUNT(*)`) until it answers `want`, for `secs` seconds; the last count comes back.
async fn until_count(st: &Stack, sql: &str, want: u32, secs: u64) -> u32 {
    let mut c = st.conn().await;
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let n: u32 = c.query_first(sql).await.unwrap().unwrap_or(0);
        if n == want || tokio::time::Instant::now() >= end {
            return n;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The right click of an item in a main inventory slot (`Handle_OP_ItemVerifyRequest`).
fn click(bot: &eq_bot::Bot, slot: i16) {
    let mut req = main_slot(slot);
    req.extend(0u32.to_le_bytes());
    bot.send_raw(ops::OP_ItemVerifyRequest, req);
}

/// A spell scroll scribes into the spell book (`Spells:AllowSpellMemorizeFromItem`) and a discipline tome trains
/// a discipline; a scroll the character already knows is refused and kept. The first click consumes the scroll.
#[test]
fn group7_item_click_scribes_a_scroll_and_trains_a_tome() {
    // Song: Aria of Innocence (59001, spell 3681) and Tome of Deftdance Discipline (66210, spell 4516): both bard
    let tweaks = vec![
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES \
         (1, 'Spells:AllowSpellMemorizeFromItem', 'true'), (1, 'Skills:RequireTomeHandin', 'false')"
            .to_string(),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (3681, 4516)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let name = "Scrollbot";
        let mut bot = st.new_character("scrollbot", name).await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 65, class = 8 WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "DELETE FROM {p}character_spells WHERE id = (SELECT id FROM {p}character_data WHERE name = '{name}') AND spell_id = 3681"
        ))
        .await
        .unwrap();
        give(&st, name, 23, 59001, 1).await;
        give(&st, name, 24, 66210, 1).await;
        st.enter(&mut bot, name).await;
        let id = format!("(SELECT id FROM {p}character_data WHERE name = '{name}')");

        click(&bot, 23);
        let scribed = until_count(
            &st,
            &format!(
                "SELECT COUNT(*) FROM {p}character_spells WHERE id = {id} AND spell_id = 3681"
            ),
            1,
            10,
        )
        .await;
        assert_eq!(
            scribed, 1,
            "the scroll scribed Aria of Innocence into the spell book"
        );
        let left: u32 = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}inventory WHERE character_id = {id} AND item_id = 59001"
            ))
            .await
            .unwrap()
            .unwrap();
        // the inventory is saved with the character: the click has taken the scroll off the character
        bot.with_model(|_| ());
        eprintln!("scroll rows in the saved inventory before the camp: {left}");

        click(&bot, 24);
        let trained = until_count(
            &st,
            &format!(
                "SELECT COUNT(*) FROM {p}character_disciplines WHERE id = {id} AND disc_id = 4516"
            ),
            1,
            10,
        )
        .await;
        assert_eq!(trained, 1, "the tome trained Deftdance Discipline");

        bot.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let items: Vec<u32> = c
            .query(format!(
                "SELECT item_id FROM {p}inventory WHERE character_id = {id} AND item_id IN (59001, 66210)"
            ))
            .await
            .unwrap();
        assert!(
            items.is_empty(),
            "both the scroll and the tome are used up: {items:?}"
        );
    });
}

/// Read the zone's maxima ("stats" in the scenario script).
async fn max_reading(bot: &eq_bot::Bot) -> (i64, i64) {
    let before = bot.with_model(|m| m.texts.len());
    bot.say("stats");
    bot.wait_until(
        |m| m.texts[before..].iter().any(|t| t.starts_with("STATS ")),
        Duration::from_secs(10),
    )
    .await
    .expect("the script answers");
    let t = bot.with_model(|m| {
        m.texts[before..]
            .iter()
            .find(|t| t.starts_with("STATS "))
            .cloned()
            .unwrap()
    });
    let n: Vec<i64> = t
        .split_whitespace()
        .filter_map(|w| w.parse().ok())
        .collect();
    (n[0], n[1])
}

/// An item with a worn effect adds its bonuses the moment it is equipped and takes them away when it comes off:
/// the Bangle of the Eternal Flame (54788: +910 HP, +920 mana) in the ear slot.
#[test]
fn group7_worn_effect_applies_on_equip_and_leaves_on_unequip() {
    run(|st| async move {
        let name = "Wornbot";
        let mut bot = st.new_character("wornbot", name).await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 90 WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
        give(&st, name, 23, 54788, 1).await;
        st.enter(&mut bot, name).await;
        let without = max_reading(&bot).await;
        bot.move_item_slot(23, 33, 0);
        bot.move_item_slot(33, 1, 0);
        tokio::time::sleep(Duration::from_millis(600)).await;
        let with = max_reading(&bot).await;
        bot.move_item_slot(1, 33, 0);
        bot.move_item_slot(33, 23, 0);
        tokio::time::sleep(Duration::from_millis(600)).await;
        let off = max_reading(&bot).await;
        eprintln!("max hp / mana: without {without:?}, worn {with:?}, taken off {off:?}");
        assert!(with.0 > without.0, "the worn item raises max HP at once");
        assert_eq!(off, without, "taking it off brings the old values back");
    });
}

/// Spells for the crowd scenarios (Gravity Flux 73, a detrimental targeted area nuke), the charm scenario
/// (Beckon 3347 and Invisibility 42) and the rules they read.
fn crowd_and_charm_tweaks() -> Vec<String> {
    vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (73, 3347, 42)".into(),
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES \
         (1, 'Spells:TargetedAOEMaxTargets', '4'), (1, 'Pets:LivelikeBreakCharmOnInvis', 'true')"
            .into(),
        "UPDATE {p}npc_types SET hp = 100000, level = 20, mr = 0, cr = 0, fr = 0, dr = 0, pr = 0, corrup = 0, special_abilities = '', mindmg = 61, maxdmg = 177, \
         charm_min_dmg = 75, charm_max_dmg = 386"
            .into(),
    ]
}

/// The `#npctypespawn` of a scratch NPC type, `times` times at the GM; the spawn ids that are new come back.
async fn spawn_crowd(gm: &eq_bot::Bot, st: &Stack, times: usize) -> Vec<u16> {
    let p = st.prefix.clone();
    let mut c = st.conn().await;
    let ty: u32 = c
        .query_first(format!(
            "SELECT id FROM {p}npc_types WHERE class = 1 ORDER BY id LIMIT 1"
        ))
        .await
        .unwrap()
        .expect("an npc type");
    let known: std::collections::HashSet<u16> =
        gm.with_model(|m| m.spawns.keys().copied().collect());
    for _ in 0..times {
        gm.say(&format!("#npctypespawn {ty}"));
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    gm.wait_until(
        |m| m.spawns.keys().filter(|k| !known.contains(k)).count() >= times,
        Duration::from_secs(10),
    )
    .await
    .expect("the crowd spawns");
    gm.with_model(|m| {
        m.spawns
            .keys()
            .copied()
            .filter(|k| !known.contains(k))
            .collect()
    })
}

/// A targeted area nuke of a GM caster hits at most `Spells:TargetedAOEMaxTargets` (4) of what stands on the target:
/// the caster and 3 of the 8 NPCs (`EntityList::AESpell`).
#[test]
fn group7_a_targeted_area_spell_hits_at_most_the_cap_of_a_crowd() {
    run_with(crowd_and_charm_tweaks(), |st| async move {
        let mut gm = st.new_gm("aoegm", "Aoegm").await;
        st.enter(&mut gm, "Aoegm").await;
        // every target resists (a level 1 caster against level 60 and 1000 resists): that is the one thing a client sees of each
        // target of an area spell
        st.conn()
            .await
            .query_drop(format!(
                "UPDATE {}npc_types SET level = 60, mr = 1000, cr = 1000, fr = 1000, dr = 1000, pr = 1000",
                st.prefix
            ))
            .await
            .unwrap();
        let crowd = spawn_crowd(&gm, &st, 8).await;
        gm.target_id(crowd[0]);
        gm.wait_until(|m| m.target == Some(crowd[0]), Duration::from_secs(5))
            .await
            .expect("target one of them");
        let seen = gm.with_model(|m| m.messages.len());
        gm.say("#castspell 73");
        tokio::time::sleep(Duration::from_secs(3)).await;
        let hurt = gm.with_model(|m| {
            crowd
                .iter()
                .filter(|id| m.spawns.get(id).is_some_and(|s| s.info.hp_pct < 100))
                .count()
        });
        let texts = gm.with_model(|m| m.texts.clone());
        eprintln!(
            "[aoe] gm texts: {:?}",
            &texts[texts.len().saturating_sub(12)..]
        );
        // a target that resists is still a target of the spell: count both (TARGET_RESISTED, string 425)
        let resisted =
            gm.with_model(|m| m.messages[seen..].iter().filter(|&&id| id == 425).count());
        // (the caster stands in the area and takes one of the four: `IsAttackAllowed` is true for oneself, aggro.cpp:737;
        // it sees no resist message of its own)
        assert_eq!(
            hurt + resisted,
            3,
            "the cap of the targeted area spell is 4, one of them the caster: hurt {hurt} resisted {resisted} of 8"
        );
    });
}

/// `#show stats` of the target: the Damage line's minimum and maximum.
async fn damage_reading(gm: &eq_bot::Bot, id: u16) -> (u32, u32) {
    gm.target_id(id);
    gm.wait_until(|m| m.target == Some(id), Duration::from_secs(5))
        .await
        .expect("target");
    let before = gm.with_model(|m| m.texts.len());
    gm.say("#show stats");
    gm.wait_until(
        |m| {
            m.texts[before..]
                .iter()
                .any(|t| t.contains("Damage | Min:"))
        },
        Duration::from_secs(10),
    )
    .await
    .expect("the stats come back");
    let t = gm.with_model(|m| {
        m.texts[before..]
            .iter()
            .find(|t| t.contains("Damage | Min:"))
            .cloned()
            .unwrap()
    });
    let n: Vec<u32> = t
        .split_whitespace()
        .filter_map(|w| w.parse().ok())
        .collect();
    (n[0], n[1])
}

/// Charm: the NPC fights with its charm damage (75 to 386) while charmed, and the break (the owner turning
/// invisible, `Pets:LivelikeBreakCharmOnInvis`) puts the normal 61 to 177 back.
#[test]
fn group7_charm_swaps_the_npc_stats_and_the_break_restores_them() {
    run_with(crowd_and_charm_tweaks(), |st| async move {
        let mut gm = st.new_gm("charmgm", "Charmgm").await;
        st.conn()
            .await
            .query_drop(format!(
                "UPDATE {}character_data SET level = 65 WHERE name = 'Charmgm'",
                st.prefix
            ))
            .await
            .unwrap();
        st.enter(&mut gm, "Charmgm").await;
        let npc = spawn_crowd(&gm, &st, 1).await[0];
        assert_eq!(damage_reading(&gm, npc).await, (61, 177), "normal damage");
        gm.say("#castspell 3347");
        tokio::time::sleep(Duration::from_secs(2)).await;
        let texts = gm.with_model(|m| m.texts.clone());
        eprintln!(
            "[charm] gm texts: {:?}",
            &texts[texts.len().saturating_sub(14)..]
        );
        assert_eq!(
            damage_reading(&gm, npc).await,
            (75, 386),
            "charm damage while charmed"
        );
        // the owner turns invisible: the charm breaks
        let me = gm.with_model(|m| m.me.id) as u16;
        gm.target_id(me);
        gm.wait_until(|m| m.target == Some(me), Duration::from_secs(5))
            .await
            .expect("target self");
        gm.say("#castspell 42");
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(
            damage_reading(&gm, npc).await,
            (61, 177),
            "the break restores the normal damage"
        );
    });
}

/// A queued quest hot reload: the world console's `reloadzonequests <zone>` reaches the zone as
/// ServerOP_HotReloadQuests, the zone queues it and the 1 s timer reloads the scripts (`ZoneReload::HotReloadQuests`):
/// a script rewritten on disk answers after it, not before.
#[test]
fn group7_a_queued_quest_hot_reload_applies_the_new_script() {
    run(|st| async move {
        let name = "Reloadbot";
        let mut bot = st.new_character("reloadbot", name).await;
        st.enter(&mut bot, name).await;
        let ask = |bot: &eq_bot::Bot| {
            let before = bot.with_model(|m| m.texts.len());
            bot.say("reloadtest");
            before
        };
        let before = ask(&bot);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(
            !bot.with_model(|m| m.texts[before..].iter().any(|t| t.starts_with("reload v"))),
            "no script answers before the rewrite"
        );
        std::fs::write(
            st.quest_script_dir().join("player.lua"),
            "function event_say(e)\n  if e.message == \"reloadtest\" then e.self:Message(15, \"reload v2\") end\nend\n",
        )
        .unwrap();
        // the file alone changes nothing
        let before = ask(&bot);
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(
            !bot.with_model(|m| m.texts[before..].iter().any(|t| t.starts_with("reload v"))),
            "the old script still runs until the reload"
        );
        let out = st
            .world_console(&format!("reloadzonequests {}", st.short))
            .await;
        assert!(
            out.contains("Reloading Zone"),
            "the console takes it: {out:?}"
        );
        let mut answered = false;
        for _ in 0..12 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let before = ask(&bot);
            tokio::time::sleep(Duration::from_millis(800)).await;
            if bot.with_model(|m| m.texts[before..].iter().any(|t| t == "reload v2")) {
                answered = true;
                break;
            }
        }
        assert!(
            answered,
            "the rewritten script answers after the queued reload"
        );
    });
}

/// An item with a focus effect changes a spell's damage in the real cast: Anarchy (71, -200 magic) from a
/// level 65 GM at a level 20 NPC, three times without and three times with the Siryn Hair Hood (1501, focus
/// Burning Affliction II: +100 % damage to detrimental spells up to level 44) worn: the damage doubles.
#[test]
fn group7_a_worn_focus_item_changes_the_damage_of_a_cast() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (71, 33785)".to_string(),
        "UPDATE {p}npc_types SET hp = 4000, level = 20, mr = 0, cr = 0, fr = 0, dr = 0, pr = 0, corrup = 0, special_abilities = ''"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let name = "Focusgm";
        let mut gm = st.new_gm("focusgm", name).await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 65, class = 14 WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
        // an enchanter: the focus limits a spell by the caster's own class level of it (Anarchy: 32)
        give(&st, name, 23, 1501, 1).await;
        // the hood's own focus (Burning Affliction II) is for damage over time (it has a minimum duration): the
        // scratch copy of the item gets Battle Combat Focus (+107 % to detrimental spells) instead
        c.query_drop(format!(
            "UPDATE {p}items SET focuseffect = 33785 WHERE id = 1501"
        ))
        .await
        .unwrap();
        st.enter(&mut gm, name).await;
        let npc = spawn_crowd(&gm, &st, 1).await[0];
        gm.target_id(npc);
        gm.wait_until(|m| m.target == Some(npc), Duration::from_secs(5))
            .await
            .expect("target the npc");
        // the damage of a cast: how far the target's health falls in percent (it has 4000 hit points)
        let mut plain = vec![];
        for _ in 0..3 {
            plain.push(cast_damage(&gm, npc).await);
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let ac_of = |gm: &eq_bot::Bot| {
            let before = gm.with_model(|m| m.texts.len());
            gm.say("ac");
            before
        };
        let b0 = ac_of(&gm);
        tokio::time::sleep(Duration::from_secs(1)).await;
        gm.move_item_slot(23, 33, 0);
        gm.move_item_slot(33, 2, 0);
        tokio::time::sleep(Duration::from_millis(800)).await;
        let b1 = ac_of(&gm);
        tokio::time::sleep(Duration::from_secs(1)).await;
        eprintln!(
            "[focus] ac before {:?} after {:?}",
            gm.with_model(|m| m.texts[b0..].to_vec()),
            gm.with_model(|m| m.texts[b1..].to_vec())
        );
        let mut focused = vec![];
        for _ in 0..3 {
            focused.push(cast_damage(&gm, npc).await);
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        eprintln!("damage without {plain:?}, with the focus item worn {focused:?}");
        let (lo, hi) = (*plain.iter().min().unwrap(), *plain.iter().max().unwrap());
        assert!(lo > 0, "the cast does damage: {plain:?}");
        let f = *focused.iter().min().unwrap();
        assert!(
            f > hi,
            "the worn focus raises the damage of every cast: without {plain:?}, with {focused:?}"
        );
    });
}

/// One `#castspell 71` at `npc`: the damage of the OP_Damage packet the zone sends for the spell.
async fn cast_damage(gm: &eq_bot::Bot, npc: u16) -> u32 {
    let seen = gm.with_model(|m| m.damage_seen.len());
    gm.say("#castspell 71");
    gm.wait_until(
        |m| {
            m.damage_seen[seen..]
                .iter()
                .any(|d| d.0 == npc && d.2 == 71)
        },
        Duration::from_secs(10),
    )
    .await
    .unwrap_or_else(|_| {
        panic!(
            "the cast hurts the target: {:?}",
            gm.with_model(|m| m.damage_seen[seen..].to_vec())
        )
    });
    gm.with_model(|m| {
        m.damage_seen[seen..]
            .iter()
            .find(|d| d.0 == npc && d.2 == 71)
            .map_or(0, |d| d.3.max(0) as u32)
    })
}

/// A bow (1900040) and its arrows (1900041), made from the ration's row; a hardy NPC type for the targets.
fn archery_tweaks() -> Vec<String> {
    let copy = "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string();
    vec![
        copy.clone(),
        "UPDATE {p}items SET id = 1900040, name = 'Bot Bow', itemtype = 5, `range` = 200, delay = 30, damage = 5, \
         idfile = 'IT10', classes = 65535, races = 65535, slots = 2048, reqlevel = 0, reclevel = 0, stacksize = 1, \
         stackable = 0 WHERE id = 1425"
            .into(),
        copy.clone(),
        "UPDATE {p}items SET id = 1900041, name = 'Bot Arrow', itemtype = 27, `range` = 50, damage = 3, \
         idfile = 'IT1', classes = 65535, races = 65535, slots = 4194304, reqlevel = 0, reclevel = 0, stacksize = 100, \
         stackable = 1 WHERE id = 1425"
            .into(),
        copy,
        "UPDATE {p}npc_types SET hp = 100000, level = 20, special_abilities = ''".into(),
    ]
}

/// Archery that does its damage at once (`Combat:ProjectileDmgOnImpact` off): the shooter and the clients near it
/// see the arrow fly (`Mob::SendItemAnimation`, OP_SomeItemPacketMaybe) when a ranger fires its bow at an NPC
/// through OP_CombatAbility (range slot, skill Archery).
#[test]
fn group7_an_arrow_is_seen_flying_at_the_target() {
    let mut tweaks = archery_tweaks();
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES \
         (1, 'Combat:ProjectileDmgOnImpact', 'false'), (1, 'Combat:MinRangedAttackDist', '0')"
            .into(),
    );
    run_with(tweaks, |st| async move {
        let name = "Archgm";
        let mut gm = st.new_gm("archgm", name).await;
        let p = st.prefix.clone();
        st.conn()
            .await
            .query_drop(format!(
                "UPDATE {p}character_data SET level = 20, class = 4 WHERE name = '{name}'"
            ))
            .await
            .unwrap();
        give(&st, name, 11, 1900040, 1).await;
        give(&st, name, 22, 1900041, 20).await;
        st.enter(&mut gm, name).await;
        let target = spawn_crowd(&gm, &st, 1).await[0];
        gm.target_id(target);
        gm.wait_until(|m| m.target == Some(target), Duration::from_secs(5))
            .await
            .expect("target the NPC");
        let since = gm.op_count(ops::OP_SomeItemPacketMaybe);
        let mut shot = Vec::with_capacity(12);
        shot.extend(u32::from(target).to_le_bytes());
        shot.extend(11u32.to_le_bytes()); // the range slot
        shot.extend(7u32.to_le_bytes()); // Archery
        gm.send_raw(ops::OP_CombatAbility, shot);
        let seen = gm
            .wait_op(ops::OP_SomeItemPacketMaybe, since, Duration::from_secs(5))
            .await;
        let texts = gm.with_model(|m| m.texts.clone());
        assert!(
            seen,
            "the arrow's flight is sent; last texts: {:?}",
            &texts[texts.len().saturating_sub(8)..]
        );
    });
}

/// A mount spell (spell effect 113 with a `horses` row) cast by a GM on itself: the mount spawns next to it
/// (`Client::SummonHorse`, `Mob::CreateHorseSpawnPacket`) under the rider's name.
#[test]
fn group7_a_mount_spell_spawns_the_riders_horse() {
    let tweaks = vec![
        "INSERT INTO {p}horses SELECT * FROM horses".to_string(),
        "INSERT IGNORE INTO {p}spells_new SELECT s.* FROM spells_new s JOIN horses h ON h.filename = s.teleport_zone \
         WHERE s.effectid1 = 113 ORDER BY s.id LIMIT 1"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let name = "Horsegm";
        let mut gm = st.new_gm("horsegm", name).await;
        st.enter(&mut gm, name).await;
        let spell: u32 = st
            .conn()
            .await
            .query_first(format!(
                "SELECT id FROM {}spells_new WHERE effectid1 = 113 LIMIT 1",
                st.prefix
            ))
            .await
            .unwrap()
            .expect("a mount spell in the scratch spells");
        gm.say(&format!("#castspell {spell}"));
        let spawned = gm
            .wait_until(
                |m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name.contains("Horsegm`s_Mount"))
                },
                Duration::from_secs(10),
            )
            .await;
        let texts = gm.with_model(|m| m.texts.clone());
        assert!(
            spawned.is_ok(),
            "the mount spawns; last texts: {:?}",
            &texts[texts.len().saturating_sub(8)..]
        );
    });
}

/// Small requests a player's window makes: choosing no title (OP_SetTitle, title 0) is answered to the zone
/// (OP_SetTitleReply) and the adventure window's stats (OP_AdventureStatsRequest) are sent back
/// (OP_AdventureStatsReply), zero for a character without adventures.
#[test]
fn group7_title_and_adventure_stats_requests_are_answered() {
    run_with(vec![], |st| async move {
        let name = "Ranklessbot";
        let mut bot = st.new_character("ranklessbot", name).await;
        st.enter(&mut bot, name).await;
        let since = bot.op_count(ops::OP_SetTitleReply);
        bot.send_raw(ops::OP_SetTitle, vec![0u8; 8]);
        assert!(
            bot.wait_op(ops::OP_SetTitleReply, since, Duration::from_secs(5))
                .await,
            "the title change is answered"
        );
        let since = bot.op_count(ops::OP_AdventureStatsReply);
        bot.send_raw(ops::OP_AdventureStatsRequest, vec![]);
        assert!(
            bot.wait_op(ops::OP_AdventureStatsReply, since, Duration::from_secs(5))
                .await,
            "the adventure stats are sent"
        );
    });
}

/// Guilds from Lua: a character's script makes a guild it leads (`eq.create_guild`), another character's
/// script joins it (`eq.set_guild`), and the membership is stored.
#[test]
fn group7_a_quest_creates_a_guild_and_puts_a_character_in_it() {
    run_with(vec![], |st| async move {
        let (lead, mem) = ("Luaguildlead", "Luaguildmem");
        let mut a = st.new_character("luaguildlead", lead).await;
        let mut b = st.new_character("luaguildmem", mem).await;
        st.enter(&mut a, lead).await;
        st.enter(&mut b, mem).await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        a.say("makeguild");
        let mut gid: Option<u32> = None;
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            gid = c
                .query_first(format!("SELECT id FROM {p}guilds WHERE name = 'Lua Guild'"))
                .await
                .unwrap();
            if gid.is_some() {
                break;
            }
        }
        let gid = gid.expect("eq.create_guild made the guild");
        b.say(&format!("joinguild {gid}"));
        let joined = until_count(
            &st,
            &format!(
                "SELECT COUNT(*) FROM {p}guild_members WHERE guild_id = {gid} AND char_id = (SELECT id FROM {p}character_data WHERE name = '{mem}')"
            ),
            1,
            10,
        )
        .await;
        assert_eq!(joined, 1, "eq.set_guild put the character in the guild");
    });
}

/// A Lua mod (`mods/load_order.txt` next to the quests) defines `RegisterBug`: the client's bug report
/// (OP_Bug) reaches the hook, which answers the reporter and takes the report over (`ignore_default`).
#[test]
fn group7_a_lua_mod_takes_a_bug_report_over() {
    let tweaks = vec![
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bugs:ReportingSystemActive', 'true')"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let name = "Bugbot";
        let mut bot = st.new_character("bugbot", name).await;
        st.enter(&mut bot, name).await;
        // BugReport_Struct (8740 bytes): category name at 4, reporter at 68, the report at 2592
        let mut bug = vec![0u8; 8740];
        bug[4..9].copy_from_slice(b"Other");
        bug[68..68 + name.len()].copy_from_slice(name.as_bytes());
        let text = b"the bots found a bug";
        bug[2592..2592 + text.len()].copy_from_slice(text);
        let before = bot.with_model(|m| m.texts.len());
        bot.send_raw(ops::OP_Bug, bug);
        bot.wait_until(
            |m| {
                m.texts[before..]
                    .iter()
                    .any(|t| t.contains("mod took the bug: the bots found a bug"))
            },
            Duration::from_secs(5),
        )
        .await
        .expect("the mod's RegisterBug answered the reporter");
    });
}

/// A trap after `#repop` (`Zone::Repop`: ClearTrapPointers, UpdateAllTraps): it is set again and a player who
/// walks into it springs it.
#[test]
fn group7_a_trap_is_set_again_after_a_repop() {
    let tweaks = vec![
        "INSERT INTO {p}traps (id, zone, version, x, y, z, effect, effectvalue, effectvalue2, skill, maxzdiff, radius, \
         chance, message, respawn_time, respawn_var, level) \
         SELECT 1900050, '{short}', 0, x + 40, y, z, 4, 5, 10, 0, 50, 15, 100, '', 60, 0, 10 \
         FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let mut gm = st.new_gm("trapgm", "Trapgm").await;
        st.enter(&mut gm, "Trapgm").await;
        let name = "Trapbot";
        let mut bot = st.new_character("trapbot", name).await;
        st.enter(&mut bot, name).await;
        // the repop reads the trap's row again (SetTrapData): put it 40 units east of the player first
        let (x, y, z) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
        st.conn()
            .await
            .query_drop(format!(
                "UPDATE {}traps SET x = {}, y = {}, z = {} WHERE id = 1900050",
                st.prefix,
                (x + 40.0).round(),
                y.round(),
                z.round()
            ))
            .await
            .unwrap();
        eq_bot::scenario::gm_say(&gm, "#repop", "repopping now")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        tokio::time::sleep(Duration::from_secs(2)).await;
        let before = bot.with_model(|m| m.texts.len());
        bot.move_to_and_wait(x + 40.0, y, z, Duration::from_secs(10))
            .await
            .expect("walk onto the trap");
        bot.wait_until(
            |m| {
                m.texts[before..]
                    .iter()
                    .any(|t| t.contains("triggers a trap"))
            },
            Duration::from_secs(10),
        )
        .await
        .expect("the trap is set again after the repop and springs");
    });
}

/// Small requests of a player's windows, each answered: the guild message of the day (none, outside a guild),
/// the title list, the key ring, a cleared surname, a save, a book's text and an item link's item window; and a
/// "busy" answer to a trade request reaches the other player.
#[test]
fn group7_small_window_requests_are_answered() {
    use eq_rof2::structs::rof2;
    let tweaks = vec![
        "INSERT INTO {p}books (name, txtfile, language) VALUES ('BotBook', 'A tale of bots', 0)"
            .to_string(),
        // the ration, and the Ebon Crystal (Zone:EbonCrystalItemID)
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1425, 40902)".to_string(),
        // the ration is worn in the primary hand below: the stock row has no slots, so the zone would move it
        "UPDATE {p}items SET slots = 8192 WHERE id = 1425".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let (name, other) = ("Askbot", "Busybot");
        let mut bot = st.new_character("askbot", name).await;
        let mut busy = st.new_character("busybot", other).await;
        // a ration in the primary hand: what the bandolier below records
        give(&st, name, 13, 1425, 1).await;
        // five Ebon Crystals to turn into items and back
        st.conn()
            .await
            .query_drop(format!(
                "REPLACE INTO {p}character_currency (id, ebon_crystals) SELECT id, 5 FROM {p}character_data WHERE name = '{name}'",
                p = st.prefix
            ))
            .await
            .unwrap();
        st.enter(&mut bot, name).await;
        st.enter(&mut busy, other).await;
        let t = Duration::from_secs(5);
        let asks: [(eq_rof2::EmuOp, Vec<u8>, eq_rof2::EmuOp); 3] = [
            (ops::OP_GetGuildMOTD, vec![], ops::OP_GetGuildMOTDReply),
            (ops::OP_RequestTitles, vec![], ops::OP_SendTitleList),
            (ops::OP_ClearSurname, vec![], ops::OP_GMLastName),
        ];
        for (op, body, reply) in asks {
            let since = bot.op_count(reply);
            bot.send_raw(op, body);
            assert!(
                bot.wait_op(reply, since, t).await,
                "{op:?} is answered with {reply:?}"
            );
        }
        let before = bot.with_model(|m| m.texts.len());
        bot.send_raw(ops::OP_KeyRing, vec![]);
        bot.wait_until(
            |m| {
                m.texts[before..]
                    .iter()
                    .any(|x| x.contains("Keys on Keyring:"))
            },
            t,
        )
        .await
        .expect("the key ring is listed");
        // a save asked by the client (nothing comes back; the character is still served below)
        bot.send_raw(ops::OP_Save, vec![]);

        // the book's text (BookRequest_Struct of RoF2, no inventory slot)
        let mut book: rof2::BookRequest_Struct = eq_rof2::pod::zeroed();
        book.window = 0xFFFF_FFFF;
        book.invslot.Slot = -1;
        book.invslot.SubIndex = -1;
        book.invslot.AugIndex = -1;
        for (i, b) in b"BotBook".iter().enumerate() {
            book.txtfile[i] = *b as i8;
        }
        let since = bot.op_count(ops::OP_ReadBook);
        bot.send_raw(ops::OP_ReadBook, eq_rof2::pod::bytes(&book).to_vec());
        assert!(
            bot.wait_op(ops::OP_ReadBook, since, t).await,
            "the book's text is sent"
        );

        // an item link: the item's window (ItemPacketViewLink goes out as OP_ItemLinkResponse)
        let mut link: rof2::ItemViewRequest_Struct = eq_rof2::pod::zeroed();
        link.item_id = 1425;
        let since = bot.op_count(ops::OP_ItemLinkResponse);
        bot.send_raw(ops::OP_ItemLinkClick, eq_rof2::pod::bytes(&link).to_vec());
        assert!(
            bot.wait_op(ops::OP_ItemLinkResponse, since, t).await,
            "the linked item is sent"
        );

        // TradeBusy_Struct {to_mob_id, from_mob_id, type, unknown}: the other player is told
        let (me, them) = (bot.with_model(|m| m.me.id), busy.with_model(|m| m.me.id));
        let mut tb = Vec::with_capacity(12);
        tb.extend(u32::from(them).to_le_bytes());
        tb.extend(u32::from(me).to_le_bytes());
        tb.extend([1u8, 0, 0, 0]);
        let since = busy.op_count(ops::OP_TradeBusy);
        bot.send_raw(ops::OP_TradeBusy, tb);
        assert!(
            busy.wait_op(ops::OP_TradeBusy, since, t).await,
            "the other player is told busy"
        );

        // the merchant window's preview of an item (ItemPreview_Struct, 80 bytes), then the item itself
        let mut preview = 1425u32.to_le_bytes().to_vec();
        preview.resize(80, 0);
        for op in [ops::OP_ItemPreview, ops::OP_ItemPreviewRequest] {
            let since = bot.op_count(op);
            bot.send_raw(op, preview.clone());
            assert!(bot.wait_op(op, since, t).await, "{op:?} is answered");
        }

        let p = st.prefix.clone();
        let cid = format!("(SELECT id FROM {p}character_data WHERE name = '{name}')");
        // a potion belt slot (MovePotionToBelt_Struct {action 0 = add, slot, item})
        let mut belt = Vec::with_capacity(12);
        for v in [0u32, 0, 1425] {
            belt.extend(v.to_le_bytes());
        }
        bot.send_raw(ops::OP_PotionBelt, belt);
        let n = until_count(
            &st,
            &format!(
                "SELECT COUNT(*) FROM {p}character_potionbelt WHERE id = {cid} AND item_id = 1425"
            ),
            1,
            10,
        )
        .await;
        assert_eq!(n, 1, "the potion belt slot is saved");

        // a bandolier set of what is in the hands (BandolierCreate_Struct {action, number, name[32], ..}), then removed
        let mut set = vec![0u8; 40];
        set[5..11].copy_from_slice(b"Botset");
        bot.send_raw(ops::OP_Bandolier, set);
        let sql = format!(
            "SELECT COUNT(*) FROM {p}character_bandolier WHERE id = {cid} AND bandolier_id = 0 AND item_id = 1425"
        );
        assert_eq!(
            until_count(&st, &sql, 1, 10).await,
            1,
            "the bandolier set is saved"
        );
        let mut remove = vec![0u8; 40];
        remove[0..4].copy_from_slice(&1u32.to_le_bytes());
        bot.send_raw(ops::OP_Bandolier, remove);
        assert_eq!(until_count(&st, &sql, 0, 10).await, 0, "and removed");

        // the augmentation window's name of an item (RoF2 AugmentInfo_Struct {itemid, window, info[64], unknown})
        let mut info = 1425u32.to_le_bytes().to_vec();
        info.resize(76, 0);
        let since = bot.op_count(ops::OP_AugmentInfo);
        bot.send_raw(ops::OP_AugmentInfo, info);
        assert!(
            bot.wait_op(ops::OP_AugmentInfo, since, t).await,
            "the item's name is sent"
        );

        // two Ebon Crystals out of the count (CrystalReclaim_Struct {type 5 = ebon, amount}), then all reclaimed
        let ebon = |n: u32| {
            format!(
                "SELECT COUNT(*) FROM {p}character_currency WHERE id = {cid} AND ebon_crystals = {n}"
            )
        };
        let mut create = 5u32.to_le_bytes().to_vec();
        create.extend(2u32.to_le_bytes());
        bot.send_raw(ops::OP_CrystalCreate, create);
        assert_eq!(
            until_count(&st, &ebon(3), 1, 10).await,
            1,
            "two crystals became items"
        );
        bot.send_raw(ops::OP_CrystalReclaim, vec![]);
        assert_eq!(
            until_count(&st, &ebon(5), 1, 10).await,
            1,
            "the items went back to the count"
        );
    });
}

/// The tradeskill window with one recipe of the scenario (Bot Brew, 1900060: a ration in container type 17 makes a
/// ration): a search and the favorites list it (OP_RecipeReply), its components are listed (OP_RecipeDetails) and
/// its result can be inspected (OP_ItemPacket).
#[test]
fn group7_the_tradeskill_window_finds_and_shows_a_recipe() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string(),
        "INSERT INTO {p}tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, nofail, replace_container, notes, \
         must_learn, quest, enabled) VALUES (1900060, 'Bot Brew', 60, 0, 10, 0, 0, '', 0, 0, 1)"
            .to_string(),
        "INSERT INTO {p}tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, \
         salvagecount, iscontainer) VALUES (1900060, 17, 0, 0, 0, 0, 1), (1900060, 1425, 0, 0, 1, 0, 0), \
         (1900060, 1425, 1, 0, 0, 0, 0)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let name = "Brewbot";
        let mut bot = st.new_character("brewbot", name).await;
        st.enter(&mut bot, name).await;
        let t = Duration::from_secs(5);
        // RecipesSearch_Struct {object_type, some_id, mintrivial, maxtrivial, query[56], unknown, unknown}
        let mut search = Vec::with_capacity(80);
        for v in [17u32, 0, 0, 1000] {
            search.extend(v.to_le_bytes());
        }
        search.resize(80, 0);
        let since = bot.op_count(ops::OP_RecipeReply);
        bot.send_raw(ops::OP_RecipesSearch, search);
        assert!(
            bot.wait_op(ops::OP_RecipeReply, since, t).await,
            "the search lists the recipe"
        );
        // TradeskillFavorites_Struct {object_type, some_id, favorite_recipes[500]}
        let mut fav = Vec::with_capacity(8 + 4 * 500);
        for v in [17u32, 0, 1900060] {
            fav.extend(v.to_le_bytes());
        }
        fav.resize(8 + 4 * 500, 0);
        let since = bot.op_count(ops::OP_RecipeReply);
        bot.send_raw(ops::OP_RecipesFavorite, fav);
        assert!(
            bot.wait_op(ops::OP_RecipeReply, since, t).await,
            "the favorites list the recipe"
        );
        let since = bot.op_count(ops::OP_RecipeDetails);
        bot.send_raw(ops::OP_RecipeDetails, 1900060u32.to_le_bytes().to_vec());
        assert!(
            bot.wait_op(ops::OP_RecipeDetails, since, t).await,
            "the components are listed"
        );
        // TradeSkillRecipeInspect_Struct {recipe_id, unknown}
        let mut inspect = 1900060u32.to_le_bytes().to_vec();
        inspect.extend(0u32.to_le_bytes());
        let since = bot.op_count(ops::OP_ItemLinkResponse);
        bot.send_raw(ops::OP_TradeSkillRecipeInspect, inspect);
        assert!(
            bot.wait_op(ops::OP_ItemLinkResponse, since, t).await,
            "the result can be inspected"
        );
    });
}

/// An alternate currency merchant (class 70) beside the start point: currency 90 is counted in rations (1425), its one
/// ware is Journeyman's Boots (2300) for 5.
fn alt_merchant_tables() -> Vec<String> {
    vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1425, 2300)".into(),
        // the boots are bought into the bags below (the bot reads general slots): worn, they would go to the feet
        "UPDATE {p}items SET slots = 0 WHERE id = 2300".into(),
        "INSERT INTO {p}alternate_currency (id, item_id) VALUES (90, 1425)".into(),
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, merchant_id, alt_currency_id) \
         VALUES (1900070, 'Alt_Merchant_Cov', 50, 1, 70, 100, 0, 1, 1900070, 90)"
            .into(),
        "INSERT INTO {p}merchantlist (merchantid, slot, item, alt_currency_cost, probability) VALUES (1900070, 1, 2300, 5, 100)"
            .into(),
        "INSERT INTO {p}spawngroup (id, name) VALUES (1900070, 'cov1900070')".into(),
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900070, 1900070, 100)".into(),
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900070, 1900070, '{short}', 0, x + 3, y, z, 0, 10, 0 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .into(),
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Merchant:EnableAltCurrencySell', 'true')"
            .into(),
    ]
}

/// The alternate currency merchant's window: its list (OP_AltCurrencyMerchantRequest), a purchase that takes the
/// currency (OP_AltCurrencyPurchase), the sell price of the ware (OP_AltCurrencySellSelection) and its sale back
/// (OP_AltCurrencySell), then currency made into items and the items back into currency (OP_AltCurrencyReclaim).
#[test]
fn group7_an_alternate_currency_merchant_buys_and_sells() {
    run_with(alt_merchant_tables(), |st| async move {
        let name = "Altbot";
        let mut bot = st.new_character("altbot", name).await;
        let p = st.prefix.clone();
        let cid = format!("(SELECT id FROM {p}character_data WHERE name = '{name}')");
        st.conn()
            .await
            .query_drop(format!(
                "INSERT INTO {p}character_alt_currency (char_id, currency_id, amount) SELECT id, 90, 20 FROM {p}character_data WHERE name = '{name}'"
            ))
            .await
            .unwrap();
        st.enter(&mut bot, name).await;
        let t = Duration::from_secs(5);
        bot.wait_until(
            |m| {
                m.spawns
                    .values()
                    .any(|s| s.info.name.contains("Alt_Merchant"))
            },
            Duration::from_secs(15),
        )
        .await
        .expect("the merchant spawns");
        let (npc, x, y, z) = bot.with_model(|m| {
            let s = m
                .spawns
                .values()
                .find(|s| s.info.name.contains("Alt_Merchant"))
                .unwrap();
            (s.info.id, s.info.x, s.info.y, s.info.z)
        });
        bot.move_to_and_wait(x - 2.0, y, z, Duration::from_secs(10))
            .await
            .expect("walk to the merchant");
        let amount = |n: u32| {
            format!(
                "SELECT COUNT(*) FROM {p}character_alt_currency WHERE char_id = {cid} AND currency_id = 90 AND amount = {n}"
            )
        };

        let since = bot.op_count(ops::OP_AltCurrencyMerchantReply);
        bot.send_raw(
            ops::OP_AltCurrencyMerchantRequest,
            npc.to_le_bytes().to_vec(),
        );
        assert!(
            bot.wait_op(ops::OP_AltCurrencyMerchantReply, since, t)
                .await,
            "the merchant's list is sent"
        );

        // AltCurrencyPurchaseItem_Struct {merchant_entity_id, item_id, unknown}
        let mut buy = npc.to_le_bytes().to_vec();
        buy.extend(2300u32.to_le_bytes());
        buy.extend(0u32.to_le_bytes());
        bot.send_raw(ops::OP_AltCurrencyPurchase, buy);
        assert_eq!(
            until_count(&st, &amount(15), 1, 10).await,
            1,
            "the boots cost 5 of the 20"
        );
        bot.wait_until(
            |m| m.inv.values().any(|i| *i == 2300),
            Duration::from_secs(5),
        )
        .await
        .expect("the boots are in the inventory");
        let slot = bot.item_slot(2300).unwrap();

        // RoF2 AltCurrencySelectItem_Struct {merchant_entity_id, inventory_slot (typeless, 8 bytes), the rest unknown: 80 bytes}
        let typeless = |slot: i16| -> Vec<u8> {
            [slot, -1, -1, 0]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect()
        };
        let mut select = npc.to_le_bytes().to_vec();
        select.extend(typeless(slot));
        select.resize(80, 0);
        let since = bot.op_count(ops::OP_AltCurrencySellSelection);
        bot.send_raw(ops::OP_AltCurrencySellSelection, select);
        assert!(
            bot.wait_op(ops::OP_AltCurrencySellSelection, since, t)
                .await,
            "the sell price is sent"
        );

        // RoF2 AltCurrencySellItem_Struct {merchant_entity_id, inventory_slot, charges, cost}
        let mut sell = npc.to_le_bytes().to_vec();
        sell.extend(typeless(slot));
        sell.extend(1u32.to_le_bytes());
        sell.extend(0u32.to_le_bytes());
        let since = bot.op_count(ops::OP_AltCurrencySell);
        bot.send_raw(ops::OP_AltCurrencySell, sell);
        assert!(
            bot.wait_op(ops::OP_AltCurrencySell, since, t).await,
            "the sale is answered"
        );
        bot.forget_slot(slot);

        // AltCurrencyReclaim_Struct {currency_id, unknown, count, reclaim_flag}: 3 units out as items, then back
        let before: u32 = st
            .conn()
            .await
            .query_first(format!("SELECT amount FROM {p}character_alt_currency WHERE char_id = {cid} AND currency_id = 90"))
            .await
            .unwrap()
            .unwrap();
        let reclaim = |count: u32, flag: u32| -> Vec<u8> {
            [90u32, 0, count, flag]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect()
        };
        bot.send_raw(ops::OP_AltCurrencyReclaim, reclaim(3, 0));
        assert_eq!(
            until_count(&st, &amount(before - 3), 1, 10).await,
            1,
            "3 units became rations"
        );
        bot.send_raw(ops::OP_AltCurrencyReclaim, reclaim(0, 1));
        assert_eq!(
            until_count(&st, &amount(before), 1, 10).await,
            1,
            "the rations went back to the count"
        );
    });
}
