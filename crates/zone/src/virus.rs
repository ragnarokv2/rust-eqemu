//! Virus buffs (`Mob::VirusEffectProcess`, `Mob::SpreadVirusEffect`, `EntityList::GetTargetsForVirusEffect`): a spell
//! whose `viral_targets` (the shortest spread time, seconds), `viral_timer` (the longest) and `viral_range` (the
//! radius) are all set spreads from whoever carries it, at a random time between the two, to the mobs in range
//! that do not have it yet, cast by the original caster with the time the carrier's buff has left. No line of
//! sight, no target limit; nothing spreads in a zone whose buff timers are suspended.

use crate::Server;
use crate::spell_data::SpellData;

/// `IsVirusSpell`
pub(crate) fn is_virus(s: &SpellData) -> bool {
    let e = &s.extra.ints;
    e.viral_targets != 0 && e.viral_timer != 0 && e.viral_range != 0
}

/// Who spreads to whom: a client, an NPC, a pet (or swarm pet) of an NPC, a pet of a player.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Client,
    Npc,
    NpcPet,
    PcPet,
}

impl Server {
    fn spread_time(&mut self, s: &SpellData) -> i32 {
        let e = &s.extra.ints;
        self.zone.as_mut().map_or(e.viral_targets, |z| {
            z.spawns.random.int(e.viral_targets, e.viral_timer)
        })
    }

    /// A virus buff landed in `slot` of `target` (`Mob::SpellEffect`): its first spread time.
    pub(crate) fn start_virus(&mut self, target: u16, slot: usize, s: &SpellData) {
        if !is_virus(s) {
            return;
        }
        let t = self.spread_time(s);
        if let Some(b) = self.buffs_mut(target) {
            b.virus.retain(|v| v.0 != slot);
            b.virus.push((slot, s.id, t));
        }
    }

    fn virus_kind(&self, id: u16) -> Option<Kind> {
        if self.entity.clients.contains_key(&id) {
            return Some(Kind::Client);
        }
        let n = self.entity.npcs.get(&id)?;
        if n.aura.is_some() {
            return None;
        }
        // a bot is `!IsNPC()`: the player side, like a client (entity.cpp:5646-5683)
        if n.bot.is_some() {
            return Some(Kind::Client);
        }
        let owner_npc = match (&n.pet, &n.swarm) {
            // IsPetOwnerNPC: a bot owner is no NPC
            (Some(p), _) => Some(p.owner_npc && !p.owner_bot),
            (None, Some(sw)) => Some(
                self.entity
                    .npcs
                    .get(&sw.owner)
                    .is_some_and(|o| o.bot.is_none()),
            ),
            _ => None,
        };
        Some(match owner_npc {
            None => Kind::Npc,
            Some(true) => Kind::NpcPet,
            Some(false) => Kind::PcPet,
        })
    }

    /// `EntityList::GetTargetsForVirusEffect`: the mobs within `range` of `spreader` that `spell` of `caster`
    /// may spread to: never what the caster could not attack (a detrimental virus) or could attack (a beneficial
    /// one of a caster that is not an NPC), and each kind of spreader only to its own side.
    fn virus_targets(&self, spreader: u16, caster: u16, spell: &SpellData) -> Vec<u16> {
        let (Some(from), Some(pos)) = (self.virus_kind(spreader), self.mob_pos(spreader)) else {
            return vec![];
        };
        let range = spell.extra.ints.viral_range as f32;
        let detrimental = !spell.is_beneficial();
        let caster_npc = self.entity.npcs.contains_key(&caster);
        let ids: Vec<u16> = self
            .entity
            .clients
            .keys()
            .chain(self.entity.npcs.keys())
            .copied()
            .collect();
        let mut out = vec![];
        for id in ids {
            let Some(to) = self.virus_kind(id).filter(|_| id != spreader) else {
                continue;
            };
            let player = to == Kind::Client;
            if (spell.pcnpc_only == 1 && !player) || (spell.pcnpc_only == 2 && player) {
                continue;
            }
            let Some(p) = self.mob_pos(id) else {
                continue;
            };
            let d2: f32 = (0..3).map(|k| (p[k] - pos[k]).powi(2)).sum();
            if d2.sqrt() > range {
                continue;
            }
            let attackable = self.attack_allowed(caster, id);
            if (detrimental && !attackable) || (!detrimental && !caster_npc && attackable) {
                continue;
            }
            let ok = match from {
                Kind::Npc => matches!(to, Kind::Npc | Kind::NpcPet),
                Kind::NpcPet => to != Kind::Client,
                Kind::Client | Kind::PcPet => matches!(to, Kind::Client | Kind::PcPet),
            };
            if ok {
                out.push(id);
            }
        }
        out
    }

