//! Feign death (`client_packet.cpp` Handle_OP_FeignDeath, `Mob::SetFeigned`, `EntityList::ClearFeignAggro` and
//! `ClearZoneFeignAggro`, `Mob::AddFeignMemory` and the feign memory part of `AI_Process`, `Client::Process`'s forget
//! timer, `Client::BreakFeignDeathWhenCastOn`, SE_FeignDeath).
//!
//! `/feigndeath` rolls the skill (a skill of 100 or less counts whole, above that half of the rest) against a
//! random 0..160; a fail announces "<name> has fallen to the ground." and the player stays standing, a success
//! feigns: the pet goes with `Character:FeignKillsPet`, every NPC hating the player forgets them (an NPC of level
//! 35 and up remembers the player 60 percent of the time and fights again the moment they stand up), and after
//! two minutes of feigning the whole zone forgets. A feigned player cannot attack, adds no hate and is not seen
//! by aggro scans; standing, sitting, crouching or looting ends it, and so does a hostile spell that hits.
//!
//! The `EVENT_FEIGN_DEATH` quest events are raised below. Not ported: the `FeignedCastOnChance`
//! bonus beyond the SE 239 buffs and AAs, feigning pets' memory (pets keep their own `feigned` flag), the
//! mercenary and bot branches.

use crate::Server;
use crate::spell_data::SpellData;

const SKILL_FEIGN_DEATH: usize = 25;
const FEIGN_DEATH_REUSE: i32 = 9;
const FEIGN_MEMORY_DURATION: i32 = 120_000;
/// SpecialAbility::FeignDeathImmunity
const FEIGN_DEATH_IMMUNITY: usize = 27;
const STRING_FEIGNFAILED: u32 = 1456;
const FD_CAST_ON: u32 = 254;
const FD_CAST_ON_NO_BREAK: u32 = 9174;
const FEIGNED_CAST_ON_CHANCE: i32 = 239;
const CHAT_RED: u32 = 13;
const CHAT_SPELL_FAILURE: u32 = 289;
const FEIGN_FAIL_COLOR: u32 = 10;

impl Server {
    /// `Handle_OP_FeignDeath`.
    pub(crate) fn handle_feign_death(&mut self, id: u16) {
        let reduction = self.skill_reuse_time(id, SKILL_FEIGN_DEATH);
        if !self.has_skill(id, SKILL_FEIGN_DEATH) {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.combat.feign.active() {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            return;
        }
        // reuse time less the bonus skill reuse (SE_ReduceSkillTimer), at least a second
        let reuse = (FEIGN_DEATH_REUSE - reduction).max(1);
        c.combat.feign.start((reuse - 1) * 1000);
        let skill = c.skill_value(SKILL_FEIGN_DEATH, &self.rules);
        let (primary, secondary) = if skill > 100 {
            (100, (skill - 100) / 2)
        } else {
            (skill, 0)
        };
        let total = primary + secondary;
        let roll = self
            .zone
            .as_mut()
            .map_or(0.0, |z| z.spawns.random.real(0.0, 160.0));
        if roll > f64::from(total) {
            self.set_feigned(id, false);
            self.feign_failed_message(id);
        } else {
            self.set_feigned(id, true);
        }
        self.check_increase_skill(id, SKILL_FEIGN_DEATH, None, 5);
    }

    /// "<name> has fallen to the ground." to everybody within 200.
    fn feign_failed_message(&mut self, id: u16) {
        let name = self.clean_name(id);
        if let Some(from) = self.combat_body(id) {
            self.message_close_string(from, 200.0, FEIGN_FAIL_COLOR, STRING_FEIGNFAILED, &[&name]);
        }
    }

    /// `Mob::SetFeigned` for a client.
    pub(crate) fn set_feigned(&mut self, id: u16, feigned: bool) {
        if feigned {
            if self.rules.b("Character:FeignKillsPet") {
                self.depop_pet_of(id);
            }
            // CastToClient()->SetHorseId(0) (mob.cpp:8072)
            self.set_horse_id(id, 0);
            self.clear_feign_aggro(id);
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.combat.forget = Some(crate::timer::Timer::new(FEIGN_MEMORY_DURATION as u32));
                c.combat.feigned = true;
            }
        } else if let Some(c) = self.entity.clients.get_mut(&id) {
            c.combat.forget = None;
            c.combat.feigned = false;
        }
    }

