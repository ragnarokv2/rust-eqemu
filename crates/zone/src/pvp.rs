//! Player vs player: duel ends and messages (`EntityList::DuelMessage`, the duel part of
//! `Client::Death` and `Client::~Client`) and the damage cuts of `Client::Damage` / `NPC::Attack`
//! (upstream 1d9cb5c). Who may hit whom is `Server::attack_allowed` / `beneficial_allowed`.
//!
//! Kept from the C++: when a duelist dies to somebody who is not their opponent, the opponent's duel
//! is NOT ended (`SetDuelTarget(0)` runs first, so the lookup finds no one). As upstream, the duel
//! does not end by distance (upstream has no such rule). PVP regions (`temp_pvp`, `check_region_type_changes`) and the
//! guard faction assist (`PVPEnableGuardFactionAssist`, `pvp_guard_assist`) are below.

use crate::Server;
use crate::inventory::chat_color;
use eq_formulas::combat::DamageHitInfo;

/// `DUEL_FINISHED`, `DUEL_FLED`
const DUEL_FINISHED: u32 = 1088;
const DUEL_FLED: u32 = 1408;
/// skills: archery, throwing
const ARCHERY: usize = 7;
const THROWING: usize = 51;

/// `NPC::IsGuard`: the city guard races (some only in a given texture) and the three guard factions.
fn npc_is_guard(race: u16, texture: u8, faction: i32) -> bool {
    match race {
        44 => texture == 1 || texture == 2,
        139 => texture == 1,
        106 | 112 | 239 | 71 | 81 | 78 | 90 | 77 | 92 | 93 | 94 => true,
        _ => matches!(faction, 255 | 265 | 333),
    }
}

impl crate::client::Client {
    /// `Client::GetPVP(inc_temp = true)`: the flag, or standing in a PVP region.
    pub fn get_pvp(&self) -> bool {
        self.pp.pvp != 0 || self.temp_pvp
    }
}

impl Server {
    /// `EntityList::SendZonePVPUpdates(to)` (called when a client zones in): every PVP client announces its flag
    /// to the whole zone (`SendAppearancePacket(AppearanceType::PVP, GetPVP(), true, false, to)`: `whole_zone`
    /// wins over `to`).
    pub(crate) fn send_zone_pvp_updates(&mut self) {
        let pvp: Vec<u16> = self
            .entity
            .clients
            .values()
            .filter(|c| c.get_pvp())
            .map(|c| c.id)
            .collect();
        for id in pvp {
            self.send_appearance(id, 4, 1, true);
        }
    }

    /// `Client::CheckRegionTypeChanges`: leaving water clears the water aggro (`EntityList::ClearWaterAggro`);
    /// entering a PVP region of the water map makes the player temporarily PVP, leaving it ends that.
    pub(crate) fn check_region_type_changes(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let Some(water) = self.zone.as_ref().and_then(|z| z.spawns.water.as_ref()) else {
            return;
        };
        let p = c.position;
        let new = water
            .return_region_type(&eq_map::Vec3::new(p[0], p[1], p[2]))
            .0;
        if c.last_region == new {
            return;
        }
        if c.last_region == eq_map::water::RegionType::WATER.0 {
            self.clear_water_aggro(id);
        }
        // PVP servers keep everybody flagged, so only the region is remembered
        let pvp_server = self.rules.i("World:PVPSettings") > 0;
        let regions = self.rules.b("World:EnablePVPRegions");
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.last_region = new;
        if pvp_server {
            return;
        }
        if new == eq_map::water::RegionType::PVP.0 && regions {
            c.temp_pvp = true;
        } else if c.temp_pvp {
            c.temp_pvp = false;
        }
    }