    /// `Mob::VirusEffectProcess` for every mob that carries a virus, each second (`viral_timer`).
    pub(crate) async fn process_viruses(&mut self) {
        let suspended = self
            .zone
            .as_ref()
            .is_some_and(|z| z.newzone_data.suspend_buffs != 0);
        let mut due = vec![];
        for m in self.entity.clients.values_mut().map(|c| &mut c.mob).chain(
            self.entity
                .npcs
                .values_mut()
                .filter(|n| !n.asleep)
                .map(|n| &mut n.mob),
        ) {
            if !m.buffs.virus.is_empty() && m.buffs.viral.check() {
                if suspended {
                    m.buffs.virus.clear();
                } else {
                    due.push(m.id);
                }
            }
        }
        for id in due {
            let Some(m) = self.entity.mob_ref(id) else {
                continue;
            };
            // the buffs still up, each with its caster and the tics it has left
            let up: Vec<(usize, u16, i32, u16, i32)> = m
                .buffs
                .virus
                .iter()
                .filter_map(|&(slot, spell, t)| {
                    let b = m.buffs.slots.get(slot)?.as_ref()?;
                    (b.row.spell_id == spell).then_some((
                        slot,
                        spell,
                        t,
                        b.caster,
                        b.row.ticsremaining,
                    ))
                })
                .collect();
            let mut keep = vec![];
            let mut spread = vec![];
            for (slot, spell, mut t, caster, tics) in up {
                if t > 0 {
                    t -= 1;
                }
                if t <= 0 {
                    let Some(s) = self.spells.get(spell).cloned() else {
                        continue;
                    };
                    t = self.spread_time(&s);
                    spread.push((s, caster, tics));
                }
                keep.push((slot, spell, t));
            }
            if let Some(b) = self.buffs_mut(id) {
                b.virus = keep;
            }
            for (s, caster, tics) in spread {
                self.spread_virus(id, &s, caster, tics).await;
            }
        }
    }

