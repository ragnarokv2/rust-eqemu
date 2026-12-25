//! `Bot::BotRangedAttack` (zone/bot.cpp:1861) and `Bot::CheckDoubleRangedAttack`: a bot shoots its bow or
//! throws its range item. The damage is the client's (`do_archery_attack_damage`, `throwing_damage`) fed with
//! the bot's worn items; the ammo is spent from the bot's worn list.
//!
//! Not yet: the item procs of a bot's ranged hit (the client's read the client inventory), the "I do not
//! have any ammo!" alert, the quiver haste, and writing the spent ammo back to `bot_inventories`.

use crate::Server;
use crate::bot::stance;
use crate::item_instance::{ItemInstance, Serials};
use crate::special_attacks::{ItemView, view_of};

const SLOT_RANGE: usize = 11;
const SLOT_AMMO: usize = 22;
const ITEM_BOW: u8 = 5;
const ITEM_ARROW: u8 = 27;
const ITEM_LARGE_THROWING: u8 = 7;
const ITEM_SMALL_THROWING: u8 = 19;

impl Server {
    /// `tar->GetSpecialAbility(SpecialAbility::RangedAttackImmunity)`
    pub(crate) fn bot_target_ranged_immune(&self, target: u16) -> bool {
        self.fighter(target)
            .is_some_and(|m| m.special[crate::special_attacks::spec::RANGED_ATTACK_IMMUNITY] != 0)
    }

    /// `Bot::GetBotRangedValue` (bot.cpp:574): the bow's range and the arrow's, a thrown item's own range when
    /// the same item is in the ammo slot; 0 without a usable pair.
    pub(crate) fn bot_ranged_value(&self, id: u16) -> f32 {
        let (Some(range), Some(ammo)) = (
            self.bot_item_view(id, SLOT_RANGE),
            self.bot_item_view(id, SLOT_AMMO),
        ) else {
            return 0.0;
        };
        match range.item_type {
            ITEM_BOW if ammo.item_type == ITEM_ARROW => {
                f32::from(range.range) + f32::from(ammo.range)
            }
            ITEM_SMALL_THROWING | ITEM_LARGE_THROWING if range.id == ammo.id => {
                f32::from(range.range)
            }
            _ => 0.0,
        }
    }

    /// `Bot::IsAtRange(target)` (bot.cpp:7009): the target is within the bot's ranged value plus 5, and no nearer than
    /// `Combat:MinRangedAttackDist` (flat distance). Upstream nothing calls it; it is ported for completeness.
    #[allow(dead_code)]
    pub(crate) fn bot_is_at_range(&self, id: u16, target: u16) -> bool {
        let (Some(me), Some(t)) = (self.mob_pos(id), self.mob_pos(target)) else {
            return false;
        };
        let range = (self.bot_ranged_value(id) + 5.0).powi(2);
        let min = self.rules.i("Combat:MinRangedAttackDist");
        let d = (me[0] - t[0]).powi(2) + (me[1] - t[1]).powi(2);
        !(d > range || d < (min * min) as f32)
    }

    /// The view of what a bot wears in `slot`, as the damage formulas read it.
    pub(crate) fn bot_item_view(&self, id: u16, slot: usize) -> Option<ItemView> {
        let n = self.entity.npcs.get(&id)?;
        let w = n
            .bot
            .as_deref()?
            .worn
            .iter()
            .find(|w| w.slot as usize == slot)?;
        let mut inst = ItemInstance::new(w.item.clone(), w.charges, &mut Serials::default());
        inst.charges = w.charges;
        Some(view_of(&inst, n.race, n.class_, 0))
    }

