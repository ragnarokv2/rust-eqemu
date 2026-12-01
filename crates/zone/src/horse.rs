//! Mounts: zone/horse.cpp (`Horse::BuildHorseType`, `Client::SummonHorse`, `Client::SetHorseId`)
//! and the SE_SummonHorse parts of spell_effects.cpp.
//!
//! A horse spell (spell effect 113) names a row of the `horses` table in its `teleport_zone`
//! column. Casting it spawns a one hit point NPC of that race at the caster, which the client
//! mounts by itself; the buff ending (or the client leaving) removes the NPC again. Not ported:
//! `Character:PreventMountsFromZoning` and the indoor check when a mount buff is restored at
//! zone-in, `Character:DismountWater`, and the horse being a pet of its rider (it has no owner).

use std::sync::Arc;

use eq_db_repos::tables::horses::Horses;

use crate::db::ok;
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::worldserver::chat;
use crate::{Server, log};

/// SpellEffect::SummonHorse
pub(crate) const SE_SUMMON_HORSE: i32 = 113;
const ALREADY_ON_A_MOUNT: u32 = 189;

impl Server {
    /// Horse::GetHorseType / BuildHorseType: the NPC type of a horse spell, built once.
    async fn horse_type(&mut self, spell_id: u16) -> Option<Arc<NpcType>> {
        if let Some(t) = self.horse_types.get(&spell_id) {
            return t.clone();
        }
        let filename = self.spells.get(spell_id)?.teleport_zone.clone();
        let w = format!("`filename` = '{}'", eq_db_repos::escape(&filename));
        let db = self.db.clone();
        let rows: Vec<Horses> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Horses>().get_where(&mut c, &w).await
            }
            .await,
            "LoadHorse",
        );
        let t = rows.into_iter().next().map(|e| {
            let mut t = NpcType {
                name: "Unclaimed_Mount".into(),
                special_abilities: "19,1^20,1^24,1".into(),
                current_hp: 1,
                max_hp: 1,
                race: e.race as u16,
                gender: e.gender as u8,
                class_: 1,
                deity: 1,
                level: 1,
                texture: e.texture as u8,
                helmtexture: if e.helmtexture == -1 {
                    e.texture
                } else {
                    e.helmtexture
                } as u8,
                runspeed: e.mountspeed,
                ..Default::default()
            };
            t.combat.strength = 75;
            t.combat.agility = 75;
            t.combat.dexterity = 75;
            t.combat.intelligence = 75;
            Arc::new(t)
        });
        if t.is_none() {
            log!(
                Error,
                "No Database entry for mount: [{filename}], check the horses table."
            );
        }
        self.horse_types.insert(spell_id, t.clone());
        t
    }

    /// Client::SummonHorse
    pub(crate) async fn summon_horse(&mut self, id: u16, spell_id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.horse_id != 0 {
            c.message_string(chat::RED, ALREADY_ON_A_MOUNT);
            return;
        }
        let (position, name) = (c.position, c.name.clone());
        let Some(t) = self.horse_type(spell_id).await else {
            log!(
                Error,
                "[{}] tried to summon an unknown horse, spell_id [{spell_id}].",
                String::from_utf8_lossy(&name)
            );
            return;
        };
        let horse = self.add_npc(Npc::new(t, 0, position, None));
        // the C++ names it after NPC::NPC made the name unique, so this one stays as it is
        let exact = [name.as_slice(), b"`s_Mount00".as_slice()].concat();
        if let Some(n) = self.entity.npcs.get_mut(&horse) {
            n.name = exact.clone();
        }
        for ns in &mut self.npcs.spawn_queue {
            if ns.spawn.spawnId == u32::from(horse) {
                crate::pod::strcpy(&mut ns.spawn.name, &exact);
            }
        }
        self.set_horse_id(id, horse);
        self.fade_sit_modifier_buffs(id);
    }

    /// Client::SetHorseId: the old horse goes away.
    pub(crate) fn set_horse_id(&mut self, id: u16, horse: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.horse_id == horse {
            return;
        }
        let old = std::mem::replace(&mut c.horse_id, horse);
        if old != 0
            && let Some(n) = self.entity.npcs.get_mut(&old)
        {
            // NPC::Depop
            n.p_depop = true;
        }
    }

    /// Mob::BuffFadeBySitModifier: buffs that cannot be kept while riding or sitting fade.
    fn fade_sit_modifier_buffs(&mut self, id: u16) {
        let slots: Vec<usize> = self
            .entity
            .mob_ref(id)
            .map(|m| {
                m.buffs
                    .slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| {
                        let b = b.as_ref()?;
                        self.spells
                            .get(b.row.spell_id)
                            .filter(|s| s.disallow_sit)
                            .map(|_| i)
                    })
                    .collect()
            })
            .unwrap_or_default();
        for slot in slots {
            self.fade_spell_buff(id, slot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};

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
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Rider".to_vec();
        c.position = [5.0, 6.0, 7.0, 8.0];
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn horse_type() -> Arc<NpcType> {
        Arc::new(NpcType {
            race: 216,
            level: 1,
            runspeed: 2.0,
            ..Default::default()
        })
    }

    #[tokio::test]
    async fn summoning_a_horse_spawns_it_at_the_rider_and_a_second_is_refused() {
        let (mut s, id) = fixture();
        s.horse_types.insert(2500, Some(horse_type()));
        s.summon_horse(id, 2500).await;
        let h = s.entity.clients[&id].horse_id;
        assert_ne!(h, 0);
        let n = &s.entity.npcs[&h];
        assert_eq!(n.name, b"Rider`s_Mount00".to_vec());
        assert_eq!(n.position, [5.0, 6.0, 7.0, 8.0]);
        // a second summon: "You are already on a mount."
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.summon_horse(id, 2500).await;
        assert_eq!(s.entity.clients[&id].horse_id, h);
        assert_eq!(s.entity.clients[&id].outbox.len(), 1);
        // dismounting removes the horse
        s.set_horse_id(id, 0);
        assert!(s.entity.npcs[&h].p_depop);
        assert_eq!(s.entity.clients[&id].horse_id, 0);
    }

    #[tokio::test]
    async fn an_unknown_horse_spell_does_nothing() {
        let (mut s, id) = fixture();
        s.horse_types.insert(2501, None);
        s.summon_horse(id, 2501).await;
        assert_eq!(s.entity.clients[&id].horse_id, 0);
        assert!(s.entity.npcs.is_empty());
    }
}
