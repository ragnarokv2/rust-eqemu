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

use crate::merc_common::{dummy_type, hire, sees_heal, spawn_npc, tweaks};

#[test]
fn a_tank_merc_fights_what_its_owner_attacks() {
    let t = tweaks(&[&dummy_type(1900070, "Dummy_MercFight")]);
    crate::common::run_with(t, |st| async move {
        let (mut gm, merc, _name) = hire(&st, "mercfightgm", "Mercfightgm", 1).await;
        let dummy = spawn_npc(&mut gm, 1900070).await;
        gm.target_id(dummy);
        gm.auto_attack(true);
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
        let (mut gm, merc, _name) = hire(&st, "mercnukegm", "Mercnukegm", 3).await;
        let dummy = spawn_npc(&mut gm, 1900071).await;
        gm.target_id(dummy);
        gm.auto_attack(true);
        // a spell's damage packet (the third field is the spell id, 0 for a swing): Blast of Cold from the merc
        gm.wait_until(
            move |m| {
                m.damage_seen
                    .iter()
                    .any(|&(t, s, spell, _)| t == dummy && s == merc && spell == 372)
            },
            Duration::from_secs(60),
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
