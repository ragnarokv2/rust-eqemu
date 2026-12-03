//! Hunger and thirst ticking down: `Client::DoStaminaHungerUpdate` on the `consume_food_timer`
//! (`CONSUMPTION_TIMER` 46 s, 92 s for a monk, scaled by Metabolism in `CalcBonuses`). Eating and
//! drinking are the client's own `OP_Consume` (item_use.rs).
//!
//! Kept: the timer follows the bonuses at the 6 s client tic, not at the moment a buff changes them.

use eq_rof2::ops::*;

use crate::Server;

const CONSUMPTION_TIMER: i64 = 46000;
const CONSUMPTION_MNK_TIMER: i64 = 92000;
const BAZAAR: u32 = 151;
const MONK: u8 = 7;

impl Server {
    /// `Client::DoStaminaHungerUpdate`: lose `Character:FoodLossPerUpdate` (three times on a horse),
    /// never in the Bazaar or for a GM, and tell the client. Song of Sustenance keeps both at 3500 or more.
    pub(crate) fn do_stamina_hunger_update(&mut self, id: u16) {
        let sustained = self.spell_mob(id).is_some_and(|m| m.spellbonuses.hunger);
        let in_bazaar = self.zone.as_ref().is_some_and(|z| z.zone_id == BAZAAR);
        let loss = self.rules.i("Character:FoodLossPerUpdate");
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let (mut food, mut water) = (6000, 6000);
        if !in_bazaar && !c.get_gm() {
            let loss = if c.horse_id != 0 {
                loss.wrapping_mul(3)
            } else {
                loss
            };
            c.pp.hunger_level = c.pp.hunger_level.wrapping_sub(loss).clamp(0, 6000);
            c.pp.thirst_level = c.pp.thirst_level.wrapping_sub(loss).clamp(0, 6000);
            if sustained {
                c.pp.hunger_level = c.pp.hunger_level.max(3500);
                c.pp.thirst_level = c.pp.thirst_level.max(3500);
            }
            food = c.pp.hunger_level;
            water = c.pp.thirst_level;
        }
        let mut p = (food as u32).to_le_bytes().to_vec();
        p.extend((water as u32).to_le_bytes());
        c.queue(OP_Stamina, p);
    }

    /// The `consume_food_timer` part of `Client::CalcBonuses`: the base time of the class, longer or
    /// shorter by the Metabolism of the buffs, the worn items and the AAs (percent).
    pub(crate) fn sync_consume_timer(&mut self, id: u16) {
        let Some(m) = self.spell_mob(id) else {
            return;
        };
        let metabolism = i64::from(m.spellbonuses.more.metabolism)
            + i64::from(m.itembonuses.more.metabolism)
            + i64::from(m.aabonuses.more.metabolism);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let base = if c.class_ == MONK {
            CONSUMPTION_MNK_TIMER
        } else {
            CONSUMPTION_TIMER
        };
        // int arithmetic in the C++ (the product fits)
        let timer = (base * (100 + metabolism) / 100) as u32;
        if timer != c.consume_food_timer.duration() {
            c.consume_food_timer.set_timer(timer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.level = 10;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn stamina(s: &mut Server, id: u16) -> Vec<Vec<u8>> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let (hit, rest): (Vec<_>, Vec<_>) = c.outbox.drain(..).partition(|(o, _)| *o == OP_Stamina);
        c.outbox.extend(rest);
        hit.into_iter().map(|(_, b)| b).collect()
    }

    #[test]
    fn the_stomach_empties_by_the_rule_and_the_client_is_told() {
        let (mut s, id) = fixture();
        {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.pp.hunger_level = 20;
            c.pp.thirst_level = 5000;
        }
        s.do_stamina_hunger_update(id);
        let c = &s.entity.clients[&id];
        assert_eq!((c.pp.hunger_level, c.pp.thirst_level), (0, 4968));
        let mut want = 0u32.to_le_bytes().to_vec();
        want.extend(4968u32.to_le_bytes());
        assert_eq!(stamina(&mut s, id), vec![want]);
        // a horse costs three times as much
        s.entity.clients.get_mut(&id).unwrap().horse_id = 5;
        s.do_stamina_hunger_update(id);
        assert_eq!({ s.entity.clients[&id].pp.thirst_level }, 4968 - 96);
    }

    #[test]
    fn a_gm_and_the_bazaar_do_not_starve() {
        let (mut s, id) = fixture();
        s.entity.clients.get_mut(&id).unwrap().pp.hunger_level = 1000;
        s.entity.clients.get_mut(&id).unwrap().pp.gm = 1;
        s.do_stamina_hunger_update(id);
        assert_eq!({ s.entity.clients[&id].pp.hunger_level }, 1000);
        let mut full = 6000u32.to_le_bytes().to_vec();
        full.extend(6000u32.to_le_bytes());
        assert_eq!(stamina(&mut s, id), vec![full]);
    }

    #[test]
    fn the_timer_follows_the_class_and_metabolism() {
        let (mut s, id) = fixture();
        s.entity.clients.get_mut(&id).unwrap().class_ = MONK;
        s.sync_consume_timer(id);
        assert_eq!(s.entity.clients[&id].consume_food_timer.duration(), 92000);
        // the timer fires after the time, the packet goes out
        crate::timer::set_for_test(92001);
        assert!(
            s.entity
                .clients
                .get_mut(&id)
                .unwrap()
                .consume_food_timer
                .check()
        );
    }

    #[test]
    fn metabolism_and_sustenance_are_spell_bonuses() {
        let mut b = eq_formulas::mob::StatBonuses::default();
        let m = crate::spell_bonuses::BonusMob::default();
        let fx = |id, value| crate::spell_bonuses::Fx {
            id,
            value,
            ..Default::default()
        };
        crate::spell_bonuses::apply_spell_bonus(&mut b, &m, &fx(233, -25));
        crate::spell_bonuses::apply_spell_bonus(&mut b, &m, &fx(233, -25));
        crate::spell_bonuses::apply_spell_bonus(&mut b, &m, &fx(115, 1));
        assert_eq!((b.more.metabolism, b.hunger), (-50, true));
        assert!(crate::spell_bonuses::handles(233) && crate::spell_bonuses::handles(115));
    }

    #[test]
    fn starvation_stops_the_regens_only_with_the_penalty_rule() {
        let (mut s, id) = fixture();
        s.entity.clients.get_mut(&id).unwrap().pp.hunger_level = 0;
        assert!(!s.entity.clients[&id].is_starved(&s.rules));
        s.rules.set("Character:EnableHungerPenalties", "true");
        let c = &s.entity.clients[&id];
        assert!(c.is_starved(&s.rules));
        assert_eq!(
            c.calc_mana_regen(&s.rules, false),
            c.calc_mana_regen(&s.rules, true)
        );
    }
}
