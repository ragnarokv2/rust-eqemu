//! SE_Doppelganger 300 (`Client::Doppelganger`), SE_WakeTheDead 299 and SE_ArmyOfTheDead 306
//! (`EntityList::TryWakeTheDead`, `Mob::WakeTheDead`).
//! Kept C++ quirks: the animated corpse is made from the closest corpse of ANY kind within 250 units (a
//! player's too) and the corpse is not consumed; a doppelganger keeps the target's hate list entry plus 100.
//! Not ported: the stamina, charisma and heroic stats of the doppelganger (an NPC type has no such column), the
//! `Spells:` pet focus durations (upstream has none for these either). The doppelganger's armor tint is copied.

use crate::Server;
use crate::npc_types::NpcType;
use crate::spell_data::SpellData;

pub(crate) const SE_WAKE_THE_DEAD: i32 = 299;
pub(crate) const SE_DOPPELGANGER: i32 = 300;
pub(crate) const SE_ARMY_OF_THE_DEAD: i32 = 306;
const WAKE_THE_DEAD_NPCTYPEID: u32 = 500;
const MAX_SWARM_PETS: i32 = 12;
const SWARM_PET_LOCATIONS: [[f32; 2]; 12] = [
    [5.0, 5.0],
    [-5.0, 5.0],
    [5.0, -5.0],
    [-5.0, -5.0],
    [10.0, 10.0],
    [-10.0, 10.0],
    [10.0, -10.0],
    [-10.0, -10.0],
    [8.0, 8.0],
    [-8.0, 8.0],
    [8.0, -8.0],
    [-8.0, -8.0],
];

mod class {
    pub const WARRIOR: u8 = 1;
    pub const CLERIC: u8 = 2;
    pub const PALADIN: u8 = 3;
    pub const RANGER: u8 = 4;
    pub const SHADOW_KNIGHT: u8 = 5;
    pub const DRUID: u8 = 6;
    pub const MONK: u8 = 7;
    pub const BARD: u8 = 8;
    pub const ROGUE: u8 = 9;
    pub const SHAMAN: u8 = 10;
    pub const NECROMANCER: u8 = 11;
    pub const WIZARD: u8 = 12;
    pub const MAGICIAN: u8 = 13;
    pub const ENCHANTER: u8 = 14;
    pub const BEASTLORD: u8 = 15;
    pub const BERSERKER: u8 = 16;
}

/// The class table of `Mob::WakeTheDead`: spell list, special abilities and the hit point / damage factors.
pub(crate) fn wake_the_dead_class(t: &mut NpcType, class: u8) {
    let (spells, special, hp, dmg) = match class {
        class::CLERIC => (Some(1), "", 100, 100),
        class::WIZARD => (Some(2), "", 100, 100),
        class::NECROMANCER => (Some(3), "", 100, 100),
        class::MAGICIAN => (Some(4), "", 100, 100),
        class::ENCHANTER => (Some(5), "", 100, 100),
        class::SHAMAN => (Some(6), "", 100, 100),
        class::DRUID => (Some(7), "", 100, 100),
        class::PALADIN => (Some(8), "6,1", 150, 100),
        class::SHADOW_KNIGHT => (Some(9), "6,1", 150, 100),
        class::RANGER => (Some(10), "7,1", 135, 100),
        class::BARD => (Some(11), "6,1", 110, 100),
        class::BEASTLORD => (Some(12), "7,1", 110, 100),
        class::ROGUE => (None, "7,1", 110, 150),
        class::MONK => (None, "7,1", 135, 150),
        class::WARRIOR | class::BERSERKER => (None, "7,1", 175, 150),
        _ => (Some(0), "", 100, 100),
    };
    // a rogue, monk or warrior keeps the spell list of the template
    if let Some(spells) = spells {
        t.npc_spells_id = spells;
    }
    if !special.is_empty() {
        t.special_abilities = special.to_string();
    }
    t.current_hp = t.current_hp * hp / 100;
    t.max_hp = t.max_hp * hp / 100;
    t.combat.max_damage = (u64::from(t.combat.max_damage) * dmg / 100) as u32;
}

