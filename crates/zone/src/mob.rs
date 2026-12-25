//! `MobState`: what every mob has, owned by both `Client` and `Npc` (the C++ `Mob` base class).
//! `Client` and `Npc` dereference to it, so `c.position`, `n.level` and friends keep working, and
//! mob-generic code takes `&mut MobState` from `Server::mob_mut(id)` instead of matching on the kind.
//!
//! It is the zone's own copy of what `eq_formulas::mob::Mob` reads (`as_formula_mob` fills that
//! snapshot's identity part) and the source the client's `pp` is filled from at zone-in and on save
//! (`fill_pp`, `from_pp`). HP, buffs and combat state still live in the kind-specific structs.

use crate::pod::strcpy;
use crate::structs::emu::PlayerProfile_Struct;
use crate::timer::Timer;

pub struct MobState {
    /// the entity id
    pub id: u16,
    /// Mob::m_clear_wearchange_cache_timer (10 minutes) and m_last_seen_wearchange: what wear
    /// change of this mob each client was last sent, per material slot
    pub clear_wearchange_cache_timer: Timer,
    pub last_seen_wearchange: std::collections::HashMap<u32, std::collections::HashMap<u8, u64>>,
    /// Mob::m_last_wearchange_race_id: the race the cache above was made for
    pub last_wearchange_race: u64,
    pub name: Vec<u8>,
    pub lastname: Vec<u8>,
    /// x, y, z, heading
    pub position: [f32; 4],
    pub delta: [f32; 4],
    pub moving: bool,
    pub race: u16,
    pub gender: u8,
    pub class_: u8,
    pub level: u8,
    pub bodytype: u8,
    /// `orig_bodytype`: what SE_SetBodyType puts back
    pub orig_bodytype: u8,
    /// `nobuff_invisible`: invisibility that is not a buff's
    pub nobuff_invisible: u8,
    /// `invisible`, `invisible_undead`, `invisible_animals`: the levels `CalcInvisibleLevel` made of the buffs
    pub invisible: u8,
    pub invisible_undead: u8,
    pub invisible_animals: u8,
    /// `m_AllowBeneficial` (`SetAllowBeneficial`): beneficial spells may land on the mob
    pub allow_beneficial: bool,
    /// `Vulnerability_Mod` (`ModVulnerability`): the innate percent added to incoming spell damage by resist
    /// type 0..=9, the last entry for every type
    pub vulnerability_mod: [i16; 11],
    /// `see_invis` (`CalcSeeInvisibleLevel`) and the NPC type's innate level and level versus invisible undead
    pub see_invis: u8,
    pub innate_see_invis: u8,
    pub see_invis_undead: u8,
    pub deity: u32,
    pub size: f32,
    /// appearance_effects_id / appearance_effects_slot (MAX_APPEARANCE_EFFECTS = 20)
    pub appearance_effects: [(i32, i32); 20],
    pub runspeed: f32,
    pub walkspeed: f32,
    /// `Mob::permarooted`: `(runspeed > 0) ? false : true` in the constructor (mob.cpp:439), never changed after:
    /// every NPC type with a run speed of 0 stands rooted for `IsRooted()`
    pub perma_rooted: bool,
    /// Mob::current_hp / max_hp (a client's max comes from CalcMaxHP, an NPC's from its type)
    pub current_hp: i64,
    pub max_hp: i64,
    /// (Mob::GetCombatRecord reads this field)
    /// `Mob::m_combat_record` (combat_record.rs)
    pub combat_record: crate::combat_record::CombatRecord,
    pub mana: i64,
    pub max_mana: i64,
    pub endurance: i64,
    pub max_end: i64,
    /// the spell buffs and what the bonuses they give add up to (buffs.rs)
    pub buffs: crate::buffs::Buffs,
    /// the cast in progress, the recast timers and the bard song (spells.rs)
    pub casting: crate::spells::CastingState,
    /// target, attack timers, hate list, dead flag (combat.rs)
    pub combat: crate::combat::Combat,
    /// `SpellPowerDistanceMod`: the percent a distance modifier spell's values get on this mob, set when the
    /// cast picked it (`CalcSpellPowerDistanceMod`); 0 is none
    pub spell_power_distance_mod: i32,
    /// `mob_texture_profile`'s material of each material slot (Mob::SetMobTextureProfile): a texture a wear change
    /// gave the mob, which its look keeps over the worn item (Mob::GetEquipmentMaterial); 0 is none
    pub texture_profile: [u32; 9],
}

