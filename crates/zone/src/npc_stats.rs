//! NPC::ModifyNPCStat (zone/npc.cpp): the stat an `e.self:ModifyNPCStat(stat, value)` quest call changes.
//! The NPC keeps its own copy of the type's stats from then on (`Arc::make_mut`). Not applied: the stats
//! this port has no field for (see_invis*, see_hide, charm_*
//! and default_*, npc_spells_id/npc_spells_effects_id, max_mana).

use std::sync::Arc;

use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::strings::{to_float, to_int};

/// Everything [`Npc::modify_stat`] writes, to undo it.
pub(crate) struct StatState {
    npc_type: Arc<NpcType>,
    level: u8,
    runspeed: f32,
    walkspeed: f32,
    base_runspeed: i32,
    base_walkspeed: i32,
    max_hp: i64,
    current_hp: i64,
    modified_stats: usize,
}

impl Npc {
    pub(crate) fn stat_state(&self) -> StatState {
        StatState {
            npc_type: self.npc_type.clone(),
            level: self.mob.level,
            runspeed: self.mob.runspeed,
            walkspeed: self.mob.walkspeed,
            base_runspeed: self.base_runspeed,
            base_walkspeed: self.base_walkspeed,
            max_hp: self.mob.max_hp,
            current_hp: self.mob.current_hp,
            modified_stats: self.modified_stats.len(),
        }
    }

    pub(crate) fn restore_stat_state(&mut self, s: StatState) {
        self.npc_type = s.npc_type;
        self.mob.level = s.level;
        self.mob.runspeed = s.runspeed;
        self.mob.walkspeed = s.walkspeed;
        self.base_runspeed = s.base_runspeed;
        self.base_walkspeed = s.base_walkspeed;
        self.mob.max_hp = s.max_hp;
        self.mob.current_hp = s.current_hp;
        self.modified_stats.truncate(s.modified_stats);
    }