    pub(crate) fn is_feigned(&self, id: u16) -> bool {
        self.entity
            .clients
            .get(&id)
            .is_some_and(|c| c.combat.feigned)
    }

    /// `EntityList::ClearFeignAggro`, for a player or a pet: every NPC that hates it (or remembers the player) forgets it, unless it is
    /// immune; one of level 35 and up remembers 60 percent of the time, the others let go of the XTarget slot.
    pub(crate) fn clear_feign_aggro(&mut self, id: u16) {
        let ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for nid in ids {
            let Some(n) = self.entity.npcs.get(&nid) else {
                continue;
            };
            // Mob::IsOnFeignMemory
            let has_aggro = n.combat.hate.contains(id)
                || self.entity.clients.contains_key(&id) && n.combat.feign_memory.contains(&id);
            if !has_aggro || n.ai.special[FEIGN_DEATH_IMMUNITY] != 0 {
                continue;
            }
            let level = n.level;
            // EVENT_FEIGN_DEATH: a script of the player or of the NPC that answers non-zero keeps the aggro
            if self.entity.clients.contains_key(&id)
                && self
                    .quests
                    .as_ref()
                    .is_some_and(|q| q.event_mentioned("feign_death"))
                && (self.quest_event_player_ex(
                    crate::quest::Event::FeignDeath,
                    id,
                    "",
                    0,
                    None,
                    Some(eq_quest_lua::EntRef::npc(u32::from(nid))),
                ) != 0
                    || self.quest_event_npc(
                        crate::quest::Event::FeignDeath,
                        nid,
                        Some(eq_quest_lua::EntRef::client(u32::from(id))),
                        "",
                        0,
                        &[],
                    ) != 0)
            {
                continue;
            }
            let remember = level >= 35 && self.roll_percent(60);
            let Some(n) = self.entity.npcs.get_mut(&nid) else {
                continue;
            };
            n.combat.hate.remove(id);
            n.combat.rampage.retain(|&r| r != id);
            if n.combat.target == Some(id) {
                n.combat.target = n.combat.hate.target();
                // (`SetTarget(GetMobWithMostHateOnList)`, mob.cpp:4960-4963)
                n.try_depop_target_locked();
            }
            // (a pet has no XTarget window: the removal below does nothing for one)
            if remember {
                n.combat.add_feign_memory(id);
            } else {
                self.client_remove_xtarget(id, nid);
            }
        }
    }

    /// `EntityList::ClearZoneFeignAggro`: the zone forgets the player (after two minutes of feigning).
    pub(crate) fn clear_zone_feign_aggro(&mut self, id: u16) {
        let ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for nid in ids {
            if let Some(n) = self.entity.npcs.get_mut(&nid) {
                n.remove_feign_memory(id);
            }
            self.client_remove_xtarget(id, nid);
        }
    }

    /// `Client::Process`'s forget timer: two minutes feigned and the zone forgets.
    pub(crate) fn feign_forget_tick(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if !c
            .combat
            .forget
            .as_mut()
            .is_some_and(crate::timer::Timer::check)
        {
            return;
        }
        c.combat.forget = None;
        c.message(0, "Your enemies have forgotten you!");
        self.clear_zone_feign_aggro(id);
    }

