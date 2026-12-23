//! SE_Fear (23) and SE_Blind (20) of `Mob::SpellEffect`, and their fade (`BuffFadeBySlot`). An NPC runs from
//! fear point to fear point under `ai::engaged_step` while `currently_fleeing` (`Combat:EnableFearPathing`).
//! Not ported: the blind of bots. A client's server-driven fear run (`Client::AI_Start`) is client_fear.rs.

use crate::Server;
use crate::spell_data::SpellData;

const SE_BLIND: i32 = 20;

impl Server {
    /// `Mob::IsOfClientBot`
    pub(crate) fn is_of_client_bot(&self, id: u16) -> bool {
        self.entity.clients.contains_key(&id)
            || self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some())
    }

    /// The NPC starts running: the first fear point is found by the AI pass, which sees the target reached.
    fn start_spell_fleeing(&mut self, id: u16) {
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.ai.currently_fleeing = true;
            n.ai.fear_target = [n.position[0], n.position[1], n.position[2]];
        }
    }

    pub(crate) fn fear_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        effect: i32,
        buff_slot: i32,
    ) {
        if effect == SE_BLIND {
            // 'cure blind': a beneficial instant spell takes a blind buff off with a dispel roll
            if spell.is_beneficial() && spell.formula.buff_duration == 0 {
                let level = self.effective_caster_level(caster);
                let slots = self
                    .entity
                    .mob_ref(target)
                    .map_or(0, |m| m.buffs.slots.len());
                for slot in 0..slots {
                    let blind = self
                        .entity
                        .mob_ref(target)
                        .and_then(|m| m.buffs.slots[slot].as_ref())
                        .filter(|b| {
                            self.spells
                                .get(b.row.spell_id)
                                .is_some_and(|s| s.formula.effect_id.contains(&SE_BLIND))
                        })
                        .map(|b| b.row.caster_level);
                    if let Some(buff_level) = blind
                        && let Some(level) = level
                        && self.try_dispel(level, buff_level, 1)
                    {
                        self.fade_spell_buff(target, slot);
                        break;
                    }
                }
            } else if self.entity.npcs.contains_key(&target) {
                self.start_spell_fleeing(target);
            }
            return;
        }
        // SE_Fear: a player's or bot's fear is cut short (spell_effects.cpp:911)
        if let Ok(slot) = usize::try_from(buff_slot)
            && self.is_of_client_bot(target)
        {
            let cap = self
                .rules
                .i("Character:MaxFearDurationForPlayerCharacter")
                .max(0);
            if let Some(b) = self
                .buffs_mut(target)
                .and_then(|b| b.slots.get_mut(slot))
                .and_then(Option::as_mut)
                && b.row.ticsremaining > cap
            {
                b.row.ticsremaining = cap;
            }
        }
        if self.rules.b("Combat:EnableFearPathing") {
            if self.entity.clients.contains_key(&target) {
                // Client::AI_Start: the zone runs the client
                self.client_ai_start(target);
            }
            self.start_spell_fleeing(target);
        } else if let Ok(slot) = usize::try_from(buff_slot)
            && let Some(tics) = self
                .entity
                .mob_ref(target)
                .and_then(|m| m.buffs.slots.get(slot)?.as_ref())
                .map(|b| b.row.ticsremaining)
        {
            // the C++ stuns for the buff's duration instead of running
            // less the part of the tic that has passed
            let left = match self.entity.clients.get(&target) {
                Some(c) => c.tic_timer.remaining(),
                None => self
                    .entity
                    .npcs
                    .get(&target)
                    .map_or(6000, |n| n.regen_tic.remaining()),
            };
            let ms = tics.max(0).saturating_mul(6000) - (6000 - left.min(6000) as i32);
            self.stun_mob(target, ms);
        }
    }

    /// `BuffFadeBySlot`: no fear or blind buff left means the NPC stops fleeing.
    /// With no fear pathing the fade of a fear (`fear`, not a blind) calls `UnStun()`, whatever else is up.
    pub(crate) fn fear_faded(&mut self, id: u16, fear: bool) {
        if fear && !self.rules.b("Combat:EnableFearPathing") {
            self.unstun(id);
        }
        let (feared, blind) = self
            .entity
            .mob_ref(id)
            .map_or((false, false), |m| (m.buffs.feared, m.buffs.blind));
        if !feared && !blind && self.client_ai_controlled(id) {
            self.client_ai_stop(id);
        }
        if !feared
            && !blind
            && let Some(n) = self.entity.npcs.get_mut(&id)
        {
            n.ai.currently_fleeing = false;
        }
    }
}