impl MobState {
    /// `Mob::IsRooted` (mob.h:1227): rooted by a spell, or rooted for good (a run speed of 0)
    pub fn is_rooted(&self) -> bool {
        self.buffs.rooted || self.perma_rooted
    }

    /// Mob::SetMobTextureProfile's material: the nine material slots, others do nothing
    pub fn set_texture_profile(&mut self, slot: u8, texture: u32) {
        if let Some(t) = self.texture_profile.get_mut(usize::from(slot)) {
            *t = texture;
        }
    }

    /// An entity left the zone: a cast, song, buff, hate entry, rampage slot or target that named it goes
    /// (the part of `clear_combat_target` every mob shares).
    pub fn detach_entity(&mut self, id: u16) {
        self.casting.detach_target(id);
        self.buffs.detach_caster(id);
        self.combat.hate.remove(id);
        // Mob::RemoveFromRampageList
        // RemoveFromRampageList
        self.combat.rampage.retain(|&r| r != id);
        // a bind wound on it is over: the C++ pointer is gone, the timer then reports "gone"
        if self.combat.bindwound_target == Some(id) {
            self.combat.bindwound_target = Some(0);
        }
        // RemoveFromFeignMemory
        self.combat.remove_feign_memory(id);
        if self.combat.target == Some(id) {
            self.combat.target = None;
        }
    }

    /// The identity part of the formulas' `Mob` snapshot.
    pub fn as_formula_mob(&self) -> eq_formulas::mob::Mob {
        eq_formulas::mob::Mob {
            level: self.level,
            class: self.class_,
            gender: self.gender,
            race: self.race,
            bodytype: self.bodytype,
            ..Default::default()
        }
    }

    /// Zone-in: the identity of a loaded profile.
    pub fn from_pp(&mut self, pp: &PlayerProfile_Struct) {
        self.race = pp.race as u16;
        self.gender = pp.gender as u8;
        self.class_ = pp.class_ as u8;
        self.level = pp.level as u8;
        self.deity = pp.deity;
    }

    /// Save: the profile fields that mirror the mob (the C++ keeps them in `m_pp` and the mob alike: a level, a deity
    /// and a last name change in both).
    ///
    /// Not the race, the gender, the class and the name: `m_pp.race` / `gender` / `class_` / `name` are the base ones (what
    /// `Client::SetBaseRace`, `SetBaseGender` and `SetBaseClass` change, and the saved identity), the mob's own are the
    /// shown ones (an illusion's race, a `TempName`), and `Client::Save` never writes them into the profile.
    pub fn fill_pp(&self, pp: &mut PlayerProfile_Struct) {
        pp.level = u32::from(self.level);
        pp.deity = self.deity;
        strcpy(&mut pp.last_name, &self.lastname);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::client::Client;
    use crate::itest;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    #[test]
    fn mob_mut_reaches_clients_and_npcs_and_the_profile_follows() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let cid = s.entity.add_client(c);
        let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [1.0, 2.0, 3.0, 4.0], None);
        npc.id = 900;
        s.entity.npcs.insert(900, npc.into());
        s.mob_mut(cid).unwrap().level = 12;
        s.mob_mut(cid).unwrap().name = b"Renamed".to_vec();
        s.mob_mut(900).unwrap().position[0] = 55.0;
        assert!(s.mob_mut(901).is_none());
        let c = &mut s.entity.clients.get_mut(&cid).unwrap();
        assert_eq!(c.level, 12); // through Deref
        let mut pp = c.pp.clone();
        c.mob.fill_pp(&mut pp);
        assert_eq!({ pp.level }, 12);
        // the saved name is not the mob's (a TempName, a rename of the shown name)
        assert_ne!(crate::pod::cstr(&pp.name), b"Renamed");
        // the profile's race and gender are the base ones: an illusion of the mob does not reach them at save time
        let mut illusion = c.pp.clone();
        illusion.race = 2;
        illusion.gender = 1;
        c.mob.race = 7;
        c.mob.gender = 0;
        c.mob.fill_pp(&mut illusion);
        illusion.class_ = 4;
        c.mob.class_ = 9;
        c.mob.fill_pp(&mut illusion);
        assert_eq!(
            ({ illusion.race }, { illusion.gender }, { illusion.class_ }),
            (2, 1, 4)
        );
        let mut other = c.pp.clone();
        other.race = 5;
        c.mob.from_pp(&other);
        assert_eq!(c.race, 5);
        assert_eq!(s.entity.npcs[&900].position, [55.0, 2.0, 3.0, 4.0]);
    }
}