    /// The feign memory part of `AI_Process`: an idle NPC checks every 500 ms whether a player it remembers got up
    /// (it hates them again) or left (it forgets them), one per check; one that is fighting does not look.
    pub(crate) fn npc_feign_memory_tick(&mut self, nid: u16) {
        let Some(n) = self.entity.npcs.get_mut(&nid) else {
            return;
        };
        // only the idle branch of `AI_Process` looks (mob_ai.cpp:1356-1385), and only where combat is on
        if n.combat.feign_memory.is_empty() || n.is_engaged() {
            return;
        }
        // after `if (IsCasting()) return;` (mob_ai.cpp:973)
        if n.mob.casting.is_casting() {
            return;
        }
        if !self.zone.as_ref().is_some_and(|z| z.can_combat) {
            return;
        }
        let Some(n) = self.entity.npcs.get_mut(&nid) else {
            return;
        };
        if !n.combat.feign_remember.check() {
            return;
        }
        let memory: Vec<u16> = n.combat.feign_memory.iter().copied().collect();
        for who in memory {
            // `GetMob`: a player, or a pet that feigned
            let feigned = match self.entity.clients.get(&who) {
                Some(c) => Some(c.combat.feigned),
                None => self
                    .entity
                    .npcs
                    .get(&who)
                    .map(|n| n.pet.as_ref().is_some_and(|p| p.feigned)),
            };
            let Some(n) = self.entity.npcs.get_mut(&nid) else {
                return;
            };
            if feigned.is_none() {
                n.combat.remove_feign_memory(who);
            } else if feigned == Some(false) {
                n.combat.remove_feign_memory(who);
                // AddToHateList(remembered_mob, 1): the initial aggro bonus of a mob that is not on the list yet
                self.npc_add_to_hate_list(nid, who, 1, true);
                if let Some(n) = self.entity.npcs.get_mut(&nid) {
                    n.combat.target = n.combat.hate.target();
                }
                break;
            }
        }
    }

    /// `Client::BreakFeignDeathWhenCastOn`: a hostile spell that lands (or is resisted) on a feigned player
    /// stands them up, unless their `FeignedCastOnChance` holds.
    pub(crate) fn break_feign_death_when_cast_on(&mut self, id: u16, resisted: bool) {
        if !self.is_feigned(id) {
            return;
        }
        let mut chance = self.bonus_sum(id, FEIGNED_CAST_ON_CHANCE) as f64;
        if resisted {
            chance *= f64::from(self.rules.r("Spells:BreakFeignDeathWhenCastOn"));
        }
        if chance > 0.0 && self.roll_percent(chance as i64) {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(CHAT_SPELL_FAILURE, FD_CAST_ON_NO_BREAK);
            }
            return;
        }
        self.set_feigned(id, false);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message_string(CHAT_SPELL_FAILURE, FD_CAST_ON);
        }
    }

    /// SE_FeignDeath of a spell on a client (not Lifeburn): the spell's own chance, no skill.
    pub(crate) fn feign_death_effect(&mut self, id: u16, spell: &SpellData, i: usize) {
        if !self.entity.clients.contains_key(&id) {
            return;
        }
        let pass = self
            .zone
            .as_mut()
            .is_some_and(|z| z.spawns.random.int(0, 99) <= spell.formula.base_value[i]);
        if pass {
            self.set_feigned(id, true);
        } else {
            self.set_feigned(id, false);
            self.feign_failed_message(id);
        }
    }
}

impl crate::combat::Combat {
    /// `Mob::AddFeignMemory`
    pub(crate) fn add_feign_memory(&mut self, id: u16) {
        if self.feign_memory.is_empty() {
            self.feign_remember = crate::timer::Timer::new(500);
        }
        self.feign_memory.insert(id);
    }

    /// `Mob::RemoveFromFeignMemory`
    pub(crate) fn remove_feign_memory(&mut self, id: u16) {
        self.feign_memory.remove(&id);
        if self.feign_memory.is_empty() {
            self.feign_remember = crate::timer::Timer::disabled();
        }
    }