    /// The stat was known (and applied).
    pub fn modify_stat(&mut self, stat: &str, value: &str) -> bool {
        let stat = stat.to_lowercase();
        // NPC::ModifyNPCStat: `SetEntityVariable("modify_stat_<stat>", value)` first (the caller stores it with the id)
        self.modified_stats
            .push((format!("modify_stat_{stat}"), value.to_string()));
        self.combat.timers.timed_for = None;
        let i = to_int(value);
        let f = to_float(value);
        match stat.as_str() {
            "level" => self.mob.level = i.clamp(0, 255) as u8,
            "runspeed" => {
                let t = Arc::make_mut(&mut self.npc_type);
                t.runspeed = f;
                self.mob.runspeed = f;
                self.base_runspeed = (f * 40.0) as i32;
                self.base_walkspeed = self.base_runspeed * 100 / 265;
                self.mob.walkspeed = self.base_walkspeed as f32 * 0.025;
            }
            "max_hp" => {
                let t = Arc::make_mut(&mut self.npc_type);
                t.max_hp = i64::from(i);
                self.mob.max_hp = i64::from(i);
                self.mob.current_hp = self.mob.current_hp.min(self.mob.max_hp);
            }
            "special_abilities" => {
                Arc::make_mut(&mut self.npc_type).special_abilities = value.to_string()
            }
            "see_invis" => Arc::make_mut(&mut self.npc_type).see_invis = i as i16,
            "see_invis_undead" => Arc::make_mut(&mut self.npc_type).see_invis_undead = i as i16,
            "see_hide" => Arc::make_mut(&mut self.npc_type).see_hide = i as i8,
            "see_improved_hide" => Arc::make_mut(&mut self.npc_type).see_improved_hide = i as i8,
            "trackable" => Arc::make_mut(&mut self.npc_type).trackable = i != 0,
            "aggro" => Arc::make_mut(&mut self.npc_type).aggroradius = f as i32,
            "assist" => Arc::make_mut(&mut self.npc_type).assistradius = f as i32,
            "loottable_id" => Arc::make_mut(&mut self.npc_type).loottable_id = i as u32,
            "keeps_sold_items" => {
                Arc::make_mut(&mut self.npc_type).keeps_sold_items = matches!(value, "1" | "true")
            }
            _ => {
                let c = &mut Arc::make_mut(&mut self.npc_type).combat;
                match stat.as_str() {
                    "ac" => c.ac = i,
                    "str" => c.strength = i,
                    "agi" => c.agility = i,
                    "dex" => c.dexterity = i,
                    "int" | "_int" => c.intelligence = i,
                    "mr" => c.resists[0] = i,
                    "fr" => c.resists[1] = i,
                    "cr" => c.resists[2] = i,
                    "pr" => c.resists[3] = i,
                    "dr" => c.resists[4] = i,
                    "cor" => c.resists[5] = i,
                    "phr" => c.resists[6] = i,
                    "attack_speed" => c.attack_speed = f,
                    // TODO: fix DB (upstream's own note): the value is in tenths of a second
                    "attack_delay" => c.attack_delay = (i * 100).max(0) as u32,
                    "atk" => c.atk = i,
                    "accuracy" => c.accuracy = i,
                    "avoidance" => c.avoidance = i,
                    "min_hit" => {
                        c.min_damage = i.max(0) as u32;
                        c.max_damage = c.max_damage.max(c.min_damage);
                    }
                    "max_hit" => {
                        c.max_damage = i.max(0) as u32;
                        c.min_damage = c.min_damage.min(c.max_damage);
                    }
                    "attack_count" => c.attack_count = i as i16,
                    "heroic_strikethrough" => c.heroic_strikethrough = i,
                    "sta" => c.stamina = i,
                    "wis" => c.wisdom = i,
                    "cha" => c.charisma = i,
                    "slow_mitigation" => c.slow_mitigation = i,
                    "max_mana" => c.mana = i64::from(i.max(0)),
                    "mana_regen" => c.mana_regen = i64::from(i),
                    "charm_ac" => c.charm_ac = i,
                    "charm_min_dmg" => c.charm_min_dmg = i.max(0) as u32,
                    "charm_max_dmg" => c.charm_max_dmg = i.max(0) as u32,
                    "charm_attack_delay" => c.charm_attack_delay = i.max(0) as u32,
                    "charm_accuracy_rating" => c.charm_accuracy_rating = i,
                    "charm_avoidance_rating" => c.charm_avoidance_rating = i,
                    "charm_atk" => c.charm_atk = i,
                    "hp_regen" => c.hp_regen = i64::from(i),
                    "hp_regen_per_second" => c.hp_regen_per_second = i64::from(i),
                    "spellscale" => c.spell_scale = f,
                    "healscale" => c.heal_scale = f,
                    _ => return false,
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    #[test]
    fn modifying_a_stat_changes_this_npc_only() {
        let t = Arc::new(NpcType {
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        });
        let mut a = Npc::new(t.clone(), 0, [0.0; 4], None);
        let b = Npc::new(t, 0, [0.0; 4], None);
        assert!(a.modify_stat("AC", "50"));
        assert!(a.modify_stat("max_hp", "40"));
        assert!(a.modify_stat("min_hit", "7"));
        assert!(a.modify_stat("max_hit", "3"));
        assert!(a.modify_stat("runspeed", "2.0"));
        assert!(!a.modify_stat("nosuchstat", "1"));
        assert_eq!(a.npc_type.combat.ac, 50);
        assert_eq!(
            (a.max_hp, a.current_hp),
            (40, 40),
            "current hp follows the new maximum"
        );
        // max_hit below min_hit pulls min_hit down with it
        assert_eq!(
            (a.npc_type.combat.min_damage, a.npc_type.combat.max_damage),
            (3, 3)
        );
        assert_eq!((a.base_runspeed, a.base_walkspeed), (80, 30));
        assert_eq!((b.npc_type.combat.ac, b.max_hp), (0, 100));
    }
}