    /// `Mob::SpreadVirusEffect`: the original caster lands the virus on each target that lacks it, with the
    /// spreader's time left, which a client target's buff window shows.
    async fn spread_virus(&mut self, spreader: u16, s: &SpellData, caster: u16, tics: i32) {
        if tics == 0 || self.entity.mob_ref(caster).is_none() {
            return;
        }
        for t in self.virus_targets(spreader, caster, s) {
            let has = |srv: &Server| {
                srv.entity.mob_ref(t).is_some_and(|m| {
                    m.buffs
                        .slots
                        .iter()
                        .flatten()
                        .any(|b| b.row.spell_id == s.id)
                })
            };
            if has(self) {
                continue;
            }
            self.spell_on_target(caster, t, s.id).await;
            let slot = self.buffs_mut(t).and_then(|b| {
                b.slots.iter_mut().enumerate().find_map(|(i, b)| {
                    b.as_mut().filter(|b| b.row.spell_id == s.id).map(|b| {
                        b.row.ticsremaining = tics;
                        i
                    })
                })
            });
            // the client's buff window shows the spreader's time left (the C++ passes it to SpellOnTarget)
            if let Some(slot) = slot
                && self.entity.clients.contains_key(&t)
            {
                self.send_buff_num_hit_packet(t, slot);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::spell_effects::tests::{spell, zone_fixture};
    use std::sync::Arc;

    /// `EntityList::GetTargetsForVirusEffect` (entity.cpp:5646): a bot is `!IsNPC()`, so it spreads like a player
    /// (to everything that is no NPC), not like an NPC.
    #[test]
    fn a_bot_is_on_the_players_side_of_a_virus() {
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _caster, npc) = zone_fixture();
        let row = BotData {
            bot_id: 1,
            owner_id: 42,
            name: "Bota".into(),
            race: 1,
            class_: 1,
            level: 20,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        assert!(matches!(s.virus_kind(bot), Some(super::Kind::Client)));
        assert!(matches!(s.virus_kind(npc), Some(super::Kind::Npc)));
    }

    /// A detrimental virus on an NPC spreads after its spread time to another NPC in range (with the time the
    /// carrier's buff has left), not to one out of range, and the client caster is not a target for it.
    #[tokio::test]
    async fn a_virus_spreads_to_the_npcs_in_range() {
        let (mut s, caster, npc) = zone_fixture();
        let add = |s: &mut crate::Server, x: f32| {
            let t = NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            };
            s.add_npc(Npc::new(Arc::new(t), 0, [x, 1.0, 1.0, 0.0], None))
        };
        let near = add(&mut s, 20.0);
        let far = add(&mut s, 200.0);
        let mut sp = spell(350, 0, -1, 10, true);
        sp.formula.no_resist = 1;
        let e = &mut sp.extra.ints;
        (e.viral_targets, e.viral_timer, e.viral_range) = (1, 1, 50);
        assert!(super::is_virus(&sp));
        s.spells.insert_for_test(sp.clone());
        s.entity.clients.get_mut(&caster).unwrap().position = [1.0, 1.0, 1.0, 0.0];
        let m = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &m, &sp).await;
        assert_eq!(s.entity.npcs[&npc].buffs.virus.len(), 1);
        let tics = |s: &crate::Server, id: u16| {
            s.entity.mob_ref(id).and_then(|m| {
                m.buffs
                    .slots
                    .iter()
                    .flatten()
                    .find(|b| b.row.spell_id == 350)
                    .map(|b| b.row.ticsremaining)
            })
        };
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .buffs
            .slots
            .iter_mut()
            .flatten()
            .for_each(|b| b.row.ticsremaining = 4);
        crate::timer::set_for_test(1001);
        s.process_viruses().await;
        assert_eq!(tics(&s, near), Some(4));
        assert_eq!(tics(&s, far), None);
        assert_eq!(tics(&s, caster), None);
    }

    /// A beneficial virus on a player spreads to a player near it, whose buff window shows the time left of
    /// the spreader's buff (`SpellOnTarget(.., duration)` in the C++).
    #[tokio::test]
    async fn a_spread_virus_shows_the_time_left_on_the_new_players_buffs() {
        let (mut s, a, _npc) = zone_fixture();
        let mut c = crate::client::Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.name = b"Bee".to_vec();
        c.level = 10;
        c.position = [5.0, 1.0, 1.0, 0.0];
        let b = s.entity.add_client(c);
        s.entity.clients.get_mut(&a).unwrap().position = [1.0, 1.0, 1.0, 0.0];
        let mut sp = spell(351, 0, -1, 10, false);
        sp.formula.good_effect = 1;
        sp.formula.target_type = 6; // self
        let e = &mut sp.extra.ints;
        (e.viral_targets, e.viral_timer, e.viral_range) = (1, 1, 50);
        s.spells.insert_for_test(sp.clone());
        let m = s.spell_mob(a).unwrap();
        s.land_spell(a, a, &m, &sp).await;
        s.entity
            .clients
            .get_mut(&a)
            .unwrap()
            .buffs
            .slots
            .iter_mut()
            .flatten()
            .for_each(|x| x.row.ticsremaining = 4);
        assert_eq!(
            s.entity.clients[&a].buffs.virus.len(),
            1,
            "the virus is on the first player"
        );
        s.entity.clients.get_mut(&b).unwrap().outbox.clear();
        crate::timer::set_for_test(2001);
        s.process_viruses().await;
        let shown: Vec<i32> = s.entity.clients[&b]
            .outbox
            .iter()
            .filter(|(o, p)| *o == eq_rof2::ops::OP_BuffCreate && p.len() > 20)
            .map(|(_, p)| {
                // BuffIcon_Struct header, then the one entry: buff_slot, spell_id, tics_remaining
                let h = std::mem::size_of::<eq_rof2::structs::emu::BuffIcon_Struct>();
                i32::from_le_bytes(p[h + 8..h + 12].try_into().unwrap())
            })
            .collect();
        assert_eq!(shown.last(), Some(&4), "{shown:?}");
    }
}