    /// `Mob::ClearFeignMemory`: the memory empties and its timer stops; the ids wait in `feign_forgotten`
    /// for the server's `RemoveXTarget` (the caller resets the last-fighting delay).
    pub(crate) fn clear_feign_memory(&mut self) {
        self.feign_forgotten
            .extend(std::mem::take(&mut self.feign_memory));
        self.feign_remember = crate::timer::Timer::disabled();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    /// `Mob::SetFeigned(true)` dismounts (`SetHorseId(0)`, mob.cpp:8072). Before, a feigned rider stayed mounted.
    #[test]
    fn feigning_dismounts() {
        let (mut s, client, npc) = world(10);
        s.entity.clients.get_mut(&client).unwrap().horse_id = npc;
        s.set_feigned(client, true);
        assert_eq!(s.entity.clients[&client].horse_id, 0);
        assert!(
            s.entity.npcs.get(&npc).is_none_or(|n| n.p_depop),
            "the mount goes"
        );
    }

    fn world(npc_level: u8) -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.class_ = 7;
        c.level = 40;
        c.pp.skills[SKILL_FEIGN_DEATH] = 500;
        let client = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(
            Arc::new(NpcType {
                max_hp: 1000,
                current_hp: 1000,
                level: npc_level,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(client, 100, 0);
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(client);
        crate::player_skills::cap_every_skill(&mut s, client);
        (s, client, npc)
    }

    /// A feign with a high skill works: the NPCs forget the player (a low level one for good), and the
    /// ability waits for its timer.
    #[test]
    fn feigning_makes_a_low_level_npc_forget() {
        let (mut s, client, npc) = world(20);
        s.handle_feign_death(client);
        assert!(s.is_feigned(client));
        let n = &s.entity.npcs[&npc];
        assert!(!n.combat.hate.contains(client));
        assert_eq!(n.combat.target, None);
        assert!(n.combat.feign_memory.is_empty(), "level 20 never remembers");
        // the reuse timer
        s.handle_feign_death(client);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("recovery time"))
        );
    }

    /// A skill below the roll fails: standing, "has fallen to the ground".
    #[test]
    fn a_failed_feign_announces_it() {
        let (mut s, client, _npc) = world(20);
        s.entity.clients.get_mut(&client).unwrap().pp.skills[SKILL_FEIGN_DEATH] = 1;
        let mut failed = false;
        for _ in 0..30 {
            s.entity.clients.get_mut(&client).unwrap().combat.feign = Default::default();
            s.handle_feign_death(client);
            if !s.is_feigned(client) {
                failed = true;
                break;
            }
        }
        assert!(failed, "at skill 1 nearly every roll fails");
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(4).any(|w| w == STRING_FEIGNFAILED.to_le_bytes()))
        );
    }

    /// A level 35+ NPC remembers (60 percent) and fights again when the player gets up; the memory is
    /// scrubbed when the player leaves, and the zone forgets after two minutes.
    #[test]
    fn a_high_level_npc_remembers_and_the_zone_forgets_after_two_minutes() {
        let (mut s, client, npc) = world(50);
        let mut remembered = false;
        for _ in 0..60 {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(client, 100, 0);
            s.clear_feign_aggro(client);
            if s.entity.npcs[&npc].combat.feign_memory.contains(&client) {
                remembered = true;
                break;
            }
        }
        assert!(remembered, "60 percent");
        // it gets up: the NPC hates the player again within a memory check
        s.entity.clients.get_mut(&client).unwrap().combat.feigned = false;
        crate::timer::set_for_test(10_600);
        s.npc_feign_memory_tick(npc);
        let n = &s.entity.npcs[&npc];
        assert!(n.combat.hate.contains(client));
        assert!(n.combat.feign_memory.is_empty());
        // memory of a player who left is dropped
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .add_feign_memory(client);
        s.remove_entity(client, None);
        assert!(s.entity.npcs[&npc].combat.feign_memory.is_empty());
    }

    /// PET_FEIGN's `SetFeigned(true)` is `EntityList::ClearFeignAggro`: NPCs let the pet go, and one of level 35 and up
    /// that remembers it hates it again when it gets up. Before, they kept attacking the feigned pet.
    #[test]
    fn a_feigned_pet_loses_the_aggro_of_the_npcs_until_it_gets_up() {
        let (mut s, client, npc) = world(50);
        let mut pet = crate::npc::Npc::new(Default::default(), 0, [0.0; 4], None);
        (pet.current_hp, pet.max_hp) = (100, 100);
        let kind = crate::pets::pet_type::NORMAL;
        pet.pet = Some(crate::pets::PetState::new(client, vec![], kind, 0, 0));
        let pet = s.add_npc(pet);
        let mut remembered = false;
        for _ in 0..60 {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.clear();
            n.combat.hate.add(pet, 100, 0);
            let mut state = s.entity.npcs[&pet].pet.clone().unwrap();
            let cx = crate::pets::CmdCtx {
                feared: false,
                aa: &|_| true,
                feign_chance: 100,
                feign_roll: 0,
            };
            let effects = state.command(crate::pets::cmd::FEIGN, &cx);
            s.entity.npcs.get_mut(&pet).unwrap().pet = Some(state);
            s.run_pet_effects(client, pet, effects);
            let n = &s.entity.npcs[&npc];
            assert!(!n.combat.hate.contains(pet));
            if n.combat.feign_memory.contains(&pet) {
                remembered = true;
                break;
            }
        }
        assert!(remembered, "60 percent");
        // still down: it stays remembered
        crate::timer::set_for_test(10_600);
        s.npc_feign_memory_tick(npc);
        assert!(s.entity.npcs[&npc].combat.feign_memory.contains(&pet));
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .pet
            .as_mut()
            .unwrap()
            .feigned = false;
        crate::timer::set_for_test(11_200);
        s.npc_feign_memory_tick(npc);
        let n = &s.entity.npcs[&npc];
        assert!(n.combat.hate.contains(pet) && n.combat.feign_memory.is_empty());
    }

    /// `AI_Process`: an NPC that remembers a player who got up calls `AddToHateList(player, 1)`, so a player not on
    /// its list yet carries `Aggro:InitialAggroBonus`. Before, the hate was a bare 1.
    #[test]
    fn a_remembered_player_who_gets_up_carries_the_initial_aggro_bonus() {
        let (mut s, client, npc) = world(50);
        // (an idle NPC: the memory is looked at only then)
        s.entity.npcs.get_mut(&npc).unwrap().combat.hate.clear();
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .add_feign_memory(client);
        s.entity.clients.get_mut(&client).unwrap().combat.feigned = false;
        crate::timer::set_for_test(10_600);
        s.npc_feign_memory_tick(npc);
        let bonus = i64::from(s.rules.i("Aggro:InitialAggroBonus"));
        assert!(bonus > 0);
        assert_eq!(s.entity.npcs[&npc].combat.hate.hate_of(client), 1 + bonus);
    }

    /// The feign memory is looked at only in the idle branch of `AI_Process` (mob_ai.cpp:1356-1385): an NPC that is fighting somebody
    /// does not hate the player who got up, and keeps the memory for when it is idle.
    #[test]
    fn a_fighting_npc_does_not_look_at_its_feign_memory() {
        let (mut s, client, npc) = world(50);
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.add_feign_memory(client);
        n.combat.hate.clear();
        n.combat.hate.add(4000, 100, 0);
        s.entity.clients.get_mut(&client).unwrap().combat.feigned = false;
        crate::timer::set_for_test(10_600);
        s.npc_feign_memory_tick(npc);
        assert!(!s.entity.npcs[&npc].combat.hate.contains(client));
        assert!(s.entity.npcs[&npc].combat.feign_memory.contains(&client));
        // idle again: it looks
        s.entity.npcs.get_mut(&npc).unwrap().combat.hate.clear();
        crate::timer::set_for_test(11_200);
        s.npc_feign_memory_tick(npc);
        assert!(s.entity.npcs[&npc].combat.hate.contains(client));
    }

    /// `Mob::RemoveFromFeignMemory`: the last one removed gives the last-fighting delays back to the rules; one that leaves others in
    /// the list does not (aggro.cpp:1617-1635).
    #[test]
    fn the_last_remembered_player_removed_resets_the_last_fighting_delay() {
        let (mut s, _client, npc) = world(50);
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.add_feign_memory(7);
        n.combat.add_feign_memory(8);
        n.last_fighting_delay_zero = true;
        n.remove_feign_memory(7);
        assert!(n.last_fighting_delay_zero);
        n.remove_feign_memory(8);
        assert!(!n.last_fighting_delay_zero);
    }

    /// The delays are given back by `RemoveFromFeignMemory` and `ClearFeignMemory` (aggro.cpp:1617-1652), not by the AI's own erasures
    /// from the list when a remembered player stands up or leaves (mob_ai.cpp:1371-1377): the zone forgetting a player resets them,
    /// the idle tick that hates the player again does not.
    #[test]
    fn only_the_removal_calls_reset_the_last_fighting_delay_and_not_the_ai_tick() {
        // the real caller: `EntityList::ClearZoneFeignAggro`
        let (mut s, client, npc) = world(50);
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.add_feign_memory(client);
        n.last_fighting_delay_zero = true;
        s.clear_zone_feign_aggro(client);
        assert!(s.entity.npcs[&npc].combat.feign_memory.is_empty());
        assert!(!s.entity.npcs[&npc].last_fighting_delay_zero);
        // the idle tick: the player stood up, the NPC hates them again and the delays stay as they were
        let (mut s, client, npc) = world(50);
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.add_feign_memory(client);
        n.combat.hate.clear();
        n.last_fighting_delay_zero = true;
        s.entity.clients.get_mut(&client).unwrap().combat.feigned = false;
        crate::timer::set_for_test(11_200);
        s.npc_feign_memory_tick(npc);
        assert!(s.entity.npcs[&npc].combat.hate.contains(client));
        assert!(s.entity.npcs[&npc].combat.feign_memory.is_empty());
        assert!(s.entity.npcs[&npc].last_fighting_delay_zero);
    }

    /// The memory is looked at only where combat is on (`zone->CanDoCombat()`, mob_ai.cpp:1363), and not in the middle of a cast
    /// (`IsCasting()` returns before, :973).
    #[test]
    fn an_npc_looks_at_its_feign_memory_only_where_combat_is_on_and_when_not_casting() {
        for (can_combat, casting, looks) in [
            (true, false, true),
            (false, false, false),
            (true, true, false),
        ] {
            let (mut s, client, npc) = world(50);
            s.zone.as_mut().unwrap().can_combat = can_combat;
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.add_feign_memory(client);
            n.combat.hate.clear();
            if casting {
                n.mob.casting.active = Some(crate::spells::Cast::npc(
                    Arc::new(crate::spell_effects::tests::spell(5303, 193, 1, 0, true)),
                    client,
                    30_000,
                    0,
                    0,
                ));
            }
            s.entity.clients.get_mut(&client).unwrap().combat.feigned = false;
            crate::timer::set_for_test(11_200);
            s.npc_feign_memory_tick(npc);
            assert_eq!(
                s.entity.npcs[&npc].combat.hate.contains(client),
                looks,
                "combat {can_combat} casting {casting}"
            );
        }
    }

    /// Two minutes of feigning: "Your enemies have forgotten you!", the memory goes.
    #[test]
    fn two_minutes_feigned_and_the_zone_forgets() {
        let (mut s, client, npc) = world(20);
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .add_feign_memory(client);
        s.set_feigned(client, true);
        s.feign_forget_tick(client);
        assert!(s.entity.npcs[&npc].combat.feign_memory.contains(&client));
        crate::timer::set_for_test(10_000 + 120_001);
        s.feign_forget_tick(client);
        assert!(s.entity.npcs[&npc].combat.feign_memory.is_empty());
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("forgotten you"))
        );
    }

    /// FeignDeathImmunity NPCs keep their hate list; a hostile spell stands a feigned player up.
    #[test]
    fn immune_npcs_and_spells_that_break_feign() {
        let (mut s, client, npc) = world(20);
        s.entity.npcs.get_mut(&npc).unwrap().ai.special[FEIGN_DEATH_IMMUNITY] = 1;
        s.set_feigned(client, true);
        assert!(s.entity.npcs[&npc].combat.hate.contains(client));
        s.break_feign_death_when_cast_on(client, false);
        assert!(!s.is_feigned(client), "the spell hit: standing");
    }

    /// `GetSkill`: a worn skill modifier counts.
    #[test]
    fn a_feign_modifier_counts() {
        let (mut s, client, _npc) = world(20);
        s.entity.clients.get_mut(&client).unwrap().pp.skills[SKILL_FEIGN_DEATH] = 1;
        crate::bonuses::wear_skill_mod(&mut s, client, SKILL_FEIGN_DEATH, 100_000);
        s.handle_feign_death(client);
        assert!(s.is_feigned(client), "a total of 550 cannot fail");
    }
}
