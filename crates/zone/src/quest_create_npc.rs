//! `eq.create_npc(table, x, y, z, heading)`: the NPC type the script's table makes (eq-quest-lua `create_npc_api.rs`,
//! with the C++ quirk that a missing numeric field's default lands in `size`), spawned as `new NPC(npc_type, nullptr,
//! position)` + `AddNPC`.

use std::sync::Arc;

use crate::Server;
use crate::npc::Npc;
use crate::npc_types::NpcType;
use eq_quest_lua::NpcSpec;

impl NpcType {
    /// The type of a parsed `create_npc` table (memset 0 for what the table did not give)
    pub(crate) fn from_spec(spec: &NpcSpec) -> NpcType {
        let mut t = NpcType::default();
        for (k, v) in &spec.strings {
            match *k {
                "name" => t.name = v.clone(),
                "lastname" => t.lastname = v.clone(),
                "special_abilities" => t.special_abilities = v.clone(),
                // ammo_idfile: no member here
                _ => {}
            }
        }
        for &(k, v) in &spec.numbers {
            let (i, u, b, f) = (v as i64, v as u32, v != 0.0, v as f32);
            let c = &mut t.combat;
            match k {
                "current_hp" => t.current_hp = i,
                "max_hp" => t.max_hp = i,
                "size" => t.size = f,
                "runspeed" => t.runspeed = f,
                "gender" => t.gender = u as u8,
                "race" => t.race = u as u16,
                "class_" => t.class_ = u as u8,
                "bodytype" => t.bodytype = u as u8,
                "deity" => t.deity = u,
                "level" => t.level = u as u8,
                "npc_id" => t.npc_id = u,
                "texture" => t.texture = u as u8,
                "helmtexture" => t.helmtexture = u as u8,
                "loottable_id" => t.loottable_id = u,
                "npc_spells_id" => t.npc_spells_id = u,
                "npc_spells_effects_id" => t.npc_spells_effects_id = u,
                "npc_faction_id" => c.faction = i as i32,
                "merchanttype" => t.merchanttype = u,
                "alt_currency_type" => t.alt_currency_type = u,
                "adventure_template" => t.adventure_template = u,
                "trap_template" => t.trap_template = u,
                "light" => t.light = u as u8,
                "AC" => c.ac = u as i32,
                "Mana" => c.mana = i,
                "ATK" => c.atk = u as i32,
                "STR" => c.strength = u as i32,
                "STA" => c.stamina = u as i32,
                "DEX" => c.dexterity = u as i32,
                "AGI" => c.agility = u as i32,
                "INT" => c.intelligence = u as i32,
                "WIS" => c.wisdom = u as i32,
                "CHA" => c.charisma = u as i32,
                "MR" => c.resists[0] = i as i32,
                "FR" => c.resists[1] = i as i32,
                "CR" => c.resists[2] = i as i32,
                "PR" => c.resists[3] = i as i32,
                "DR" => c.resists[4] = i as i32,
                "Corrup" => c.resists[5] = i as i32,
                "PhR" => c.resists[6] = i as i32,
                "haircolor" => t.haircolor = u as u8,
                "beardcolor" => t.beardcolor = u as u8,
                "eyecolor1" => t.eyecolor1 = u as u8,
                "eyecolor2" => t.eyecolor2 = u as u8,
                "hairstyle" => t.hairstyle = u as u8,
                "luclinface" => t.luclinface = u as u8,
                "beard" => t.beard = u as u8,
                "drakkin_heritage" => t.drakkin_heritage = u,
                "drakkin_tattoo" => t.drakkin_tattoo = u,
                "drakkin_details" => t.drakkin_details = u,
                "armor_tint.Head.Color" => t.armor_tint[0] = u,
                "armor_tint.Chest.Color" => t.armor_tint[1] = u,
                "armor_tint.Arms.Color" => t.armor_tint[2] = u,
                "armor_tint.Wrist.Color" => t.armor_tint[3] = u,
                "armor_tint.Hands.Color" => t.armor_tint[4] = u,
                "armor_tint.Legs.Color" => t.armor_tint[5] = u,
                "armor_tint.Feet.Color" => t.armor_tint[6] = u,
                "armor_tint.Primary.Color" => t.armor_tint[7] = u,
                "armor_tint.Secondary.Color" => t.armor_tint[8] = u,
                "min_dmg" => c.min_damage = u,
                "max_dmg" => c.max_damage = u,
                "attack_count" => c.attack_count = i as i16,
                "d_melee_texture1" => t.d_melee_texture1 = u,
                "d_melee_texture2" => t.d_melee_texture2 = u,
                "prim_melee_type" => c.skill = usize::from(u as u8),
                "sec_melee_type" => c.secondary_skill = usize::from(u as u8),
                "hp_regen" => c.hp_regen = i,
                "mana_regen" => c.mana_regen = i,
                "aggroradius" => t.aggroradius = i as i32,
                "assistradius" => t.assistradius = i as i32,
                "see_invis" => t.see_invis = i as i16,
                "see_invis_undead" => t.see_invis_undead = i16::from(b),
                "see_hide" => t.see_hide = i8::from(b),
                "see_improved_hide" => t.see_improved_hide = i8::from(b),
                "npc_aggro" => t.npc_aggro = b,
                "spawn_limit" => t.spawn_limit = u as u8,
                "attack_speed" => c.attack_speed = f,
                // npc_types.attack_delay is in tenths of a second (loaded as delay * 100 ms)
                "attack_delay" => c.attack_delay = u * 100,
                "accuracy_rating" => c.accuracy = i as i32,
                "avoidance_rating" => c.avoidance = i as i32,
                "findable" => t.findable = b,
                "trackable" => t.trackable = b,
                "slow_mitigation" => c.slow_mitigation = i as i32,
                "maxlevel" => t.maxlevel = u as u8,
                "scalerate" => t.scalerate = u as i32,
                "unique_spawn_by_name" => t.unique_spawn_by_name = b,
                "underwater" => t.underwater = b,
                "emoteid" => t.emoteid = u,
                "spellscale" => c.spell_scale = f,
                "healscale" => c.heal_scale = f,
                "no_target_hotkey" => t.no_target_hotkey = b,
                "raid_target" => t.raid_target = b,
                "ranged_type" => t.ranged_type = Some(u as u8),
                // qglobal, mount_color, private_corpse: no member here
                _ => {}
            }
        }
        t
    }
}

