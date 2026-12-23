//! Mounts: zone/horse.cpp (`Horse::BuildHorseType`, `Client::SummonHorse`, `Client::SetHorseId`)
//! and the SE_SummonHorse parts of spell_effects.cpp.
//!
//! A horse spell (spell effect 113) names a row of the `horses` table in its `teleport_zone`
//! column. Casting it spawns a one hit point NPC of that race at the caster, which the client
//! mounts by itself; the buff ending (or the client leaving) removes the NPC again. A mount buff
//! restored at zone-in summons its horse again unless `Character:PreventMountsFromZoning` is on or
//! the zone is indoors; `Character:DismountWater` dismounts a rider that swims. Not ported: the
//! horse being a pet of its rider (it has no owner).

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
        let runspeed = t.runspeed;
        let horse = self.add_npc(Npc::new(t, 0, position, None));
        // the C++ names it after NPC::NPC made the name unique, so this one stays as it is
        let exact = [name.as_slice(), b"`s_Mount00".as_slice()].concat();
        if let Some(n) = self.entity.npcs.get_mut(&horse) {
            n.is_horse = true;
            n.name = exact.clone();
        }
        for ns in &mut self.npcs.spawn_queue {
            if ns.spawn.spawnId == u32::from(horse) {
                crate::pod::strcpy(&mut ns.spawn.name, &exact);
                // Horse::FillSpawnStruct (sent by Mob::CreateHorseSpawnPacket): no owner, the mount's own speed
                ns.spawn.petOwnerId = 0;
                ns.spawn.runspeed = runspeed;
            }
        }
        self.set_horse_id(id, horse);
        self.fade_sit_modifier_buffs(id);
    }

    /// The `SummonHorse` case of the buff reapplication in `Client::CompleteConnect`: a mount buff
    /// fades when `Character:PreventMountsFromZoning` is on or the zone cannot cast outdoors, else the
    /// horse is summoned again.
    pub(crate) async fn restore_mount_buffs(&mut self, id: u16) {
        let mounts: Vec<u16> = self.entity.mob_ref(id).map_or_else(Vec::new, |m| {
            m.buffs
                .slots
                .iter()
                .flatten()
                .map(|b| b.row.spell_id)
                .filter(|&sp| {
                    self.spells
                        .get(sp)
                        .is_some_and(|s| s.formula.effect_id.contains(&SE_SUMMON_HORSE))
                })
                .collect()
        });
        for spell in mounts {
            let outdoors = self.zone.as_ref().is_some_and(|z| z.can_castoutdoor);
            if self.rules.b("Character:PreventMountsFromZoning") || !outdoors {
                self.buff_fade_by_effect(id, SE_SUMMON_HORSE, None);
            } else {
                self.summon_horse(id, spell).await;
            }
        }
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
    pub(crate) fn fade_sit_modifier_buffs(&mut self, id: u16) {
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
        let ns = (s.npcs.spawn_queue.iter())
            .find(|ns| ns.spawn.spawnId == u32::from(h))
            .unwrap()
            .spawn;
        let (speed, owner) = (ns.runspeed, ns.petOwnerId);
        assert_eq!((speed, owner), (2.0, 0));
        // a mount is no target (IsAttackAllowed) and survives a zone depop
        assert!(n.is_horse);
        assert!(!s.attack_allowed(id, h));
        s.entity.npcs.get_mut(&h).unwrap().current_hp = 1;
        s.entity.npcs.get_mut(&h).unwrap().is_horse = false;
        assert!(s.attack_allowed(id, h), "the same NPC without the flag");
        s.entity.npcs.get_mut(&h).unwrap().is_horse = true;
        s.zone_depop(false).await;
        assert!(s.entity.npcs.contains_key(&h) && !s.entity.npcs[&h].p_depop);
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

    /// `Character:PreventMountsFromZoning` and the indoor check: a mount buff restored at zone-in
    /// summons its horse again, or fades.
    #[tokio::test]
    async fn a_mount_buff_comes_back_at_zone_in_unless_the_rule_or_the_zone_forbids_it() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = fixture();
        s.horse_types.insert(2500, Some(horse_type()));
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 2500);
        sp.formula.effect_id = [254; 12];
        sp.formula.effect_id[0] = SE_SUMMON_HORSE;
        s.spells.insert_for_test(sp);
        let put = |s: &mut Server| {
            let m = s.entity.mob_mut(id).unwrap();
            m.buffs.slots.resize_with(1, || None);
            m.buffs.slots[0] = Some(crate::buffs::Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 2500,
                    ticsremaining: 100,
                    ..Default::default()
                },
                caster: 0,
            });
        };
        s.zone.as_mut().unwrap().can_castoutdoor = true;
        put(&mut s);
        s.restore_mount_buffs(id).await;
        assert_ne!(s.entity.clients[&id].horse_id, 0);
        // the rule: the buff fades and nobody rides
        s.set_horse_id(id, 0);
        s.rules.set("Character:PreventMountsFromZoning", "true");
        s.restore_mount_buffs(id).await;
        assert_eq!(s.entity.clients[&id].horse_id, 0);
        assert!(s.entity.mob_ref(id).unwrap().buffs.slots[0].is_none());
        // an indoor zone refuses too
        s.rules.set("Character:PreventMountsFromZoning", "false");
        s.zone.as_mut().unwrap().can_castoutdoor = false;
        put(&mut s);
        s.restore_mount_buffs(id).await;
        assert_eq!(s.entity.clients[&id].horse_id, 0);
    }

    /// `Client::CompleteConnect`: a levitate buff fades at zone-in in a zone that cannot be levitated in, unless the client is a GM.
    #[tokio::test]
    async fn a_levitate_buff_fades_at_zone_in_where_the_zone_forbids_it() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = fixture();
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 2600);
        sp.formula.effect_id = [254; 12];
        sp.formula.effect_id[0] = 57;
        s.spells.insert_for_test(sp);
        let put = |s: &mut Server| {
            let m = s.entity.mob_mut(id).unwrap();
            m.buffs.slots.resize_with(1, || None);
            m.buffs.slots[0] = Some(crate::buffs::Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 2600,
                    ticsremaining: 100,
                    ..Default::default()
                },
                caster: 0,
            });
        };
        let held = |s: &Server| s.entity.mob_ref(id).unwrap().buffs.slots[0].is_some();
        s.zone.as_mut().unwrap().can_levitate = true;
        put(&mut s);
        s.restore_levitate_buffs(id);
        assert!(held(&s), "a zone that allows it keeps the buff");
        s.zone.as_mut().unwrap().can_levitate = false;
        s.entity.clients.get_mut(&id).unwrap().pp.gm = 1;
        s.restore_levitate_buffs(id);
        assert!(held(&s), "a GM keeps it");
        s.entity.clients.get_mut(&id).unwrap().pp.gm = 0;
        s.restore_levitate_buffs(id);
        assert!(!held(&s), "anyone else loses it");
        // what one levitate buff costs the client (the fly-mode packets, the message), then two: the same, the second goes with the first
        let sent = |s: &Server| {
            let ob = &s.entity.clients[&id].outbox;
            (
                ob.iter()
                    .filter(|(op, _)| *op == eq_rof2::ops::OP_SpawnAppearance)
                    .count(),
                ob.iter()
                    .filter(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
                    .count(),
            )
        };
        put(&mut s);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.restore_levitate_buffs(id);
        let one = sent(&s);
        assert_eq!(one.1, 1, "the red line");
        put(&mut s);
        let m = s.entity.mob_mut(id).unwrap();
        m.buffs.slots.resize_with(2, || None);
        m.buffs.slots[1] = m.buffs.slots[0].clone();
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.restore_levitate_buffs(id);
        assert!(
            s.entity
                .mob_ref(id)
                .unwrap()
                .buffs
                .slots
                .iter()
                .all(Option::is_none)
        );
        assert_eq!(sent(&s), one, "two buffs are told as one");
    }

    #[tokio::test]
    async fn an_unknown_horse_spell_does_nothing() {
        let (mut s, id) = fixture();
        s.horse_types.insert(2501, None);
        s.summon_horse(id, 2501).await;
        assert_eq!(s.entity.clients[&id].horse_id, 0);
        assert!(s.entity.npcs.is_empty());
    }

    /// `SE_SummonHorse` (spell_effects.cpp:1778): a feigned player stands up and is feigned no more, then mounts.
    /// Before, they rode on as feigned, which a merchant now refuses.
    #[tokio::test]
    async fn a_mount_spell_ends_feign_death_and_stands_the_rider_up() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = fixture();
        s.horse_types.insert(2500, Some(horse_type()));
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 2500);
        sp.formula.effect_id = [254; 12];
        sp.formula.effect_id[0] = SE_SUMMON_HORSE;
        sp.formula.target_type = 6; // self
        let c = s.entity.clients.get_mut(&id).unwrap();
        (c.combat.feigned, c.combat.appearance) = (true, crate::npc::EA_SITTING);
        s.spell_finished(id, id, &Arc::new(sp)).await;
        let c = &s.entity.clients[&id];
        assert!(!c.combat.feigned && c.combat.appearance == crate::npc::EA_STANDING);
        assert_ne!(c.horse_id, 0);
        assert!(
            c.outbox
                .iter()
                .any(|(op, b)| *op == eq_rof2::ops::OP_SpawnAppearance && b[2..4] == [14, 0]),
            "told to stand"
        );
    }
}
