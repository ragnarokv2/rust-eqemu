//! M5 of docs/bots-mercs-plan.md: a hired merc fights beside its owner (`Merc::AI_Process`, zone/merc.cpp, the
//! melee of `Merc::Attack`) and heals it (`Merc::AICastSpell`, `GetBestMercSpellForHeal`). The warrior merc
//! (tank) swings at what its owner attacks and stays in the zone; the cleric merc (healer) casts Minor Healing
//! on a wounded owner, who sees the cast and the hit points come back. The owner sees swings as damage packets
//! from the merc's entity, casts as the spell's text, hit points as the hit point updates. Skips without
//! EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use crate::merc_common::{dummy_type, engage, hire, hire_at, sees_heal, spawn_dummy, tweaks};

#[test]
fn a_tank_merc_fights_what_its_owner_attacks() {
    let t = tweaks(&[&dummy_type(1900070, "Dummy_MercFight")]);
    crate::common::run_with(t, |st| async move {
        let (mut gm, merc, _name) = hire(&st, "mercfightgm", "Mercfightgm", 1).await;
        let dummy = spawn_dummy(&mut gm, 1900070, "Dummy_MercFight").await;
        engage(&gm, dummy);
        // the merc joins the fight: damage from its entity on the dummy
        gm.wait_until(
            move |m| {
                m.damage_seen
                    .iter()
                    .any(|&(t, s, _, _)| t == dummy && s == merc)
            },
            Duration::from_secs(60),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the merc swung at the dummy: {e:?} {:?}",
                gm.with_model(|m| (m.damage_seen.clone(), m.texts.clone()))
            )
        });
        gm.auto_attack(false);
        // the dummy does no damage: the merc stands where it was
        gm.with_model(|m| assert!(m.spawns.contains_key(&merc), "the merc is still there"));
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_healer_merc_heals_its_wounded_owner() {
    crate::common::run_with(tweaks(&[]), |st| async move {
        let (gm, _merc, _name) = hire(&st, "mercheal", "Mercheal", 2).await;
        let me = gm.with_model(|m| m.me.id);
        gm.target_id(me);
        gm.say("#damage 25");
        // the owner's own hit point update: well under half
        gm.wait_until(|m| m.me.hp_pct < 50, Duration::from_secs(10))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the owner is wounded: {e:?} {:?}",
                    gm.with_model(|m| (m.me.hp_pct, m.texts.clone()))
                )
            });
        // the healer casts Minor Healing on it: the hit points jump (regeneration is slow)
        assert!(
            sees_heal(&gm, 10, 60).await,
            "the merc healed its owner: {:?}",
            gm.with_model(|m| (m.me.hp_pct, m.texts.clone()))
        );
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_merc_that_dies_leaves_the_zone_and_ends_the_group() {
    crate::common::run_with(tweaks(&[]), |st| async move {
        let (gm, merc, _name) = hire(&st, "mercdies", "Mercdies", 1).await;
        // `Merc::Death`: the merc is suspended (saved, depopped), not left standing or half removed
        let disbands = |m: &eq_bot::Model| {
            [ops::OP_GroupDisbandYou, ops::OP_GroupDisbandOther]
                .iter()
                .map(|o| m.op_counts.get(&o.0).copied().unwrap_or(0))
                .sum::<u64>()
        };
        let before = gm.with_model(disbands);
        gm.target_id(merc);
        gm.say("#kill");
        gm.wait_until(
            move |m| !m.spawns.contains_key(&merc),
            Duration::from_secs(15),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the dead merc is gone: {e:?} {:?}",
                gm.with_model(|m| m.texts.clone())
            )
        });
        // the group of two ends: the owner is told it is disbanded (counted from before the kill)
        gm.wait_until(move |m| disbands(m) > before, Duration::from_secs(15))
            .await
            .expect("the group of the owner and the merc is disbanded");
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_healer_merc_heals_a_wounded_group_member() {
    crate::common::run_with(tweaks(&[]), |st| async move {
        let (gm, _merc, merc_name) = hire(&st, "mercgroupa", "Mercgroupa", 2).await;
        let mut b = st.new_character("mercgroupb", "Mercgroupb").await;
        st.enter(&mut b, "Mercgroupb").await;
        // the owner invites the other player, who joins the group the merc is in
        let mut ev_b = b.events();
        gm.group_invite("Mercgroupb");
        ev_b.wait_for(
            |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
            Duration::from_secs(10),
        )
        .await
        .expect("the group invite");
        b.group_accept("Mercgroupa");
        b.wait_until(
            |m| m.group_members.iter().any(|n| n == &merc_name),
            Duration::from_secs(15),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the member's group lists the merc: {e:?} {:?}",
                b.with_model(|m| m.group_members.clone())
            )
        });
        // the owner wounds the member (about 66 hit points at level 1): well under half
        let b_id = b.with_model(|m| m.me.id);
        gm.target_id(b_id);
        gm.say("#damage 40");
        b.wait_until(|m| m.me.hp_pct < 50, Duration::from_secs(10))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the member is wounded: {e:?} {:?}",
                    b.with_model(|m| m.me.hp_pct)
                )
            });
        // the merc heals the member, not only its owner: the hit points jump (regeneration is slow)
        assert!(
            sees_heal(&b, 10, 60).await,
            "the merc healed the member: {:?}",
            b.with_model(|m| (m.me.hp_pct, m.texts.clone()))
        );
        gm.camp(Duration::from_millis(500)).await.expect("camp");
        b.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_caster_merc_nukes_what_its_owner_attacks() {
    let t = tweaks(&[&dummy_type(1900071, "Dummy_MercNuke")]);
    crate::common::run_with(t, |st| async move {
        let (mut gm, merc, _name) = hire_at(&st, "mercnukegm", "Mercnukegm", 3, 20).await;
        let dummy = spawn_dummy(&mut gm, 1900071, "Dummy_MercNuke").await;
        engage(&gm, dummy);
        // a spell's damage packet (the third field is the spell id, 65535 for a swing): Blast of Cold from the merc
        gm.wait_until(
            move |m| {
                m.damage_seen
                    .iter()
                    .any(|&(t, s, spell, _)| t == dummy && s == merc && spell == 372)
            },
            Duration::from_secs(90),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the merc nuked the dummy: {e:?} {:?}",
                gm.with_model(|m| (m.damage_seen.clone(), m.texts.clone()))
            )
        });
        gm.auto_attack(false);
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_melee_dps_merc_swings_at_what_its_owner_attacks() {
    let t = tweaks(&[&dummy_type(1900072, "Dummy_MercMelee")]);
    crate::common::run_with(t, |st| async move {
        // template 4: a rogue (class 9, melee DPS)
        let (mut gm, merc, _name) = hire(&st, "mercrogue", "Mercrogue", 4).await;
        let dummy = spawn_dummy(&mut gm, 1900072, "Dummy_MercMelee").await;
        engage(&gm, dummy);
        gm.wait_until(
            move |m| {
                m.damage_seen
                    .iter()
                    .any(|&(t, s, spell, _)| t == dummy && s == merc && spell == 0xFFFF)
            },
            Duration::from_secs(90),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the rogue merc swung at the dummy: {e:?} {:?}",
                gm.with_model(|m| (m.damage_seen.clone(), m.texts.clone()))
            )
        });
        gm.auto_attack(false);
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_merc_casts_its_burn_spell_only_in_the_burn_stance() {
    let t = tweaks(&[&dummy_type(1900073, "Dummy_MercBurn")]);
    crate::common::run_with(t, |st| async move {
        // template 5: a wizard with Blast of Cold (372) for every stance and Frost Bolt (54) for stance 7 (Burn)
        // only; it hires in Balanced
        let (mut gm, merc, _name) = hire_at(&st, "mercburn", "Mercburn", 5, 20).await;
        let dummy = spawn_dummy(&mut gm, 1900073, "Dummy_MercBurn").await;
        engage(&gm, dummy);
        let cast = move |spell: u32| {
            move |m: &eq_bot::Model| {
                m.damage_seen
                    .iter()
                    .any(|&(t, s, sp, _)| t == dummy && s == merc && sp == spell)
            }
        };
        // in Balanced the merc casts Blast of Cold, and Frost Bolt is not on its list
        gm.wait_until(cast(372), Duration::from_secs(90))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the merc nuked in Balanced: {e:?} {:?}",
                    gm.with_model(|m| m.damage_seen.clone())
                )
            });
        assert!(
            !gm.with_model(cast(54)),
            "the merc cast the Burn spell in Balanced: {:?}",
            gm.with_model(|m| m.damage_seen.clone())
        );
        // OP_MercenaryCommand: the second stance slot of the template, Burn
        let mut cmd = Vec::new();
        for v in [1u32, 1] {
            cmd.extend_from_slice(&v.to_le_bytes());
        }
        gm.send_raw(ops::OP_MercenaryCommand, cmd);
        gm.wait_until(cast(54), Duration::from_secs(90))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the merc cast Frost Bolt in Burn: {e:?} {:?}",
                    gm.with_model(|m| m.damage_seen.clone())
                )
            });
        gm.auto_attack(false);
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_healer_merc_buffs_its_owner_when_idle() {
    crate::common::run_with(tweaks(&[]), |st| async move {
        let before =
            |m: &eq_bot::Model| m.op_counts.get(&ops::OP_BuffCreate.0).copied().unwrap_or(0);
        // the cleric template lists Courage (202) as a buff: at rest the merc casts it on the people it stands with
        let (gm, _merc, _name) = hire(&st, "mercbuff", "Mercbuff", 2).await;
        let start = gm.with_model(before);
        gm.wait_until(move |m| before(m) > start, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the merc buffed its owner: {e:?} {:?}",
                    gm.with_model(|m| (before(m), m.texts.clone()))
                )
            });
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_merc_follows_its_owner() {
    crate::common::run_with(tweaks(&[]), |st| async move {
        let (gm, merc, _name) = hire(&st, "mercfollow", "Mercfollow", 1).await;
        let (x0, y0, z0) = gm.with_model(|m| (m.me.x, m.me.y, m.me.z));
        let (mx0, my0) = gm.with_model(|m| (m.spawns[&merc].info.x, m.spawns[&merc].info.y));
        let dist = |m: &eq_bot::Model| {
            m.spawns.get(&merc).map_or(f32::MAX, |s| {
                ((s.info.x - m.me.x).powi(2) + (s.info.y - m.me.y).powi(2)).sqrt()
            })
        };
        // the owner walks 400 units away: the merc, which stood beside it, has to come all that way after it
        gm.move_to_and_wait(x0 + 400.0, y0, z0, Duration::from_secs(120))
            .await
            .expect("the owner moves");
        gm.wait_until(move |m| dist(m) < 60.0, Duration::from_secs(90))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the merc followed: {e:?} {:?}",
                    gm.with_model(|m| (
                        dist(m),
                        m.me.x,
                        m.me.y,
                        m.spawns.get(&merc).map(|s| (s.info.x, s.info.y))
                    ))
                )
            });
        let (mx, my) = gm.with_model(|m| (m.spawns[&merc].info.x, m.spawns[&merc].info.y));
        assert!(
            ((mx - mx0).powi(2) + (my - my0).powi(2)).sqrt() > 300.0,
            "the merc walked the distance: ({mx0}, {my0}) to ({mx}, {my})"
        );
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_merc_takes_up_a_fight_its_owner_started_without_auto_attack() {
    let t = tweaks(&[&dummy_type(1900075, "Dummy_MercJoin")]);
    crate::common::run_with(t, |st| async move {
        let (mut gm, merc, _name) = hire(&st, "mercjoin", "Mercjoin", 1).await;
        let dummy = spawn_dummy(&mut gm, 1900075, "Dummy_MercJoin").await;
        // CheckHateList: the owner's target hates the owner (a hit of `#damage`, no auto attack): the merc joins in
        gm.target_id(dummy);
        gm.say("#damage 1");
        gm.wait_until(
            move |m| {
                m.damage_seen
                    .iter()
                    .any(|&(t, s, spell, _)| t == dummy && s == merc && spell == 0xFFFF)
            },
            Duration::from_secs(60),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the merc joined the owner's fight: {e:?} {:?}",
                gm.with_model(|m| m.damage_seen.clone())
            )
        });
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_healer_merc_cures_its_poisoned_owner() {
    // a quest script that tells the owner whether it carries the poison
    let quest = "function event_say(e)\n\
  if e.message ~= 'poisoned' then return end\n\
  e.self:Message(15, string.format('POISON %s', tostring(e.self:FindBuff(676))))\n\
end\n";
    // Cure Poison (203) as the cleric's cure (spell type 1 << 15), and Tashina (676): a poison counter that lasts
    // over a minute, which the GM casts on itself
    let t = tweaks(&[
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (203, 676)",
        "INSERT IGNORE INTO {p}merc_spell_list_entries (merc_spell_list_entry_id, merc_spell_list_id, spell_id, spell_type, stance_id, minlevel, maxlevel, slot, procChance) VALUES (6, 1, 203, 32768, 0, 1, 255, 3, 0)",
    ]);
    crate::common::run_with_quests(
        t,
        &[("global/global_player.lua", quest.to_string())],
        |st| async move {
            let (gm, _merc, _name) = hire(&st, "merccure", "Merccure", 2).await;
            let answers = |m: &eq_bot::Model| {
                m.texts
                    .iter()
                    .filter(|t| t.starts_with("POISON "))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            gm.say("#castspell 676");
            let mut was_poisoned = false;
            let mut cured = false;
            for _ in 0..40 {
                let seen = gm.with_model(|m| answers(m).len());
                gm.say("poisoned");
                let _ = gm
                    .wait_until(move |m| answers(m).len() > seen, Duration::from_secs(3))
                    .await;
                match gm.with_model(|m| answers(m).pop()).as_deref() {
                    Some("POISON true") => was_poisoned = true,
                    Some("POISON false") if was_poisoned => {
                        cured = true;
                        break;
                    }
                    _ => {}
                }
                eq_bot::time::sleep(Duration::from_secs(1)).await;
            }
            assert!(was_poisoned, "the poison landed on the owner");
            assert!(cured, "the merc cured the poison");
            gm.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}

#[test]
fn a_healer_merc_resurrects_a_dead_group_member() {
    // Reanimation (2168, 150 mana, 6 s) as the cleric's resurrection (spell type 1 << 16)
    // (the rule `Mercs:ResurrectRadius` is a squared distance, 50 by default: the merc, which stands a few
    // steps from its owner, would be too far from a corpse beside the owner)
    let t = tweaks(&[
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 2168",
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Mercs:ResurrectRadius', '10000')",
        "INSERT IGNORE INTO {p}merc_spell_list_entries (merc_spell_list_entry_id, merc_spell_list_id, spell_id, spell_type, stance_id, minlevel, maxlevel, slot, procChance) VALUES (7, 1, 2168, 65536, 0, 1, 255, 3, 0)",
    ]);
    crate::common::run_with(t, |st| async move {
        // the owner's own death suspends its merc (`Client::Death`): another member of the group dies instead
        let (gm, _merc, merc_name) = hire(&st, "mercreza", "Mercreza", 2).await;
        let mut b = st.new_character("mercrezb", "Mercrezb").await;
        st.enter(&mut b, "Mercrezb").await;
        let mut ev_b = b.events();
        gm.group_invite("Mercrezb");
        ev_b.wait_for(
            |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
            Duration::from_secs(10),
        )
        .await
        .expect("the group invite");
        b.group_accept("Mercreza");
        b.wait_until(
            |m| m.group_members.iter().any(|n| n == &merc_name),
            Duration::from_secs(15),
        )
        .await
        .expect("the member's group lists the merc");
        let since = b.op_count(ops::OP_RezzRequest);
        let b_id = b.with_model(|m| m.me.id);
        gm.target_id(b_id);
        gm.say("#kill");
        let offered = b
            .wait_op(ops::OP_RezzRequest, since, Duration::from_secs(60))
            .await;
        assert!(
            offered,
            "the merc offered the dead member a resurrection: {:?}",
            b.with_model(|m| m.texts.clone())
        );
        gm.camp(Duration::from_millis(500)).await.expect("camp");
        b.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_melee_dps_merc_casts_its_escape_spell_when_it_holds_the_hate() {
    // Fade (375, one second, on the caster) as the rogue's escape (spell type 1 << 4); the rogue's own list
    // (class 9, proficiency 1) has nothing else, so the only cast the owner sees is the escape
    let t = tweaks(&[
        &dummy_type(1900076, "Dummy_MercEscape"),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 375",
        "INSERT IGNORE INTO {p}merc_spell_lists (merc_spell_list_id, class_id, proficiency_id, name) VALUES (4, 9, 1, 'rogue apprentice')",
        "INSERT IGNORE INTO {p}merc_spell_list_entries (merc_spell_list_entry_id, merc_spell_list_id, spell_id, spell_type, stance_id, minlevel, maxlevel, slot, procChance) VALUES (8, 4, 375, 16, 0, 1, 255, 1, 0)",
    ]);
    crate::common::run_with(t, |st| async move {
        let begun = |m: &eq_bot::Model| m.op_counts.get(&ops::OP_BeginCast.0).copied().unwrap_or(0);
        let (mut gm, _merc, _name) = hire(&st, "mercescape", "Mercescape", 4).await;
        let dummy = spawn_dummy(&mut gm, 1900076, "Dummy_MercEscape").await;
        let before = gm.with_model(begun);
        engage(&gm, dummy);
        gm.wait_until(move |m| begun(m) > before, Duration::from_secs(90))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the rogue merc cast its escape spell: {e:?} {:?}",
                    gm.with_model(|m| (m.damage_seen.clone(), m.texts.clone()))
                )
            });
        gm.auto_attack(false);
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_tank_merc_taunts_a_target_whose_hate_its_owner_holds() {
    // Mercenary Taunt (17189) as the warrior's nuke (spell type 1): a tank taunts when it is not the top of the
    // target's hate list (`Merc::CheckTaunt`); the warrior's own list (class 1, proficiency 1) has nothing else
    let t = tweaks(&[
        &dummy_type(1900077, "Dummy_MercTaunt"),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (17189, 30698)",
        "INSERT IGNORE INTO {p}merc_spell_lists (merc_spell_list_id, class_id, proficiency_id, name) VALUES (5, 1, 1, 'warrior apprentice')",
        "INSERT IGNORE INTO {p}merc_spell_list_entries (merc_spell_list_entry_id, merc_spell_list_id, spell_id, spell_type, stance_id, minlevel, maxlevel, slot, procChance) VALUES (9, 5, 17189, 1, 0, 1, 255, 1, 0)",
    ]);
    crate::common::run_with(t, |st| async move {
        let begun = |m: &eq_bot::Model| m.op_counts.get(&ops::OP_BeginCast.0).copied().unwrap_or(0);
        let (mut gm, merc, _name) = hire(&st, "merctank", "Merctank", 1).await;
        let dummy = spawn_dummy(&mut gm, 1900077, "Dummy_MercTaunt").await;
        // the merc joins the fight and, its swings making the most hate, holds the top of the dummy's hate list
        gm.target_id(dummy);
        gm.say("#damage 1");
        gm.wait_until(
            move |m| {
                m.damage_seen
                    .iter()
                    .any(|&(t, s, spell, _)| t == dummy && s == merc && spell == 0xFFFF)
            },
            Duration::from_secs(60),
        )
        .await
        .expect("the merc fights");
        // (the merc's own taunt recasts after 6 s: wait that out first)
        eq_bot::time::sleep(Duration::from_secs(8)).await;
        let before = gm.with_model(begun);
        // the owner's own taunt (Ageless Enmity, 1000 hate) takes the top of the hate list whatever the merc's
        // swings made: the tank has to take it back (the owner's own cast is no packet to itself, so the one it
        // sees is the merc's)
        gm.say("#castspell 30698");
        gm.wait_until(move |m| begun(m) > before, Duration::from_secs(30))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the tank merc taunted: {e:?} {:?}",
                    gm.with_model(|m| m.texts.clone())
                )
            });
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_melee_dps_merc_casts_its_in_combat_buff_on_itself_only_while_fighting() {
    // Briarbark (8595, a self buff with a cast time) as the rogue's in-combat buff (spell type 1 << 10); a rogue
    // casts it in `AI_EngagedCastCheck` only, so the owner sees no cast before the fight
    let t = tweaks(&[
        &dummy_type(1900078, "Dummy_MercCombatBuff"),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 8595",
        "INSERT IGNORE INTO {p}merc_spell_lists (merc_spell_list_id, class_id, proficiency_id, name) VALUES (4, 9, 1, 'rogue apprentice')",
        "INSERT IGNORE INTO {p}merc_spell_list_entries (merc_spell_list_entry_id, merc_spell_list_id, spell_id, spell_type, stance_id, minlevel, maxlevel, slot, procChance) VALUES (10, 4, 8595, 1024, 0, 1, 255, 1, 0)",
    ]);
    crate::common::run_with(t, |st| async move {
        let begun = |m: &eq_bot::Model| m.op_counts.get(&ops::OP_BeginCast.0).copied().unwrap_or(0);
        let (mut gm, _merc, _name) = hire(&st, "merccombatbuff", "Merccombatbuff", 4).await;
        let dummy = spawn_dummy(&mut gm, 1900078, "Dummy_MercCombatBuff").await;
        // at rest for a while: no cast
        eq_bot::time::sleep(Duration::from_secs(8)).await;
        let before = gm.with_model(begun);
        assert_eq!(before, 0, "no cast before the fight");
        engage(&gm, dummy);
        gm.wait_until(move |m| begun(m) > before, Duration::from_secs(90))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the rogue merc cast its buff in the fight: {e:?} {:?}",
                    gm.with_model(|m| m.texts.clone())
                )
            });
        gm.auto_attack(false);
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_caster_merc_casts_an_area_nuke_on_what_it_fights() {
    // Sand Storm (1030, an area nuke around the target, 20 units) beside Blast of Cold on the wizard's list: with
    // three dummies standing together, the Balanced stance's targeted area nuke wants two near the target
    let t = tweaks(&[
        &dummy_type(1900079, "Dummy_MercAe"),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 1030",
        "INSERT IGNORE INTO {p}merc_spell_list_entries (merc_spell_list_entry_id, merc_spell_list_id, spell_id, spell_type, stance_id, minlevel, maxlevel, slot, procChance) VALUES (11, 2, 1030, 1, 0, 1, 255, 2, 0)",
    ]);
    crate::common::run_with(t, |st| async move {
        let (mut gm, merc, _name) = hire_at(&st, "mercae", "Mercae", 3, 20).await;
        let mut dummies = vec![spawn_dummy(&mut gm, 1900079, "Dummy_MercAe").await];
        for _ in 0..2 {
            dummies.push(crate::merc_common::spawn_npc(&mut gm, 1900079).await);
        }
        engage(&gm, dummies[0]);
        // the area nuke lands on the dummy the merc fights (the others are not on the merc's hate list: an NPC's
        // area spell reaches an NPC only by hate or faction) and never on the owner standing beside it
        let first = dummies[0];
        gm.wait_until(
            move |m| {
                m.damage_seen
                    .iter()
                    .any(|&(t, s, spell, _)| t == first && s == merc && spell == 1030)
            },
            Duration::from_secs(120),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the area nuke hit the dummy: {e:?} {:?}",
                gm.with_model(|m| m.damage_seen.clone())
            )
        });
        let me = gm.with_model(|m| m.me.id);
        assert!(
            gm.with_model(|m| m
                .damage_seen
                .iter()
                .all(|&(t, _, spell, _)| !(t == me && spell == 1030))),
            "the owner took no area nuke of its merc"
        );
        gm.auto_attack(false);
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_merc_defends_its_owner_against_an_npc_that_aggros_it() {
    // a raider of a faction that scowls at everyone (faction_list.base -2000, the player's race and class
    // modifiers none) aggros the owner on its own; a player who is no GM is what an NPC aggros. The merc, which
    // stands beside its owner, takes the raider on (`Merc::CheckHateList`: what hates the owner) without the owner
    // lifting a finger. A GM spawns the liaison and the raider.
    let t = tweaks(&[
        "INSERT INTO {p}faction_list (id, name, base) VALUES (99001, 'merc raiders', -2000)",
        "INSERT INTO {p}npc_faction (id, name, primaryfaction, ignore_primary_assist) VALUES (99001, 'merc raiders', 99001, 0)",
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, aggroradius, assistradius, npc_faction_id) \
         VALUES (1900082, 'Raider_MercDefend', 1, 1, 1, 100000, 0, 1, 1, 2, 200, 0, 99001)",
    ]);
    crate::common::run_with(t, |st| async move {
        let mut helper = st.new_gm("mercdefgm", "Mercdefgm").await;
        st.enter(&mut helper, "Mercdefgm").await;
        let mut owner = st.new_character("mercdefown", "Mercdefown").await;
        st.enter(&mut owner, "Mercdefown").await;
        let p = st.prefix.clone();
        let liaison_type: u32 = st
            .conn()
            .await
            .query_first(format!(
                "SELECT merchant_id FROM {p}merc_merchant_entries WHERE merc_merchant_entry_id = 1"
            ))
            .await
            .unwrap()
            .expect("the liaison's npc type");
        let liaison = crate::merc_common::spawn_npc(&mut helper, liaison_type).await;
        let known: std::collections::HashSet<u16> =
            owner.with_model(|m| m.spawns.keys().copied().collect());
        let mut body = Vec::new();
        for v in [1u32, u32::from(liaison), 0, 0] {
            body.extend_from_slice(&v.to_le_bytes());
        }
        owner.send_raw(ops::OP_MercenaryHire, body);
        let last_name = "Mercdefown's Mercenary".to_string();
        owner
            .wait_until(
                |m| {
                    m.spawns
                        .iter()
                        .any(|(k, s)| !known.contains(k) && s.info.last_name == last_name)
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the hired mercenary spawns");
        let merc = owner.with_model(|m| {
            *m.spawns
                .iter()
                .find(|(k, s)| !known.contains(k) && s.info.last_name == last_name)
                .unwrap()
                .0
        });
        let raider = spawn_dummy(&mut helper, 1900082, "Raider_MercDefend").await;
        owner
            .wait_until(
                move |m| {
                    m.damage_seen
                        .iter()
                        .any(|&(t, s, spell, _)| t == raider && s == merc && spell == 0xFFFF)
                },
                Duration::from_secs(90),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the merc fought the raider: {e:?} {:?}",
                    owner.with_model(|m| (m.damage_seen.clone(), m.texts.clone()))
                )
            });
        // (the raider went for the owner first: it did hit it)
        assert!(
            owner.with_model(|m| m
                .damage_seen
                .iter()
                .any(|&(t, s, _, _)| s == raider && t == m.me.id)),
            "the raider attacked the owner"
        );
        owner.camp(Duration::from_millis(500)).await.expect("camp");
        helper.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

#[test]
fn a_script_reads_what_a_merc_knows_about_itself_and_its_fight() {
    // lua_merc.cpp: the getters a script has of a merc (its template ids and cost formula, its owner, its hate and
    // reach), `ScaleStats` and `Suspend`
    let quest = "function event_say(e)\n\
  if e.message ~= 'mercstate' and e.message ~= 'mercsuspend' then return end\n\
  for _, mob in ipairs(eq.get_entity_list():GetMobList().entries) do\n\
    if mob:IsMerc() then\n\
      local m = mob:CastToMerc()\n\
      if e.message == 'mercsuspend' then e.self:Message(15, 'SUSPENDED ' .. tostring(m:Suspend())) return end\n\
      m:ScaleStats(50)\n\
      m:ScaleStats(100, true)\n\
      local d = e.self:GetTarget()\n\
      e.self:Message(15, string.format('MERCSTATE id=%d char=%d type=%d sub=%d name=%d cost=%d hated=%d owner=%s aggro=%s caster=%s reach=%s', m:GetMercenaryID(), m:GetMercenaryCharacterID(), m:GetMercenaryType(), m:GetMercenarySubtype(), m:GetMercenaryNameType(), m:GetCostFormula(), m:GetHatedCount(), tostring(m:GetOwnerOrSelf():GetName() == e.self:GetName()), tostring(m:HasOrMayGetAggro()), tostring(m:IsMercenaryCasterCombatRange(d)), tostring(m:GetMaxMeleeRangeToTarget(d) > 0)))\n\
    end\n\
  end\n\
end\n";
    let t = tweaks(&[&dummy_type(1900083, "Dummy_MercState")]);
    crate::common::run_with_quests(
        t,
        &[("global/global_player.lua", quest.to_string())],
        |st| async move {
            let (mut gm, merc, _name) = hire(&st, "mercstate", "Mercstate", 2).await;
            let dummy = spawn_dummy(&mut gm, 1900083, "Dummy_MercState").await;
            gm.target_id(dummy);
            gm.say("mercstate");
            gm.wait_until(
                |m| m.texts.iter().any(|t| t.starts_with("MERCSTATE ")),
                Duration::from_secs(10),
            )
            .await
            .expect("the script answers");
            // (the type and subtype are the template's dbstrings: upstream's query names them `merc_type_id` and
            // `merc_subtype_id`)
            let line = gm.with_model(|m| {
                m.texts
                    .iter()
                    .find(|t| t.starts_with("MERCSTATE "))
                    .cloned()
                    .unwrap()
            });
            assert!(
                line.starts_with("MERCSTATE id=1 ")
                    && line.ends_with(
                        "type=330000100 sub=330020105 name=0 cost=0 hated=0 owner=true aggro=false caster=true reach=true"
                    ),
                "{line}"
            );
            gm.say("mercsuspend");
            gm.wait_until(
                |m| m.texts.iter().any(|t| t.starts_with("SUSPENDED ")),
                Duration::from_secs(10),
            )
            .await
            .expect("the script suspends it");
            gm.wait_until(
                move |m| !m.spawns.contains_key(&merc),
                Duration::from_secs(10),
            )
            .await
            .expect("the suspended merc leaves the zone");
            gm.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