impl Server {
    /// `lua_create_npc` after the parse: the NPC is made and added to the zone
    pub(crate) async fn quest_create_npc(&mut self, spec: &NpcSpec, pos: [f32; 4]) -> Option<u16> {
        let t = NpcType::from_spec(spec);
        let (t, level_roll) = self.npc_roll_level(Arc::new(t));
        let mut npc = Npc::new(t, 0, pos, level_roll);
        npc.save_guard_spot(npc.position);
        // the constructor's AI_Start gives the NPC the `npc_spells_id` list of its type (npc.cpp:332, mob_ai.cpp:494-495)
        self.npc_add_spells(&mut npc).await;
        Some(self.add_npc(npc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table's fields reach the NPC; what the table left out is 0 (the C++ quirk puts the defaults into size)
    #[tokio::test]
    async fn a_created_npc_has_the_tables_fields() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let spec = NpcSpec {
            numbers: vec![
                ("level", 7.0),
                ("max_hp", 300.0),
                ("current_hp", 300.0),
                ("race", 14.0),
                ("size", 0.0),
                ("STR", 90.0),
                ("MR", 15.0),
                ("armor_tint.Chest.Color", 255.0),
                ("max_dmg", 20.0),
                ("attack_delay", 30.0),
                ("findable", 1.0),
            ],
            strings: vec![("name", "Bob".into()), ("special_abilities", "1,1".into())],
        };
        let id = s
            .quest_create_npc(&spec, [1.0, 2.0, 3.0, 4.0])
            .await
            .unwrap();
        let n = &s.entity.npcs[&id];
        assert_eq!(
            (n.npc_type.name.as_str(), n.npc_type.level, n.npc_type.race),
            ("Bob", 7, 14)
        );
        assert_eq!(n.max_hp, 300);
        assert_eq!(n.npc_type.size, 0.0);
        assert_eq!(n.npc_type.runspeed, 0.0, "not given: 0, not 1.25");
        assert_eq!(n.npc_type.armor_tint[1], 255);
        assert_eq!(n.npc_type.combat.strength, 90);
        assert_eq!(n.npc_type.combat.resists[0], 15);
        assert_eq!(n.npc_type.combat.max_damage, 20);
        assert_eq!(n.npc_type.combat.attack_delay, 3000);
        assert!(n.npc_type.findable);
        assert_eq!(n.position[..3], [1.0, 2.0, 3.0]);
    }
}