#[cfg(test)]
mod tests {
    /// spell_effects.cpp:854 and 911: Character:MaxCharmDurationForPlayerCharacter and
    /// MaxFearDurationForPlayerCharacter cap a player's and a bot's buff, not an NPC's. Before, a
    /// bot's was not capped.
    #[tokio::test]
    async fn charm_and_fear_are_cut_short_for_players_and_bots() {
        let (mut s, bot, npc, owner) = crate::bot::spells::casting::tests::world().await;
        s.rules
            .set("Character:MaxCharmDurationForPlayerCharacter", "3");
        s.rules
            .set("Character:MaxFearDurationForPlayerCharacter", "2");
        let mut sp = crate::spell_effects::tests::spell(600, 0, 0, 100, false);
        sp.formula.no_resist = 1;
        for (id, charm, fear) in [(owner, 3, 2), (bot, 3, 2), (npc, 100, 100)] {
            let b = s.buffs_mut(id).expect("buffs");
            b.slots.resize_with(1, || None);
            b.slots[0] = Some(crate::buffs::Buff {
                row: Default::default(),
                caster: 0,
            });
            let tics = |s: &mut crate::Server, set: Option<i32>| {
                let b = s.buffs_mut(id).and_then(|b| b.slots[0].as_mut()).unwrap();
                if let Some(v) = set {
                    b.row.ticsremaining = v;
                }
                b.row.ticsremaining
            };
            tics(&mut s, Some(100));
            s.charm_duration(id, &sp, 0, 100.0);
            assert_eq!(tics(&mut s, None), charm, "charm {id}");
            tics(&mut s, Some(100));
            s.fear_effect(npc, id, &sp, 23, 0);
            assert_eq!(tics(&mut s, None), fear, "fear {id}");
        }
    }

    /// spell_effects.cpp:930: with no fear pathing a fear is `Stun(tics * 6000 - elapsed part of the tic)`,
    /// which a client is told with OP_Stun.
    #[tokio::test]
    async fn a_fear_without_pathing_stuns_through_mob_stun() {
        let (mut s, _bot, npc, owner) = crate::bot::spells::casting::tests::world().await;
        s.rules.set("Combat:EnableFearPathing", "false");
        let mut sp = crate::spell_effects::tests::spell(600, 0, 0, 100, false);
        sp.formula.no_resist = 1;
        let b = s.buffs_mut(owner).expect("buffs");
        b.slots.resize_with(1, || None);
        b.slots[0] = Some(crate::buffs::Buff {
            row: Default::default(),
            caster: 0,
        });
        b.slots[0].as_mut().unwrap().row.ticsremaining = 2;
        let c = s.entity.clients.get_mut(&owner).unwrap();
        crate::timer::set_for_test(10_000);
        c.tic_timer = crate::timer::Timer::new(6000);
        c.outbox.clear();
        crate::timer::set_for_test(11_000);
        s.fear_effect(npc, owner, &sp, 23, 0);
        let c = &s.entity.clients[&owner];
        let stun = c.outbox.iter().find(|(o, _)| *o == eq_rof2::ops::OP_Stun);
        assert_eq!(
            stun.map(|(_, d)| &d[..4]),
            Some(&11_000u32.to_le_bytes()[..])
        );
        // the fade un-stuns (spell_effects.cpp:4564-4567), even with another fear still up
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.buffs.feared = true;
        c.outbox.clear();
        s.fear_faded(owner, true);
        let c = s.entity.clients.get_mut(&owner).unwrap();
        assert!(!c.combat.stun.active());
        let stun = c.outbox.iter().find(|(o, _)| *o == eq_rof2::ops::OP_Stun);
        assert_eq!(stun.map(|(_, d)| &d[..4]), Some(&[0; 4][..]));
    }
}