    /// `EntityList::ClearWaterAggro(client)`: the underwater-only NPCs that hate the client (or remember it
    /// feigning) let go of it when it leaves the water.
    pub(crate) fn clear_water_aggro(&mut self, who: u16) {
        let ids: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| n.npc_type.underwater)
            .map(|(id, _)| *id)
            .collect();
        for nid in ids {
            let Some(n) = self.entity.npcs.get_mut(&nid) else {
                continue;
            };
            let on_list = n.combat.hate.contains(who);
            let had = on_list || n.combat.feign_memory.contains(&who);
            n.combat.hate.remove(who);
            n.combat.rampage.retain(|&r| r != who);
            n.remove_feign_memory(who);
            // (`if (CheckAggro(targ)) RemoveFromHateList(targ)`, entity.cpp:3590-3593: a mob that is not on the list keeps its target)
            if on_list && n.combat.target == Some(who) {
                n.combat.target = n.combat.hate.target();
                n.try_depop_target_locked();
            }
            if had {
                self.client_remove_xtarget(who, nid);
            }
        }
    }

    /// The `PVPEnableGuardFactionAssist` blocks of `Mob::Attack`, `NPC::Attack` and `SpellFinished`:
    /// a player (or a player's pet) hurts another player and the guards within 70 units that see
    /// either of them join in against the attacker when the victim stands better with them.
    pub(crate) fn pvp_guard_assist(&mut self, attacker: u16, victim: u16) {
        if !self.rules.b("Character:PVPEnableGuardFactionAssist")
            || attacker == victim
            || !self.entity.clients.contains_key(&victim)
        {
            return;
        }
        let owner = self.ultimate_owner(attacker);
        if !self.entity.clients.contains_key(&owner) {
            return;
        }
        let (Some(v), Some(a)) = (self.combat_body(victim), self.combat_body(attacker)) else {
            return;
        };
        let guards: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(id, n)| {
                !n.p_depop
                    && n.current_hp > 0
                    && npc_is_guard(n.npc_type.race, n.texture, self.primary_faction_of(**id))
            })
            .filter_map(|(id, n)| {
                let (dx, dy, dz) = (
                    v.pos[0] - n.position[0],
                    v.pos[1] - n.position[1],
                    v.pos[2] - n.position[2],
                );
                ((dx * dx + dy * dy + dz * dz).sqrt() <= 70.0).then_some(*id)
            })
            .collect();
        for g in guards {
            let Some(gb) = self.combat_body(g) else {
                continue;
            };
            if (self.melee_los(gb, v) || self.melee_los(gb, a))
                && self.reverse_faction_con(victim, g) <= self.reverse_faction_con(owner, g)
                && let Some(n) = self.entity.npcs.get_mut(&g)
            {
                n.combat.add_hate(attacker, 1, 0, false);
            }
        }
    }

    /// The appearance and the save of `Client::SetPVP` for a flag a level up set (`set_level` has no
    /// entity list to send it with).
    pub(crate) fn send_pvp_announcements(&mut self) {
        let due: Vec<u16> = self
            .entity
            .clients
            .iter_mut()
            .filter_map(|(id, c)| std::mem::take(&mut c.pvp_announce).then_some(*id))
            .collect();
        for id in due {
            self.send_appearance(id, 4, 1, true);
        }
    }

    /// `Client::Damage`'s PvP cut of a player's hit on a player: the damage to use, None = unchanged.
    pub(crate) fn pvp_damage(&self, source: u16, target: u16, hit: &DamageHitInfo) -> Option<i64> {
        let d = hit.damage_done;
        if d <= 0 || source == target || !self.entity.clients.contains_key(&target) {
            return None;
        }
        if self.entity.clients.contains_key(&source) {
            let pct = if hit.skill == ARCHERY || hit.skill == THROWING {
                80
            } else {
                67
            };
            // d * pct / 100 without the product, which a huge hit overflows
            return Some((d / 100 * pct + d % 100 * pct / 100).max(1));
        }
        // (a pet's halving is `NPC::Attack`'s alone: `pet_swing_pvp_damage`)
        None
    }

    /// `NPC::Attack` (attack.cpp:2383-2389): "pets do half damage to clients in pvp". The swing of a pet of a client or a bot at a
    /// client has `damage_done /= 2`, at least 1, whatever it is once `DoAttack` is done: a miss, a block, a parry or a riposte
    /// (0 to -4) become 1 damage too (an upstream quirk, kept), only the invulnerable hit stays. The pet's special attacks do
    /// not go through `NPC::Attack`.
    pub(crate) fn pet_swing_pvp_damage(&self, source: u16, target: u16, damage: i64) -> i64 {
        if damage == eq_formulas::combat::DMG_INVULNERABLE
            || !self.entity.clients.contains_key(&target)
        {
            return damage;
        }
        let owner = self
            .entity
            .npcs
            .get(&source)
            .and_then(|n| n.pet.as_ref())
            .filter(|p| p.pet_type != crate::pets::pet_type::SWARM)
            .map(|p| p.owner);
        let owner_is_client_or_bot = owner.is_some_and(|o| {
            self.entity.clients.contains_key(&o)
                || self.entity.npcs.get(&o).is_some_and(|n| n.bot.is_some())
        });
        if owner_is_client_or_bot {
            (damage / 2).max(1)
        } else {
            damage
        }
    }

    /// The player-vs-player part of a spell's reach: both ends belong to different players (a pet
    /// counts as its owner). Some(allowed) then, None for anything else.
    pub(crate) fn pvp_spell_allowed(
        &self,
        caster: u16,
        target: u16,
        detrimental: bool,
    ) -> Option<bool> {
        let (a, b) = (self.ultimate_owner(caster), self.ultimate_owner(target));
        (a != b && self.entity.clients.contains_key(&a) && self.entity.clients.contains_key(&b))
            .then(|| self.pvp_allowed(a, b, !detrimental))
    }

    /// `Mob::IsBeneficialAllowed(target)`: the target allows it (`GetAllowBeneficial`), or by the owners (a pet counts as
    /// its owner): the same mob, two players by their PVP flags or a duel, two NPCs; never between a player and an
    /// NPC, nor to a client that became an NPC from a client.
    pub(crate) fn beneficial_allowed(&self, src: u16, target: u16) -> bool {
        let Some(t) = self.entity.mob_ref(target) else {
            return false;
        };
        let special38 = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.ai.special[38] != 0);
        if t.allow_beneficial || special38 {
            return true;
        }
        let (a, b) = (
            self.owner_of(src).unwrap_or(src),
            self.owner_of(target).unwrap_or(target),
        );
        // a real player only meets another real player; every other pair is fine
        let player = |i| {
            self.entity
                .clients
                .get(&i)
                .is_some_and(|c| c.become_npc.is_none())
        };
        a == b
            || match (player(a), player(b)) {
                (true, true) => self.pvp_allowed(a, b, true),
                (false, false) => true,
                _ => false,
            }
    }

    /// The PVP loot part of `Client::Death`: on a PVP server (`ServerType` 1) the `PvPreward`
    /// variable sets what a client killer may take from the corpse (1 one item, 2 anything, 3 the
    /// `PvPitem` item) and the killer's group may loot it; the killer must be a client itself.
    pub(crate) fn pvp_corpse_rules(&self, corpse: &mut crate::death::Corpse, killer: u16) {
        let Some(k) = self.entity.clients.get(&killer) else {
            return;
        };
        let var = |n: &str| self.vars.get(n).map_or("", String::as_str);
        if var("servertype") != "1" {
            return;
        }
        let num = |s: &str| s.trim().parse::<i32>().unwrap_or(0);
        corpse.loot.player_kill_item = match num(var("pvpreward")) {
            3 => {
                let id = num(var("pvpitem"));
                if id > 0 && self.get_item(id as u32).is_some() {
                    id
                } else {
                    0
                }
            }
            2 => -1,
            1 => 1,
            _ => 0,
        };
        let name = String::from_utf8_lossy(&k.name).to_string();
        if let Some(g) = self.groups.get_group_by_client_name(&name) {
            for (i, m) in g.members.iter().enumerate() {
                if let Some(c) = self
                    .entity
                    .by_name(m.name.as_bytes())
                    .and_then(|id| self.entity.clients.get(&id))
                {
                    corpse.loot.allow_player_loot(i, c.character_id);
                }
            }
        }
    }

    /// `EntityList::DuelMessage(winner, loser, flee)`: the quest events (when the winner did not
    /// out-level the loser by much) and the notice to every other player.
    pub(crate) fn duel_message(&mut self, winner: u16, loser: u16, flee: bool) {
        let (Some(w), Some(l)) = (
            self.entity.clients.get(&winner),
            self.entity.clients.get(&loser),
        ) else {
            return;
        };
        let (wname, lname) = (w.name.clone(), l.name.clone());
        let con = self
            .rules
            .f()
            .level_con(&self.rules.formula, w.level, l.level);
        if con > 2 {
            let other = |id: u16| Some(crate::quest::EntRef::client(u32::from(id)));
            let ln = eq_db_repos::latin1_decode(&lname);
            let wn = eq_db_repos::latin1_decode(&wname);
            self.quest_event_player_with(
                crate::quest::Event::DuelWin,
                winner,
                &ln,
                None,
                other(loser),
            );
            self.quest_event_player_with(
                crate::quest::Event::DuelLose,
                loser,
                &wn,
                None,
                other(winner),
            );
        }
        for (id, c) in self.entity.clients.iter_mut() {
            if *id != winner && *id != loser {
                if flee {
                    c.message_string_args(chat_color::YELLOW, DUEL_FLED, &[&wname, &lname, &lname]);
                } else {
                    c.message_string_args(chat_color::YELLOW, DUEL_FINISHED, &[&wname, &lname]);
                }
            }
        }
    }

    /// The duel part of `Client::Death`: true when the player lost a duel to the opponent.
    pub(crate) fn duel_death(&mut self, victim: u16, killer: u16) -> bool {
        let dueling = |s: &Self, id: u16| s.entity.clients.get(&id).is_some_and(|c| c.dueling);
        if !self.entity.clients.contains_key(&killer) {
            return false;
        }
        if !(dueling(self, victim) || dueling(self, killer)) {
            return false;
        }
        if let Some(c) = self.entity.clients.get_mut(&victim) {
            c.dueling = false;
            c.duel_target = 0;
        }
        // its own killer wins nothing
        if killer == victim {
            return false;
        }
        let won = self
            .entity
            .clients
            .get(&killer)
            .is_some_and(|k| k.dueling && k.duel_target == victim);
        if won {
            if let Some(k) = self.entity.clients.get_mut(&killer) {
                k.dueling = false;
                k.duel_target = 0;
            }
            self.duel_message(killer, victim, false);
        }
        won
    }

    /// `Client::~Client`: the opponent of a duelist who leaves wins; everybody else is told.
    pub(crate) fn duel_client_gone(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if !c.dueling || c.duel_target == 0 {
            return;
        }
        let other = c.duel_target;
        if let Some(o) = self.entity.clients.get_mut(&other) {
            o.dueling = false;
            o.duel_target = 0;
            self.duel_message(other, id, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest::{dead_db, server, test_zone_row};
    use eq_rof2::ops::*;

    fn world() -> (Server, [u16; 3]) {
        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        let mut ids = [0; 3];
        for (i, id) in ids.iter_mut().enumerate() {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = format!("Player{i}").into_bytes();
            c.character_id = 100 + i as u32;
            c.level = 10;
            c.current_hp = 100;
            c.max_hp = 100;
            c.pp.binds[0].zone_id = 2;
            *id = s.entity.add_client(c);
        }
        (s, ids)
    }

    /// `EntityList::SendZonePVPUpdates`: a client zoning in is told which players already in the zone are PVP.
    /// Before, nothing told it.
    #[test]
    fn zoning_in_tells_the_zone_who_is_pvp() {
        let (mut s, [a, b, c]) = world();
        s.cl(a).unwrap().pp.pvp = 1;
        s.cl(b).unwrap().temp_pvp = true;
        s.send_zone_pvp_updates();
        // one OP_SpawnAppearance per PVP player reaches everyone, the third included
        assert_eq!(count(&mut s, c, OP_SpawnAppearance), 2);
        assert_eq!(count(&mut s, a, OP_SpawnAppearance), 2);
    }

    fn count(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    /// The client's id now (a player who leaves a corpse gets a fresh one).
    fn by_name(s: &Server, name: &str) -> u16 {
        *s.entity
            .clients
            .iter()
            .find(|(_, c)| c.name == name.as_bytes())
            .unwrap()
            .0
    }

    fn le(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn start_duel(s: &mut Server, a: u16, b: u16) {
        s.handle_request_duel(a, &le(&[u32::from(b), u32::from(a)]));
        s.handle_duel_accept(b, &le(&[u32::from(a), u32::from(b)]));
    }

    fn hit(d: i64, skill: usize) -> DamageHitInfo {
        DamageHitInfo {
            damage_done: d,
            skill,
            ..Default::default()
        }
    }

    /// A duel to the end: strangers cannot hit each other, duelists can (for 67%), the killing
    /// blow ends it for both, the loser's corpse is a duel corpse and a bystander is told.
    /// `EntityList::ClearWaterAggro`: only an underwater-only NPC lets go of a client leaving the water.
    #[test]
    fn leaving_water_clears_only_underwater_aggro() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.hate.add(client, 100, 0);
        n.combat.target = Some(client);
        s.clear_water_aggro(client);
        assert!(
            s.entity.npcs[&npc].combat.hate.contains(client),
            "a land NPC keeps its hate"
        );
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        let mut t = (*n.npc_type).clone();
        t.underwater = true;
        n.npc_type = std::sync::Arc::new(t);
        n.combat.add_feign_memory(client);
        s.clear_water_aggro(client);
        let n = &s.entity.npcs[&npc];
        assert!(!n.combat.hate.contains(client));
        assert!(n.combat.feign_memory.is_empty());
        assert_eq!(n.combat.target, None);
    }

    /// `SpellOnTarget`: a group only spell (good_effect 2) takes hold on a member of the caster's group or on the
    /// caster, not on a stranger. Before, it held on anybody.
    #[tokio::test]
    async fn a_group_only_spell_does_not_hold_on_a_stranger() {
        let (mut s, [a, b, _]) = world();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut heal = crate::spell_effects::tests::spell(355, 0, 40, 0, false);
        heal.formula.good_effect = 2;
        s.spells.insert_for_test(heal.clone());
        let mob = s.spell_mob(a).unwrap();
        let hp = |s: &Server, id| s.entity.clients[&id].current_hp;
        s.entity.clients.get_mut(&b).unwrap().current_hp = 10;
        s.land_spell(a, b, &mob, &heal).await;
        assert_eq!(hp(&s, b), 10, "a stranger");
        s.land_spell(a, a, &mob, &heal).await;
    }

    /// `SpellOnTarget` / `DoCastingChecksOnTarget` (`pcnpc_only_flag`): a spell for players only does not take hold
    /// on an NPC, one for NPCs only not on a player. Before, either held on anybody it was cast at.
    #[tokio::test]
    async fn a_spell_for_players_or_for_npcs_only_keeps_to_them() {
        let (mut s, [a, b, _]) = world();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut heal = crate::spell_effects::tests::spell(356, 0, 40, 0, false);
        heal.pcnpc_only = 2;
        s.spells.insert_for_test(heal.clone());
        let mob = s.spell_mob(a).unwrap();
        s.entity.clients.get_mut(&b).unwrap().current_hp = 10;
        s.land_spell(a, b, &mob, &heal).await;
        assert_eq!(
            s.entity.clients[&b].current_hp, 10,
            "an NPC only spell on a player"
        );
        assert_eq!(
            s.pcnpc_refusal(b, &heal),
            Some("This spell only works on NPCs.")
        );
        heal.pcnpc_only = 1;
        assert_eq!(s.pcnpc_refusal(b, &heal), None);
        heal.formula.target_type = 33;
        heal.pcnpc_only = 2;
        assert_eq!(
            s.pcnpc_refusal(b, &heal),
            None,
            "the hate list types skip it"
        );
    }

    /// `Mob::IsAttackAllowed` (`_BECOMENPC`): a client a GM turned into an NPC can be fought by a client of at most
    /// its level cap with no PVP flag, by none above it. Before, two clients without PVP or a duel never could.
    #[test]
    fn a_become_npc_client_can_be_fought_up_to_its_level_cap() {
        let (mut s, [a, b, _]) = world();
        assert!(!s.attack_allowed(a, b));
        let level = s.entity.clients[&a].level;
        s.entity.clients.get_mut(&b).unwrap().become_npc = Some(i32::from(level));
        assert!(s.attack_allowed(a, b) && s.attack_allowed(b, a));
        s.entity.clients.get_mut(&b).unwrap().become_npc = Some(i32::from(level) - 1);
        assert!(!s.attack_allowed(a, b) && !s.attack_allowed(b, a));
    }

    #[tokio::test]
    async fn a_duel_runs_to_the_end() {
        let (mut s, [a, b, bystander]) = world();
        assert!(!s.attack_allowed(a, b));
        start_duel(&mut s, a, b);
        assert!(s.attack_allowed(a, b) && s.attack_allowed(b, a));
        assert!(!s.attack_allowed(a, bystander));
        // PvP damage: 67% of 30 is 20 (archery 80% is 24, a pet's half is checked below)
        s.apply_melee_damage(a, b, &hit(30, 0)).await;
        assert_eq!(s.entity.clients[&b].combat_hp(), 80);
        s.apply_melee_damage(a, b, &hit(30, 7)).await;
        assert_eq!(s.entity.clients[&b].combat_hp(), 56);
        s.apply_melee_damage(a, b, &hit(1, 0)).await;
        assert_eq!(s.entity.clients[&b].combat_hp(), 55, "never below 1");
        // the killing blow
        s.apply_melee_damage(a, b, &hit(500, 0)).await;
        let b = by_name(&s, "Player1");
        assert!(s.entity.clients[&b].combat.dead);
        for id in [a, b] {
            let c = &s.entity.clients[&id];
            assert!(!c.dueling && c.duel_target == 0);
        }
        assert!(!s.attack_allowed(a, b));
        assert_eq!(
            count(&mut s, bystander, OP_FormattedMessage),
            1,
            "DUEL_FINISHED"
        );
        assert_eq!(count(&mut s, a, OP_FormattedMessage), 0);
        // no experience was lost and a duel corpse was left
        assert!(s.entity.corpses.values().any(|c| {
            c.player
                .as_ref()
                .is_some_and(|p| p.killed_by == crate::player_corpse::killed_by::DUEL)
        }));
    }

    fn pet_of(s: &mut Server, owner: u16) -> u16 {
        let mut n = crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType {
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        );
        n.current_hp = 100;
        n.max_hp = 100;
        n.pet = Some(crate::pets::PetState::new(
            owner,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        s.add_npc(n)
    }

    /// `NPC::Attack`: the swing of a player's pet at a client is halved once `DoAttack` is done, at least 1: a miss, a block, a parry
    /// or a riposte (0 to -4) become 1 damage too, an upstream quirk (attack.cpp:2383-2389); the invulnerable hit, a target that is no
    /// client and a pet of an NPC are left alone. A pet's other damage (`pvp_damage`) is not touched.
    #[test]
    fn a_pets_swing_at_a_client_is_halved_whatever_it_was() {
        use eq_formulas::combat::DMG_INVULNERABLE;
        let (mut s, [a, b, _]) = world();
        let pet = pet_of(&mut s, a);
        for (before, after) in [
            (9, 4),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-3, 1),
            (-4, 1),
            (DMG_INVULNERABLE, DMG_INVULNERABLE),
        ] {
            assert_eq!(s.pet_swing_pvp_damage(pet, b, before), after, "{before}");
        }
        assert_eq!(
            s.pvp_damage(pet, b, &hit(30, 0)),
            None,
            "a pet's kick is not halved"
        );
        // an NPC target, a plain NPC and the pet of an NPC
        let npc_target = pet_of(&mut s, b);
        assert_eq!(s.pet_swing_pvp_damage(pet, npc_target, 9), 9);
        let npc_pet = pet_of(&mut s, npc_target);
        assert_eq!(s.pet_swing_pvp_damage(npc_pet, b, 9), 9);
    }

    /// A client killed by a player's pet leaves a corpse that an NPC killed (`killed_by` = Killed_NPC, attack.cpp:1927-1957); one
    /// killed by the player itself leaves a PVP corpse.
    #[tokio::test]
    async fn a_client_killed_by_a_players_pet_is_an_npc_kill() {
        for (by_pet, want) in [
            (true, crate::player_corpse::killed_by::NPC),
            (false, crate::player_corpse::killed_by::PVP),
        ] {
            let (mut s, [a, b, _]) = world();
            let pet = pet_of(&mut s, a);
            let killer = if by_pet { pet } else { a };
            s.apply_melee_damage(killer, b, &hit(500, 0)).await;
            assert!(
                s.entity
                    .corpses
                    .values()
                    .any(|c| c.player.as_ref().is_some_and(|p| p.killed_by == want)),
                "by pet {by_pet}"
            );
        }
    }

    /// A client killed by a bot, or by a bot's pet, loses no experience, as one killed by a client or a player's pet
    /// (attack.cpp:2008-2013); one killed by any other NPC does.
    #[tokio::test]
    async fn a_client_killed_by_a_bot_or_its_pet_loses_no_experience() {
        use crate::bot::spawn::bot_from_data;
        for (killer, loses) in ["npc", "bot", "bot_pet", "client_pet"]
            .into_iter()
            .zip([true, false, false, false])
        {
            let (mut s, [a, b, _]) = world();
            s.cl(b).unwrap().level = 20;
            s.cl(b).unwrap().pp.exp = 5_000_000;
            let row = eq_db_repos::tables::bot_data::BotData {
                bot_id: 7,
                owner_id: 42,
                name: "Botty".into(),
                race: 1,
                class_: 1,
                level: 20,
                hp: 500,
                ..Default::default()
            };
            let bot = s.add_bot(bot_from_data(&row, None));
            let id = match killer {
                "npc" => pet_of(&mut s, 0),
                "bot" => bot,
                "bot_pet" => {
                    let p = pet_of(&mut s, bot);
                    let st = s.entity.npcs.get_mut(&p).unwrap().pet.as_mut().unwrap();
                    (st.owner_npc, st.owner_bot) = (true, true);
                    p
                }
                _ => pet_of(&mut s, a),
            };
            if killer == "npc" {
                s.entity.npcs.get_mut(&id).unwrap().pet = None;
            }
            s.apply_melee_damage(id, b, &hit(500, 0)).await;
            // the experience lost is what a resurrection gives back
            let rez = s
                .entity
                .corpses
                .values()
                .find_map(|c| c.player.as_ref().map(|p| p.rezzed_exp))
                .expect("a corpse");
            assert_eq!(rez > 0, loses, "{killer}: {rez}");
        }
    }

    /// Leaving the zone in the middle of a duel hands the win to the opponent.
    #[test]
    fn a_duelist_who_leaves_loses() {
        let (mut s, [a, b, bystander]) = world();
        start_duel(&mut s, a, b);
        let _ = s.remove_entity(b, None);
        let c = &s.entity.clients[&a];
        assert!(!c.dueling && c.duel_target == 0);
        assert_eq!(
            count(&mut s, bystander, OP_FormattedMessage),
            1,
            "DUEL_FLED"
        );
    }

    /// A player killed by a stranger (both flagged) leaves a PVP corpse and ends the victim's duel.
    #[tokio::test]
    async fn a_flagged_player_kill_is_pvp() {
        let (mut s, [a, b, c]) = world();
        for id in [a, b] {
            s.entity.clients.get_mut(&id).unwrap().pp.pvp = 1;
        }
        start_duel(&mut s, b, c);
        s.apply_melee_damage(a, b, &hit(500, 0)).await;
        let b = by_name(&s, "Player1");
        assert!(s.entity.clients[&b].combat.dead);
        assert!(!s.entity.clients[&b].dueling);
        assert!(
            s.entity.clients[&c].dueling,
            "the C++ leaves the opponent dueling"
        );
        assert!(s.entity.corpses.values().any(|c| {
            c.player
                .as_ref()
                .is_some_and(|p| p.killed_by == crate::player_corpse::killed_by::PVP)
        }));
    }

    /// PVP loot by the `PvPreward` rule: none, one item, anything, or the `PvPitem` reward.
    #[tokio::test]
    async fn a_pvp_kill_loot_follows_the_reward_rule() {
        use crate::corpse::LootRequestType as L;
        use crate::item_data::{DbItems, ItemData};
        let cases = [
            (None, L::Forbidden, 0),
            (Some(("0", "")), L::Forbidden, 0),
            (Some(("1", "")), L::AllowedPvpSingle, 1),
            (Some(("2", "")), L::AllowedPvpAll, -1),
            (Some(("3", "9001")), L::AllowedPvpDefined, 9001),
            (Some(("3", "9002")), L::Forbidden, 0),
        ];
        for (rule, want, item) in cases {
            let (mut s, [a, b, _]) = world();
            let mut src = DbItems::default();
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = 9001;
            src.insert(d);
            s.items.source = Box::new(src);
            if let Some((reward, pvp_item)) = rule {
                s.vars.insert("servertype".into(), "1".into());
                s.vars.insert("pvpreward".into(), reward.into());
                s.vars.insert("pvpitem".into(), pvp_item.into());
            }
            for id in [a, b] {
                s.entity.clients.get_mut(&id).unwrap().pp.pvp = 1;
            }
            s.apply_melee_damage(a, b, &hit(500, 0)).await;
            // the corpse took the dead player's old id
            let corpse = &s.entity.corpses[&b];
            assert_eq!(corpse.loot.player_kill_item, item, "{rule:?}");
            s.handle_loot_request(a, &le(&[u32::from(b)])).await;
            assert_eq!(s.entity.corpses[&b].loot.request_type, want, "{rule:?}");
            if want == L::AllowedPvpDefined {
                assert!(
                    count(&mut s, a, OP_ItemPacket) >= 1,
                    "the reward item is sent"
                );
            }
        }
    }

    /// `World:PVPMinLevel`: reaching the level turns the flag on once and tells the player and the zone.
    #[test]
    fn reaching_the_pvp_level_flags_the_player() {
        let (mut s, [a, b, _]) = world();
        s.rules.set("World:PVPMinLevel", "12");
        let (data, rules) = (s.combat_data.clone(), &s.rules);
        let c = s.entity.clients.get_mut(&a).unwrap();
        c.set_level(11, false, |l| u32::from(l) * 1000, &data, rules);
        assert_eq!(c.pp.pvp, 0, "below the level");
        c.set_level(12, false, |l| u32::from(l) * 1000, &data, rules);
        assert_eq!((c.pp.pvp, c.pvp_announce), (1, true));
        s.send_pvp_announcements();
        assert!(!s.entity.clients[&a].pvp_announce);
        assert_eq!(count(&mut s, a, OP_SpawnAppearance), 1);
        assert_eq!(
            count(&mut s, b, OP_SpawnAppearance),
            1,
            "the zone is told too"
        );
    }

    /// A player hitting a player in front of a city guard draws the guard; a far guard or the rule off does not.
    #[tokio::test]
    async fn a_guard_joins_against_a_player_who_attacks_a_player() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        use std::sync::Arc;
        let (mut s, [a, b, _]) = world();
        for id in [a, b] {
            s.entity.clients.get_mut(&id).unwrap().pp.pvp = 1;
        }
        for (id, race, x) in [(900u16, 71u16, 10.0f32), (901, 71, 500.0), (902, 1, 10.0)] {
            let t = NpcType {
                race,
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            };
            let mut n = Npc::new(Arc::new(t), 0, [x, 0.0, 0.0, 0.0], None);
            n.id = id;
            n.current_hp = 100;
            s.entity.npcs.insert(id, n.into());
        }
        s.rules
            .set("Character:PVPEnableGuardFactionAssist", "false");
        s.pvp_guard_assist(a, b);
        assert!(!s.entity.npcs[&900].combat.hate.contains(a), "rule off");
        s.rules.set("Character:PVPEnableGuardFactionAssist", "true");
        s.pvp_guard_assist(a, b);
        assert!(s.entity.npcs[&900].combat.hate.contains(a));
        assert!(
            !s.entity.npcs[&901].combat.hate.contains(a),
            "out of 70 units"
        );
        assert!(!s.entity.npcs[&902].combat.hate.contains(a), "not a guard");
        // a monster attacking a player draws nobody
        s.pvp_guard_assist(902, b);
        assert!(!s.entity.npcs[&900].combat.hate.contains(902));
    }

    /// A water map leaf of type PVP (4) makes the player temporarily PVP, and walking out of it ends that.
    #[test]
    fn a_pvp_region_flags_the_player_while_inside() {
        let leaf = |region: i32| {
            let mut b = b"EQEMUWATER".to_vec();
            b.extend(1u32.to_le_bytes()); // version 1: a BSP tree
            b.extend(1u32.to_le_bytes()); // one node, a leaf
            b.extend(1i32.to_le_bytes()); // node number
            for f in [0f32, 0.0, 1.0, 0.0] {
                b.extend(f.to_le_bytes()); // normal, split distance
            }
            b.extend(0i32.to_le_bytes()); // region
            b.extend(region.to_le_bytes()); // special: the region type
            b.extend(0i32.to_le_bytes()); // left
            b.extend(0i32.to_le_bytes()); // right
            eq_map::water::WaterMap::from_bytes(&b).unwrap()
        };
        let (mut s, [a, b, _]) = world();
        let z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        s.zone = Some(z);
        s.zone.as_mut().unwrap().spawns.water = Some(leaf(4));
        s.check_region_type_changes(a);
        assert!(s.entity.clients[&a].get_pvp() && s.entity.clients[&a].pp.pvp == 0);
        // two players in the region may fight; one outside may not hit a flagged one
        s.check_region_type_changes(b);
        assert!(s.attack_allowed(a, b));
        // the region rule off: nobody is flagged by it
        s.rules.set("World:EnablePVPRegions", "false");
        s.entity.clients.get_mut(&a).unwrap().temp_pvp = false;
        s.entity.clients.get_mut(&a).unwrap().last_region = 0;
        s.check_region_type_changes(a);
        assert!(!s.entity.clients[&a].get_pvp());
        // leaving the region (the leaf says normal) ends it
        s.rules.set("World:EnablePVPRegions", "true");
        s.entity.clients.get_mut(&a).unwrap().last_region = 0;
        s.check_region_type_changes(a);
        assert!(s.entity.clients[&a].temp_pvp);
        s.zone.as_mut().unwrap().spawns.water = Some(leaf(0));
        s.check_region_type_changes(a);
        assert!(!s.entity.clients[&a].temp_pvp);
    }
}