    /// `Bot::BotRangedAttack(other, can_double_attack)`: true when a shot was fired.
    pub(crate) async fn bot_ranged_attack(
        &mut self,
        id: u16,
        target: u16,
        can_double: bool,
    ) -> bool {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        let Some(b) = n.bot.as_deref() else {
            return false;
        };
        let (pulling, returning, st) = (b.orders.pulling, b.orders.returning, b.stance);
        let blocked = n.mob.casting.is_casting()
            || n.buffs.divine_aura
            || n.combat.stun.active()
            || n.buffs.mezzed
            || n.appearance == 3;
        // bot.cpp:1872: a shot waits while the primary attack timer runs, or the ranged timer (`Check` restarts it
        // when due, the AI starts it again), unless it is the second of a double
        let waiting = !can_double
            && ((n.combat.timers.primary.enabled() && !n.combat.timers.primary.check_reset(false))
                || n.combat.ranged.active());
        if blocked || waiting || !self.attack_allowed(id, target) {
            return false;
        }
        // a target above 99% is left alone unless the bot is aggressive, pulling or returning
        if !pulling
            && !returning
            && !matches!(st, stance::AGGRESSIVE | stance::BURN | stance::AE_BURN)
            && self.fighter_hp_ratio(target) > 99.0
        {
            return false;
        }
        let Some(range) = self.bot_item_view(id, SLOT_RANGE) else {
            return false;
        };
        // no ammo at all (the bow's own checks come with it)
        let Some(ammo) = self.bot_item_view(id, SLOT_AMMO) else {
            self.bot_alert_once(id, "I do not have any ammo!");
            return false;
        };
        let bow = range.item_type == ITEM_BOW;
        let throwing = matches!(range.item_type, ITEM_SMALL_THROWING | ITEM_LARGE_THROWING);
        let min = self.rules.i("Bots:StackSizeMin");
        // bot.cpp:1925: the thrown item (not the ammo) must be a full stack or at least StackSizeMin
        let stack = self
            .bot_item(id, SLOT_RANGE as i16)
            .map_or(0, |w| i32::from(w.item.StackSize));
        let usable = if bow {
            ammo.item_type == ITEM_ARROW
        } else {
            throwing
                && ammo.charges >= 1
                && !((min != -1 && i32::from(range.charges) != stack)
                    || i32::from(range.charges) < min)
        };
        if !usable {
            if ammo.charges < 1 {
                self.bot_alert_once(id, "I do not have any ammo!");
            }
            return false;
        }
        if bow {
            Box::pin(self.do_archery_attack_damage(id, target, &range, &ammo, SLOT_AMMO as i16))
                .await;
            // Endless Quiver (ConsumeProjectile): 100 never spends an arrow
            let avoid = self.bonus_sum(id, 251) as i32;
            // bot.cpp:1966: the draw is made whenever the chance is under 100, expendable arrow or not
            let failed_avoid = avoid < 100 && self.roll_int(0, 99) > avoid;
            if self.rules.b("Bots:BotArcheryConsumesAmmo")
                && (range.expendable_arrow != 0 || avoid == 0 || failed_avoid)
            {
                self.bot_spend_ammo(id).await;
            }
        } else {
            Box::pin(self.throwing_damage(id, target, range.id, &range, SLOT_RANGE as i16)).await;
            if self.rules.b("Bots:BotThrowingConsumesAmmo") {
                self.bot_spend_ammo(id).await;
            }
        }
        self.common_break_invisible_from_combat(id);
        true
    }

    /// `if (!GetCombatRoundForAlerts()) { SetCombatRoundForAlerts(); RaidGroupSay(text); }`: a line a bot says once a
    /// combat round.
    pub(crate) fn bot_alert_once(&mut self, id: u16, text: &str) {
        let Some(b) = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
        else {
            return;
        };
        if !std::mem::replace(&mut b.process.combat_round_alert, true) {
            self.bot_raid_group_say(id, text);
        }
    }

    /// One charge of the ammo slot; with none left the item goes: `RemoveBotItemBySlot` (its `bot_inventories` row
    /// too) and `BotRemoveEquipItem`. The charge itself is not saved (only the memory changes, as upstream).
    async fn bot_spend_ammo(&mut self, id: u16) {
        let Some(b) = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
        else {
            return;
        };
        let Some(w) = b.worn.iter_mut().find(|w| w.slot as usize == SLOT_AMMO) else {
            return;
        };
        w.charges -= 1;
        if w.charges < 1 {
            self.bot_remove_item_by_slot(id, SLOT_AMMO as i16).await;
            self.bot_remove_equip_item(id, SLOT_AMMO as i16);
        }
    }