impl Server {
    /// `Client::Doppelganger(spell, target, name, count, duration)`: copies of the caster, sent after `target`.
    pub(crate) async fn doppelganger(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        name: String,
        count: i32,
        duration: i32,
    ) {
        if caster == target || !self.entity.clients.contains_key(&caster) {
            return;
        }
        let Some(record) = self.powered_pet_entry(&spell.teleport_zone, 0).await else {
            crate::log!(
                Error,
                "Unknown doppelganger spell id: {}, check pets table",
                spell.id
            );
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message(
                    13,
                    &format!("Unable to find data for pet {}", spell.teleport_zone),
                );
            }
            return;
        };
        let Some(mut t) = self.load_swarm_type(record.npcID as u32, caster).await else {
            return;
        };
        let Some(c) = self.entity.clients.get(&caster) else {
            return;
        };
        let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
        let f = self.rules.f();
        let r = &self.rules.formula;
        t.name = name;
        t.level = c.level;
        t.race = c.race;
        t.gender = c.gender;
        t.size = c.mob.size;
        let k = &mut t.combat;
        k.ac = m.ac;
        k.strength = f.calc_str(&m, r);
        k.dexterity = f.calc_dex(&m, r);
        k.agility = f.calc_agi(&m, r);
        k.resists = [
            f.calc_resist(&m, eq_formulas::stats::ResistKind::Magic),
            f.calc_resist(&m, eq_formulas::stats::ResistKind::Fire),
            f.calc_resist(&m, eq_formulas::stats::ResistKind::Cold),
            f.calc_resist(&m, eq_formulas::stats::ResistKind::Poison),
            f.calc_resist(&m, eq_formulas::stats::ResistKind::Disease),
            f.calc_resist(&m, eq_formulas::stats::ResistKind::Corruption),
            k.resists[6],
        ];
        // looks
        let s = c.fill_spawn_struct(false).spawn;
        t.texture = s.equipment.Slot[1].Material as u8;
        t.helmtexture = s.equipment.Slot[0].Material as u8;
        t.haircolor = s.haircolor;
        t.beardcolor = s.beardcolor;
        t.eyecolor1 = s.eyecolor1;
        t.eyecolor2 = s.eyecolor2;
        t.hairstyle = s.hairstyle;
        t.luclinface = s.face;
        t.beard = s.beard;
        t.drakkin_heritage = s.drakkin_heritage;
        t.drakkin_tattoo = s.drakkin_tattoo;
        t.drakkin_details = s.drakkin_details;
        t.d_melee_texture1 = s.equipment.Slot[7].Material;
        t.d_melee_texture2 = s.equipment.Slot[8].Material;
        for i in 0..9 {
            t.armor_tint[i] = s.equipment_tint.Slot[i].Color;
        }
        t.loottable_id = 0;
        let from = c.position;
        let secs = duration.max(0) as u32;
        self.summon_doppelgangers(&t, from, caster, target, secs, count)
            .await;
    }

    /// What `who` has on the hate list of `npc` as (hate, damage): `HateList::entries` is (id, damage, hate).
    pub(crate) fn hate_entry_of(&self, npc: u16, who: u16) -> (i64, i64) {
        self.entity
            .npcs
            .get(&npc)
            .and_then(|n| n.combat.hate.entries().find(|e| e.0 == who))
            .map_or((0, 0), |e| (e.2, e.1))
    }

    /// The pets of `Client::Doppelganger` (client.cpp:7267-7275): each takes the target on (the swarm pet's first mark, before it is
    /// spawned), and the target takes it on a little above what the caster has, as `AddToHateList` does (the initial bonus, tunnel
    /// vision, damage at most its hit points, the caster joining with no hate, the target's pets told).
    async fn summon_doppelgangers(
        &mut self,
        t: &NpcType,
        from: [f32; 4],
        caster: u16,
        target: u16,
        secs: u32,
        count: i32,
    ) {
        let (hate, damage) = self.hate_entry_of(target, caster);
        let mut summon = count.min(MAX_SWARM_PETS);
        while summon > 0 {
            let [dx, dy] = SWARM_PET_LOCATIONS[(summon - 1) as usize];
            let pos = [from[0] + dx, from[1] + dy, from[2], from[3]];
            let mut npc = self.make_swarm_npc(t, pos, caster, secs, true).await;
            self.swarm_pet_first_mark(&mut npc, caster, target, 1000, false);
            let pet = self.add_npc(npc);
            // (after the spawn: the target's list is keyed by the pet's id, which C++ keys by the pointer)
            self.add_to_hate_list_spell(pet, target, hate + 100, damage + 100, false);
            summon -= 1;
        }
        self.flush_spawn_now();
    }

    /// `EntityList::TryWakeTheDead`: `amount` animated corpses, each from the closest unused corpse within
    /// `max_distance` of the caster.
    pub(crate) async fn try_wake_the_dead(
        &mut self,
        sender: u16,
        target: u16,
        max_distance: u32,
        duration: i32,
        amount: i32,
    ) {
        let Some(me) = self.combat_body(sender) else {
            return;
        };
        let mut used: Vec<u16> = vec![];
        for _ in 0..amount {
            let mut best: Option<(u16, u32)> = None;
            for (&id, c) in &self.entity.corpses {
                if used.contains(&id) {
                    continue;
                }
                let d = (0..3)
                    .map(|k| (me.pos[k] - c.position[k]).powi(2))
                    .sum::<f32>()
                    .sqrt() as u32;
                if max_distance != 0 && d > max_distance {
                    continue;
                }
                if best.is_none_or(|(_, bd)| d < bd) {
                    best = Some((id, d));
                }
            }
            if let Some((corpse, _)) = best {
                self.wake_the_dead(sender, corpse, target, duration).await;
                used.push(corpse);
            }
        }
    }

    /// `Mob::WakeTheDead(spell, corpse, target, duration)`: one animated corpse at the corpse.
    async fn wake_the_dead(&mut self, owner: u16, corpse: u16, target: u16, duration: i32) {
        let Some(level) = self.entity.mob_ref(owner).map(|m| i64::from(m.level)) else {
            return;
        };
        let Some(c) = self.entity.corpses.get(&corpse) else {
            return;
        };
        let (s, pos) = (c.spawn.spawn, c.position);
        let Some(mut t) = self.load_swarm_type(WAKE_THE_DEAD_NPCTYPEID, owner).await else {
            return;
        };
        let owner_name = self.clean_name_s(owner);
        t.name = format!("{owner_name}`s Animated Corpse");
        let k = &mut t.combat;
        k.ac = (level * 7 + 550) as i32;
        k.atk = level as i32;
        k.max_damage = (level * 4 + 2) as u32;
        k.min_damage = 1;
        t.current_hp = level * 55;
        t.max_hp = level * 55;
        let stat = (85 + level * 3) as i32;
        k.strength = stat;
        k.dexterity = stat;
        k.agility = stat;
        k.intelligence = stat;
        k.wisdom = stat;
        k.resists = [25, 25, 25, 25, 25, 25, k.resists[6]];
        t.level = level as u8;
        t.class_ = s.class_;
        t.race = s.race as u16;
        t.gender = s.gender;
        t.loottable_id = 0;
        t.beard = s.beard;
        t.beardcolor = s.beardcolor;
        t.eyecolor1 = s.eyecolor1;
        t.eyecolor2 = s.eyecolor2;
        t.haircolor = s.haircolor;
        t.hairstyle = s.hairstyle;
        t.helmtexture = s.helm;
        t.luclinface = s.face;
        t.size = s.size;
        t.texture = s.mount_color;
        wake_the_dead_class(&mut t, s.class_);
        t.merchanttype = 0;
        t.d_melee_texture1 = 0;
        t.d_melee_texture2 = 0;
        let mut npc = self
            .make_swarm_npc(&t, pos, owner, duration.max(0) as u32, true)
            .await;
        // give the pets somebody to "love"
        if target != 0 && self.entity.npcs.contains_key(&target) {
            self.swarm_pet_first_mark(&mut npc, owner, target, 10000, false);
        }
        self.add_npc(npc);
        self.flush_spawn_now();
        // the target of these swarm pets will take offense to being cast on...
        let refused = self.hate_refused(target, owner);
        if !refused && let Some(n) = self.entity.npcs.get_mut(&target) {
            n.combat.hate.add(owner, 1, 0);
        }
    }

    /// SE_WakeTheDead / SE_ArmyOfTheDead: a client's spell, aimed at the caster's target.
    pub(crate) async fn wake_the_dead_effect(
        &mut self,
        caster: u16,
        entry: &SpellData,
        i: usize,
        army: bool,
    ) {
        if !self.entity.clients.contains_key(&caster) {
            return;
        }
        let mut dur = entry.formula.max_value[i];
        if dur == 0 {
            dur = 60;
        }
        let mut amount = 1;
        if army {
            amount = entry.formula.base_value[i];
            if amount == 0 {
                amount = 1;
            }
        }
        let Some(target) = self.entity.clients[&caster].combat.target else {
            return;
        };
        self.try_wake_the_dead(caster, target, 250, dur, amount)
            .await;
    }

    /// SE_Doppelganger: the caster's copies go after the mob the spell landed on.
    pub(crate) async fn doppelganger_effect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
        i: usize,
    ) {
        if !self.entity.clients.contains_key(&caster) {
            return;
        }
        let name = format!("{}`s_doppelganger", self.clean_name_s(caster));
        self.doppelganger(
            caster,
            target,
            entry,
            name,
            entry.formula.base_value[i],
            entry.formula.max_value[i],
        )
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The animated corpse of a paladin is a tougher, triple attacking spell caster; a wizard casts.
    #[test]
    fn wake_the_dead_scales_by_the_corpse_class() {
        let mut t = NpcType {
            current_hp: 1000,
            max_hp: 1000,
            ..Default::default()
        };
        t.combat.max_damage = 100;
        t.npc_spells_id = 77;
        wake_the_dead_class(&mut t, class::PALADIN);
        assert_eq!(
            (t.max_hp, t.npc_spells_id, t.special_abilities.as_str()),
            (1500, 8, "6,1")
        );
        let mut w = NpcType {
            current_hp: 1000,
            max_hp: 1000,
            npc_spells_id: 77,
            ..Default::default()
        };
        w.combat.max_damage = 100;
        wake_the_dead_class(&mut w, class::WARRIOR);
        // a warrior keeps the template's spell list and hits 150 percent as hard
        assert_eq!(
            (w.max_hp, w.npc_spells_id, w.combat.max_damage),
            (1750, 77, 150)
        );
        wake_the_dead_class(&mut w, class::WIZARD);
        assert_eq!(w.npc_spells_id, 2);
        wake_the_dead_class(&mut w, 99);
        assert_eq!(w.npc_spells_id, 0);
    }

    /// The doppelgangers of a caster hate the target, and the target takes each on a little above what the caster has (client.cpp:7267-7275):
    /// the hate and the damage read the right way round with the initial bonus, the caster joining with no hate when it is not on the
    /// list yet, the target's pets told. Before, the hate and the damage were swapped and added raw.
    #[tokio::test]
    async fn doppelgangers_hate_the_target_and_are_taken_on_by_it_above_the_caster() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::npc::Npc;
        use std::sync::Arc;
        // (the caster's (hate, damage) on the target) -> the pet's (hate, damage) there
        for (listed, entry, pet_entry) in
            [(true, (500, 40), (700, 140)), (false, (0, 0), (200, 100))]
        {
            crate::timer::set_for_test(0);
            let (mut s, _) = crate::itest::server(
                0,
                crate::itest::dead_db(),
                vec![crate::itest::test_zone_row()],
            );
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            s.rules.set("Aggro:InitialAggroBonus", "100");
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = b"Hero".to_vec();
            let caster = s.entity.add_client(c);
            let target_type = NpcType {
                max_hp: 1000,
                current_hp: 1000,
                level: 10,
                ..Default::default()
            };
            let target = s.add_npc(Npc::new(Arc::new(target_type), 0, [0.0; 4], None));
            if listed {
                s.entity
                    .npcs
                    .get_mut(&target)
                    .unwrap()
                    .combat
                    .hate
                    .add(caster, entry.0, entry.1);
            }
            assert_eq!(s.hate_entry_of(target, caster), entry, "(hate, damage)");
            s.summon_doppelgangers(&NpcType::default(), [0.0; 4], caster, target, 60, 2)
                .await;
            let pets: Vec<u16> = s
                .entity
                .npcs
                .iter()
                .filter(|(_, n)| n.swarm.as_ref().is_some_and(|w| w.owner == caster))
                .map(|(&id, _)| id)
                .collect();
            assert_eq!(pets.len(), 2, "listed {listed}");
            for pet in pets {
                // (the real shape of a client's swarm pet)
                assert!(
                    s.entity.npcs[&pet]
                        .pet
                        .as_ref()
                        .is_some_and(|p| p.pet_type == crate::pets::pet_type::SWARM),
                    "listed {listed}: a swarm pet"
                );
                let e = s.entity.npcs[&target]
                    .combat
                    .hate
                    .entries()
                    .find(|e| e.0 == pet)
                    .unwrap_or_else(|| panic!("listed {listed}: the target hates the pet"));
                assert_eq!((e.2, e.1), pet_entry, "listed {listed}: (hate, damage)");
                assert!(
                    s.entity.npcs[&pet].combat.hate.contains(target),
                    "listed {listed}: the pet hates the target"
                );
            }
            let l = &s.entity.npcs[&target].combat.hate;
            assert!(
                l.contains(caster),
                "listed {listed}: the caster is on the list"
            );
            assert_eq!(
                l.hate_of(caster),
                entry.0,
                "listed {listed}: and with no hate added"
            );
        }
    }

    /// A doppelganger takes the target on before it is spawned (client.cpp:7267-7275: the marks, then `AddNPC`): the script that hears of its
    /// spawn finds it engaged.
    #[tokio::test]
    async fn a_doppelganger_is_engaged_when_it_spawns() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::npc::Npc;
        use std::sync::Arc;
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
        c.name = b"Hero".to_vec();
        let caster = s.entity.add_client(c);
        let target = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let dir = std::env::temp_dir().join(format!("zz_doppel_spawn_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_spawn(e) e.self:SetEntityVariable('engaged', tostring(e.self:IsEngaged())) end\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        s.summon_doppelgangers(&NpcType::default(), [0.0; 4], caster, target, 60, 1)
            .await;
        s.quest_flush().await;
        let pet = s
            .entity
            .npcs
            .iter()
            .find(|(_, n)| n.swarm.is_some())
            .map(|(&id, _)| id)
            .unwrap();
        let engaged = s.quest_prox.npc_vars.get(&(pet, "engaged".to_string()));
        assert_eq!(engaged.map(String::as_str), Some("true"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