    /// `ranged_timer.Start()` after a shot of the AI (bot.cpp:2435): the period `SetAttackTimer` gave it, the range
    /// slot's delay (hand to hand when the item has no damage), hasted, with Hundred Hands.
    pub(crate) fn bot_start_ranged_timer(&mut self, id: u16) {
        let Some(m) = self.fighter(id) else { return };
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let units = crate::combat::bot_slot_units(n, &m, &self.rules, SLOT_RANGE);
        let haste = self.rules.f().haste(&m, &self.rules.formula, None);
        let hh = m.itembonuses.hundred_hands + m.spellbonuses.hundred_hands;
        let ms = crate::combat::hundred_hands_delay(
            units,
            crate::combat::delay_ms(units, haste, 1),
            hh,
            self.rules.b("Spells:Jun182014HundredHandsRevamp"),
        )
        .max(self.rules.i("Combat:MinHastedDelay").max(1) as u32);
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat.ranged.start(ms as i32);
            // `ranged_timer.GetDuration()` of `Bot::GetProcChances`
            n.combat.ranged_ms = ms;
        }
    }

    /// The shot of the AI: `ranged_timer.Check(false)`, `BotRangedAttack(tar) && CheckDoubleRangedAttack()` then
    /// `BotRangedAttack(tar, true)`, and `ranged_timer.Start()` whatever came of it.
    pub(crate) async fn bot_ranged_volley(&mut self, id: u16, target: u16) {
        if self
            .entity
            .npcs
            .get_mut(&id)
            .is_none_or(|n| n.combat.ranged.active())
        {
            return;
        }
        if Box::pin(self.bot_ranged_attack(id, target, false)).await
            && self.check_double_ranged_attack(id)
        {
            Box::pin(self.bot_ranged_attack(id, target, true)).await;
        }
        self.bot_start_ranged_timer(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::WornItem;
    use crate::bot::spawn::bot_from_data;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::bot_data::BotData;
    use std::sync::Arc;

    fn item(id: u32, ty: u8, dmg: u8, delay: u8, charges: i16) -> WornItem {
        let mut i: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        i.ID = id;
        i.ItemType = ty;
        i.Damage = u32::from(dmg);
        i.Delay = delay;
        i.Slots = 0xffff_ffff;
        i.Classes = 0xffff;
        i.Races = 0xffff;
        WornItem {
            slot: 0,
            item: Arc::new(i),
            color: 0,
            inst: None,
            charges,
        }
    }

    /// bot.cpp:7009: in range between `MinRangedAttackDist` and the ranged value plus 5.
    #[tokio::test]
    async fn a_target_is_at_range_between_the_minimum_and_the_bows_reach() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Archer".into(),
            race: 1,
            class_: 4,
            level: 30,
            hp: 500,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        let t = NpcType {
            level: 30,
            max_hp: 100_000,
            current_hp: 100_000,
            ..Default::default()
        };
        let npc = s.add_npc(crate::npc::Npc::new(
            Arc::new(t),
            0,
            [50.0, 0.0, 0.0, 0.0],
            None,
        ));
        let mut bow = item(2001, ITEM_BOW, 0, 40, 1);
        let mut arrow = item(2002, ITEM_ARROW, 5, 0, 2);
        let (mut b, mut a) = (*bow.item.as_ref(), *arrow.item.as_ref());
        b.Range = 100;
        a.Range = 0;
        (bow.item, arrow.item) = (Arc::new(b), Arc::new(a));
        bow.slot = SLOT_RANGE as i16;
        arrow.slot = SLOT_AMMO as i16;
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.position = [0.0; 4];
        n.bot.as_deref_mut().unwrap().worn.extend([bow, arrow]);
        assert!(s.bot_is_at_range(id, npc));
        s.entity.npcs.get_mut(&npc).unwrap().position[0] = 10.0;
        assert!(!s.bot_is_at_range(id, npc), "nearer than the minimum");
        s.entity.npcs.get_mut(&npc).unwrap().position[0] = 106.0;
        assert!(!s.bot_is_at_range(id, npc), "beyond the reach");
        // no bow: a ranged value of 0 never reaches the minimum
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .worn
            .clear();
        s.entity.npcs.get_mut(&npc).unwrap().position[0] = 50.0;
        assert!(!s.bot_is_at_range(id, npc));
    }

    /// bot.cpp:1861-2020: an aggressive bot with a bow and arrows shoots, spends one arrow and waits out the bow's
    /// delay; without arrows it does not shoot.
    #[tokio::test]
    async fn a_bot_shoots_its_bow_and_spends_an_arrow() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Archer".into(),
            race: 1,
            class_: 4,
            level: 30,
            hp: 500,
            ..Default::default()
        };
        let mut bot = bot_from_data(&row, None);
        bot.position = [1.0, 2.0, 3.0, 0.0];
        let id = s.add_bot(bot);
        let t = NpcType {
            level: 30,
            max_hp: 100_000,
            current_hp: 100_000,
            ..Default::default()
        };
        let npc = s.add_npc(crate::npc::Npc::new(
            Arc::new(t),
            0,
            [20.0, 2.0, 3.0, 0.0],
            None,
        ));
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            let b = n.bot.as_deref_mut().unwrap();
            b.stance = stance::AGGRESSIVE;
            for (slot, w) in [
                (SLOT_RANGE, item(2001, ITEM_BOW, 0, 40, 1)),
                (SLOT_AMMO, item(2002, ITEM_ARROW, 5, 0, 2)),
            ] {
                b.worn.push(WornItem {
                    slot: slot as i16,
                    ..w
                });
            }
        }
        // the AI's volley: the shot, then the timer
        s.bot_ranged_volley(id, npc).await;
        let n = s.entity.npcs.get_mut(&id).unwrap();
        assert_eq!(
            n.bot
                .as_deref()
                .unwrap()
                .worn
                .iter()
                .find(|w| w.slot == 22)
                .unwrap()
                .charges,
            1
        );
        assert!(n.combat.ranged.active(), "the bow's delay runs");
        assert!(
            !s.bot_ranged_attack(id, npc, false).await,
            "still in the delay"
        );
        // a bow with no damage takes the hand to hand delay (bot.cpp:5797)
        assert!(n_delay_is_positive(&s, id));
        assert!(
            s.bot_ranged_attack(id, npc, true).await,
            "the second shot of a double skips the delay"
        );
        let n = &s.entity.npcs[&id];
        assert!(
            n.bot
                .as_deref()
                .unwrap()
                .worn
                .iter()
                .all(|w| w.slot as usize != SLOT_AMMO),
            "the last arrow is gone"
        );
        assert!(!s.bot_ranged_attack(id, npc, true).await, "no arrows");
    }

    fn n_delay_is_positive(s: &crate::Server, id: u16) -> bool {
        s.entity.npcs[&id].combat.ranged.remaining() > 0
    }

    /// bot.cpp:626 `ChangeBotRangedWeapons`: ranged takes the blades off (wear changes for primary and secondary),
    /// puts the bow in the secondary hand (a third one); melee gives the blades back, primary then secondary.
    #[tokio::test]
    async fn a_bot_swaps_between_its_blades_and_its_bow() {
        let (mut s, owner, _npc) = crate::spell_effects::tests::zone_fixture();
        s.cl(owner).unwrap().client_state = crate::client::ClientState::Connected;
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Archer".into(),
            race: 1,
            class_: 4,
            level: 30,
            hp: 500,
            ..Default::default()
        };
        let mut bot = bot_from_data(&row, None);
        let mut sword = item(2003, 0, 7, 30, 1);
        let dagger = item(2004, 2, 5, 20, 1);
        let mut bow = item(2001, ITEM_BOW, 0, 40, 1);
        // materials of their own: a wear change that repeats the slot's last one is not sent
        for w in [&mut sword, &mut bow] {
            Arc::make_mut(&mut w.item).IDFile[..4].copy_from_slice(&b"IT10".map(|c| c as i8));
        }
        let arrows = item(2002, ITEM_ARROW, 5, 0, 20);
        {
            let b = bot.bot.as_deref_mut().unwrap();
            for (slot, w) in [
                (13, &sword),
                (14, &dagger),
                (SLOT_RANGE, &bow),
                (SLOT_AMMO, &arrows),
            ] {
                b.worn.push(WornItem {
                    slot: slot as i16,
                    ..w.clone()
                });
            }
        }
        bot.equipment[13] = Some(sword.item.clone());
        bot.equipment[14] = Some(dagger.item.clone());
        let mut src = crate::item_data::DbItems::default();
        for w in [&sword, &dagger, &bow, &arrows] {
            src.insert(*w.item);
        }
        s.items.source = Box::new(src);
        s.load_items(vec![2001, 2002, 2003, 2004]).await;
        let id = s.add_bot(bot);
        let wear = |s: &mut Server| -> Vec<u8> {
            let out = s
                .cl(owner)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_WearChange)
                .map(|(_, b)| {
                    let w: eq_rof2::structs::emu::WearChange_Struct =
                        eq_rof2::pod::read(b).unwrap();
                    w.wear_slot_id
                })
                .collect();
            s.cl(owner).unwrap().outbox.clear();
            out
        };
        wear(&mut s);
        s.bot_change_ranged_weapons(id, true);
        let n = &s.entity.npcs[&id];
        assert!(n.equipment[13].is_none(), "the primary is gone");
        assert_eq!(
            n.equipment[14].as_ref().map(|i| i.ID),
            Some(2001),
            "the bow in the secondary hand"
        );
        assert_eq!(wear(&mut s), vec![7, 8, 8]);
        s.bot_change_ranged_weapons(id, false);
        let n = &s.entity.npcs[&id];
        assert_eq!(n.equipment[13].as_ref().map(|i| i.ID), Some(2003));
        assert_eq!(n.equipment[14].as_ref().map(|i| i.ID), Some(2004));
        assert_eq!(wear(&mut s), vec![7, 8]);
    }

    /// bot.cpp:1971-1977: spending the last arrow of the ammo slot is `RemoveBotItemBySlot` (the `bot_inventories` row
    /// goes, so the arrows do not come back at the next load) and `BotRemoveEquipItem`; an arrow that is not the last
    /// only changes the charges in memory, the row keeps the count it has. Real database (skips without
    /// `EQEMU_SERVER_DIR`).
    #[tokio::test]
    async fn the_last_arrow_takes_its_inventory_row_with_it() {
        let tables: &[(&str, &str)] = &[];
        crate::itest::with_scratch(tables, |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            let mut c = db.conn().await.unwrap();
            db.repo::<eq_db_repos::tables::bot_inventories::BotInventories>()
                .insert_one(
                    &mut c,
                    eq_db_repos::tables::bot_inventories::BotInventories {
                        bot_id: 7,
                        slot_id: SLOT_AMMO as u32,
                        item_id: 2002,
                        inst_charges: 2,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            drop(c);
            let (mut s, _owner, _npc) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            let row = BotData {
                bot_id: 7,
                owner_id: 42,
                name: "Archer".into(),
                race: 1,
                class_: 4,
                level: 30,
                ..Default::default()
            };
            let mut bot = bot_from_data(&row, None);
            let w = item(2002, ITEM_ARROW, 5, 0, 2);
            bot.bot.as_deref_mut().unwrap().worn.push(WornItem {
                slot: SLOT_AMMO as i16,
                ..w
            });
            let id = s.add_bot(bot);
            let count = |db: crate::db::Db| async move {
                use mysql_async::prelude::Queryable;
                let mut c = db.conn().await.unwrap();
                c.query_first::<u32, _>(format!(
                    "SELECT COUNT(*) FROM {} WHERE bot_id = 7 AND slot_id = {SLOT_AMMO}",
                    db.t("bot_inventories")
                ))
                .await
                .unwrap()
                .unwrap()
            };
            s.bot_spend_ammo(id).await;
            assert_eq!(count(db.clone()).await, 1, "one arrow left: the row stays");
            s.bot_spend_ammo(id).await;
            assert_eq!(count(db.clone()).await, 0, "the last arrow: the row goes");
            assert!(
                s.entity.npcs[&id]
                    .bot
                    .as_deref()
                    .unwrap()
                    .worn
                    .iter()
                    .all(|w| w.slot as usize != SLOT_AMMO)
            );
        })
        .await;
    }

    /// bot.cpp:1936-1944 and special_attacks.cpp:728-740: a bot with no ammo says "I do not have any ammo!" once a
    /// combat round (not once a shot), and a rogue bot without a one hand piercer says "I can't backstab with this
    /// weapon!" once; the flag is cleared when the fight ends (`DoOutOfCombatChecks`).
    #[tokio::test]
    async fn a_bot_says_its_alerts_once_a_combat_round() {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        s.cl(owner).unwrap().client_state = crate::client::ClientState::Connected;
        crate::timer::set_for_test(1000);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Archer".into(),
            race: 1,
            class_: 9,
            level: 30,
            ..Default::default()
        };
        let mut bot = bot_from_data(&row, None);
        {
            let b = bot.bot.as_deref_mut().unwrap();
            b.owner = Some(owner);
            b.stance = stance::AGGRESSIVE;
            // a bow and no ammo; a one hand slasher in the primary hand
            for (slot, w) in [
                (SLOT_RANGE, item(2001, ITEM_BOW, 0, 40, 1)),
                (13, item(2005, 0, 7, 30, 1)),
            ] {
                b.worn.push(WornItem {
                    slot: slot as i16,
                    ..w
                });
            }
        }
        let id = s.add_bot(bot);
        let said = |s: &mut crate::Server, text: &str| {
            let n = s
                .cl(owner)
                .unwrap()
                .outbox
                .iter()
                .filter(|(_, d)| d.windows(text.len()).any(|w| w == text.as_bytes()))
                .count();
            s.cl(owner).unwrap().outbox.clear();
            n
        };
        said(&mut s, "x");
        for _ in 0..3 {
            s.bot_alert_once(id, "I do not have any ammo!");
        }
        assert_eq!(
            said(&mut s, "I do not have any ammo!"),
            1,
            "once, not per shot"
        );
        let clear = |s: &mut crate::Server| {
            s.entity
                .npcs
                .get_mut(&id)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap()
                .process
                .combat_round_alert = false
        };
        // one flag serves both lines: the ammo line above used this round's
        clear(&mut s);
        for _ in 0..3 {
            s.try_backstab(id, npc, 9000).await;
        }
        assert_eq!(
            said(&mut s, "I can't backstab with this weapon!"),
            1,
            "once a combat round"
        );
        // the fight is over: the flag is clear and the line is said again
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .process
            .combat_round_alert = false;
        s.try_backstab(id, npc, 9000).await;
        assert_eq!(said(&mut s, "I can't backstab with this weapon!"), 1);
    }

    /// DoArcheryAttackDmg's procs read what the shooter holds when the shot lands: a bot's worn bow and arrow, only while
    /// they are still the shot's (the bow's, the arrow's and the skill procs had no bot to look at before).
    #[tokio::test]
    async fn a_bots_shot_sees_its_worn_bow_and_arrow() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Archer".into(),
            race: 1,
            class_: 4,
            level: 30,
            ..Default::default()
        };
        let mut bot = bot_from_data(&row, None);
        let (mut bow, mut arrow) = (
            item(2001, ITEM_BOW, 0, 40, 1),
            item(2002, ITEM_ARROW, 5, 0, 20),
        );
        bow.slot = SLOT_RANGE as i16;
        arrow.slot = SLOT_AMMO as i16;
        bot.bot.as_deref_mut().unwrap().worn.extend([bow, arrow]);
        let id = s.add_bot(bot);
        assert_eq!(
            s.held_item(id, SLOT_RANGE as i16, 2001).map(|i| i.id()),
            Some(2001)
        );
        assert_eq!(
            s.held_item(id, SLOT_AMMO as i16, 2002).map(|i| i.id()),
            Some(2002)
        );
        assert!(
            s.held_item(id, SLOT_RANGE as i16, 9999).is_none(),
            "changed mid-flight"
        );
        assert!(s.held_item(id, SLOT_AMMO as i16, 0).is_none());
    }
}
