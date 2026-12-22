//! More table-driven Lua reads of a mob (`Lua_Mob::GetSkillDmgAmt`, `GetMeleeDamageMod_SE`, `HasSpellEffect`, ...):
//! the rows of eq-quest-lua `get_api.rs`, answered from here by `Server::quest_mob_get` (keys in [`KEYS`]).

use crate::Server;

/// The Lua names this file answers
pub(crate) const KEYS: &[&str] = &[
    "GetSkill",
    "GetSkillDmgAmt",
    "GetMeleeDamageMod_SE",
    "GetMeleeMinDamageMod_SE",
    "GetSkillDmgTaken",
    "GetModSkillDmgTaken",
    "GetCasterLevel",
    "GetSpecializeSkillValue",
    "GetHandToHandDamage",
    "GetHandToHandDelay",
    "GetItemHPBonuses",
    "GetSpellHPBonuses",
    "IsAlwaysAggro",
    "IsControllableBoat",
    "IsHorse",
    "IsPetOwnerNPC",
    "IsPetOwnerBot",
    "IsPetOwnerOfClientBot",
    "HasSpellEffect",
    "HasProcs",
    "CanThisClassDualWield",
    "CanClassEquipItem",
    "CanRaceEquipItem",
    "GetAllowBeneficial",
    "IsBeneficialAllowed",
    "GetReverseFactionCon",
    "CheckNPCFactionAlly",
    "IsEliteMaterialItem",
    "GetHerosForgeModel",
    "GetMeleeMitigation",
    "GetWeaponDamageBonus",
];

fn b(v: bool) -> f64 {
    f64::from(u8::from(v))
}

impl Server {
    pub(crate) fn quest_mob_reads(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        let ms = self.entity.mob_ref(id)?;
        let npc = self.entity.npcs.get(&id);
        let client = self.entity.clients.get(&id);
        let f = self.rules.f();
        let skill = args[0] as i64 as usize;
        let m = || self.fighter(id).map(|m| *m);
        Some(match key {
            // Mob::GetSkill: a client's skill value, an NPC's from its class and level caps (without building the
            // combat Mob)
            "GetSkill" => f64::from(match (client, npc) {
                (Some(c), _) => crate::combat::client_skill(c, skill),
                (None, Some(n)) => crate::combat::npc_skill(n, &self.combat_data, skill),
                (None, None) => return None,
            }),
            "GetSkillDmgAmt" => f64::from(f.skill_dmg_amt(&m()?, skill)),
            "GetMeleeDamageMod_SE" => f64::from(f.melee_damage_mod_se(&m()?, skill)),
            "GetMeleeMinDamageMod_SE" => f64::from(f.melee_min_damage_mod_se(&m()?, skill)),
            // the damage the mob takes from a skill's hits (SE_SkillDamageTaken, all skills and this one)
            // Mob::GetModSkillDmgTaken: the script's own modifier of the skill (-1: the all skills slot)
            "GetModSkillDmgTaken" => {
                let combat = npc.map(|n| &n.combat).or(client.map(|c| &c.combat))?;
                let all = eq_formulas::mob::ALL_SKILLS;
                let slot = match args[0] as i64 {
                    -1 => all,
                    s if (0..all as i64).contains(&s) => s as usize,
                    _ => return Some(0.0),
                };
                f64::from(combat.skill_dmg_taken.get(slot).copied().unwrap_or(0))
            }
            "GetSkillDmgTaken" => {
                let m = m()?;
                let at = |i: usize| m.spellbonuses.skill_dmg_taken.get(i).copied().unwrap_or(0);
                f64::from((at(skill) + at(eq_formulas::mob::ALL_SKILLS)).max(-100))
            }
            // Mob::GetCasterLevel: the level and the effective casting level of items, spells and AAs (a bard's
            // spells do not count)
            "GetCasterLevel" => f64::from(m()?.caster_level()),
            "GetSpecializeSkillValue" => {
                let s = self.spells.get(u16::try_from(args[0] as i64).ok()?)?;
                f64::from(f.specialize_skill_value(&m()?, &s.formula))
            }
            "GetHandToHandDamage" | "GetHandToHandDelay" => {
                let m = m()?;
                let epic =
                    client.is_some_and(|c| c.items.inv.get(12).is_some_and(|i| i.item.ID == 10652));
                let hth = m.get_skill(eq_formulas::mob::skill::HAND_TO_HAND);
                let (dmg, delay) =
                    crate::combat::fist_of((ms.class_, ms.level, ms.race), hth, epic, &self.rules);
                if key == "GetHandToHandDamage" {
                    dmg as f64
                } else {
                    f64::from(delay)
                }
            }
            // Mob::GetItemHPBonuses
            "GetItemHPBonuses" => {
                let m = m()?;
                let item_hp = m.itembonuses.hp;
                let change = m.itembonuses.percent_max_hp_change
                    + m.spellbonuses.flat_max_hp_change
                    + m.aabonuses.flat_max_hp_change;
                (item_hp + (item_hp as f64 * f64::from(change as f32 / 10000.0)) as i64) as f64
            }
            // Mob::GetSpellHPBonuses
            "GetSpellHPBonuses" => m()?.spellbonuses.flat_max_hp_change as f64,
            "IsAlwaysAggro" => b(npc?.npc_type.combat.always_aggro),
            // Mob::IsControllableBoat: the Boat and Rowboat races
            "IsControllableBoat" => b(matches!(ms.race, 72 | 73)),
            // a mount NPC (`is_horse`) is one a client rides: its owner has it as the horse
            "IsHorse" => b(npc.is_some_and(|n| n.is_horse)),
            // `pet_owner_npc` / `pet_owner_client` (NPC::PetOnSpawn): the swarm owner, or the owner of a pet that is
            // not charmed, is an NPC / a client
            "IsPetOwnerNPC" => b(npc.is_some_and(|n| self.pet_owner_kind(n).1)),
            "IsPetOwnerBot" => b(npc.is_some_and(|n| self.pet_owner_kind(n).2)),
            "IsPetOwnerOfClientBot" => b(npc.is_some_and(|n| self.pet_owner_kind(n).0)),
            // Mob::HasSpellEffect: a buff whose spell has the effect id
            "HasSpellEffect" => b(ms.buffs.slots.iter().flatten().any(|bf| {
                self.spells
                    .get(bf.row.spell_id)
                    .is_some_and(|s| s.formula.effect_id.contains(&(args[0] as i64 as i32)))
            })),
            "HasProcs" => b(self.has_procs(id)),
            // Mob::CanThisClassDualWield: a client's skill and weapons, an NPC's dual wield skill
            "CanThisClassDualWield" => match client {
                Some(c) => b(crate::combat::can_dual_wield(
                    c,
                    &self.combat_data,
                    &self.rules,
                )),
                None => b(m()?.get_skill(eq_formulas::mob::skill::DUAL_WIELD) > 0),
            },
            // Mob::CanClassEquipItem: all classes (65535), or the player class bit
            "CanClassEquipItem" => {
                let item = self.get_item(args[0] as i64 as u32)?;
                let classes = item.Classes;
                b(classes == 65535
                    || ((1..=16).contains(&ms.class_) && classes & (1 << (ms.class_ - 1)) != 0))
            }
            // Mob::CanRaceEquipItem: all races (65535), or the player race bit of the base race
            "CanRaceEquipItem" => {
                let item = self.get_item(args[0] as i64 as u32)?;
                let races = item.Races;
                // `GetBaseRace`: a client's and a bot's own race, whatever it looks like now
                let bot = npc.and_then(|n| n.bot.as_deref());
                let race = client.map_or_else(
                    || bot.map_or(ms.race, |b| b.base_race),
                    |c| c.pp.race as u16,
                );
                b(races == 65535 || (races & player_race_bit(race)) != 0)
            }
            // SpecialAbility::AllowBeneficial is 38
            // what the mob in the argument thinks of this one: `of.GetReverseFactionCon(looker)`
            "GetReverseFactionCon" => {
                let looker = u16::try_from(args[0] as i64).ok()?;
                if looker == 0 || self.entity.mob_ref(looker).is_none() {
                    return Some(0.0);
                }
                f64::from(self.reverse_faction_con(id, looker))
            }
            // Mob::IsEliteMaterialItem
            // `EliteMaterial` of the item in the slot of a texture slot (an NPC's equipment, a client's worn item)
            "IsEliteMaterialItem" => f64::from(
                self.item_of_material_slot(id, args[0] as i64 as u8)
                    .map_or(0, |i| i.EliteMaterial),
            ),
            "GetHerosForgeModel" => {
                let slot = args[0] as i64 as u8;
                if slot > 7 {
                    return Some(0.0);
                }
                // an NPC's own model (robes only on the body slots), a client's worn item's model
                let mut model = match npc {
                    Some(n) => return Some(f64::from(n.heros_forge_model(slot))),
                    None => self
                        .item_of_material_slot(id, slot)
                        .map_or(0, |i| i.HerosForgeModel),
                };
                if (1..=999).contains(&model) {
                    model = model * 100 + u32::from(slot);
                }
                f64::from(model)
            }
            // NPC::CheckNPCFactionAlly(faction): what the NPC's faction list says of the other faction
            "CheckNPCFactionAlly" => {
                let n = npc?;
                let entries = self
                    .combat_data
                    .npc_faction_entries
                    .get(&n.npc_type.combat.faction)
                    .map_or(&[][..], Vec::as_slice);
                f64::from(crate::faction::check_npc_faction_ally(
                    entries,
                    self.primary_faction_of(id),
                    args[0] as i64 as i32,
                ))
            }
            "GetAllowBeneficial" => b(ms.allow_beneficial || m()?.special[38] != 0),
            // Mob::IsBeneficialAllowed(target)
            "IsBeneficialAllowed" => {
                let t = args[0] as i64 as u16;
                self.entity.mob_ref(t)?;
                b(self.beneficial_allowed(id, t))
            }
            // Mob::GetMeleeMitigation: SE_MeleeMitigation of spells, items and AAs
            "GetMeleeMitigation" => {
                let m = m()?;
                let f = |b: &eq_formulas::mob::StatBonuses| b.melee_mitigation_effect;
                f64::from(f(&m.spellbonuses) + f(&m.itembonuses) + f(&m.aabonuses))
            }
            // Mob::GetWeaponDamageBonus(weapon item id, offhand): the uint8 answer
            "GetWeaponDamageBonus" => {
                let inst = self.get_item(args[0] as u32).map(|d| {
                    crate::item_instance::ItemInstance::new(
                        d,
                        0,
                        &mut crate::item_instance::Serials::default(),
                    )
                });
                let v = if args[1] != 0.0 {
                    crate::combat::weapon_damage_bonus_offhand(
                        ms.level,
                        inst.as_ref(),
                        self.rules.b("Skills:UseAltSinisterStrikeFormula"),
                    )
                } else {
                    crate::combat::weapon_damage_bonus(ms.level, inst.as_ref())
                };
                f64::from(v as u8)
            }
            _ => return None,
        })
    }
}

impl Server {
    /// The item worn at a material (texture) slot: a client's inventory slot or an NPC's equipment row
    fn item_of_material_slot(
        &self,
        id: u16,
        material: u8,
    ) -> Option<std::sync::Arc<crate::item_data::ItemData>> {
        let slot = crate::inventory_profile::InventoryProfile::calc_slot_from_material(material);
        if let Some(c) = self.entity.clients.get(&id) {
            return c.items.inv.get(slot).map(|i| i.item.clone());
        }
        let n = self.entity.npcs.get(&id)?;
        usize::try_from(slot)
            .ok()
            .and_then(|i| n.equipment.get(i))
            .and_then(|e| e.clone())
    }

    /// (owner is a client or a bot, owner is an NPC that is no bot) of a pet: the swarm owner, else the owner of a pet that is not charmed
    pub(crate) fn pet_owner_kind(&self, n: &crate::npc::Npc) -> (bool, bool, bool) {
        let owner = match (&n.swarm, &n.pet) {
            (Some(s), _) => s.owner,
            (None, Some(p)) if p.pet_type != crate::pets::pet_type::CHARMED => p.owner,
            _ => return (false, false, false),
        };
        // NPC::PetOnSpawn: a bot owner sets `pet_owner_bot`, not `pet_owner_npc`
        let bot = self
            .entity
            .npcs
            .get(&owner)
            .is_some_and(|o| o.bot.is_some());
        (
            self.entity.clients.contains_key(&owner) || bot,
            self.entity.npcs.contains_key(&owner) && !bot,
            bot,
        )
    }
}

/// `GetPlayerRaceBit(race)`: the bit of a player race (0 for any other)
fn player_race_bit(race: u16) -> u32 {
    match race {
        1..=12 => 1 << (race - 1),
        128 => 1 << 12,
        130 => 1 << 13,
        330 => 1 << 14,
        522 => 1 << 15,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use crate::buffs::Buff;
    use crate::spell_effects::tests::{spell, zone_fixture};
    use eq_db_repos::tables::character_buffs::CharacterBuffs;

    #[test]
    fn the_reads_answer_from_the_mob() {
        let (mut s, c, npc) = zone_fixture();
        let get =
            |s: &crate::Server, id: u16, key: &str, a: f64| s.quest_mob_reads(id, key, [a, 0.0]);
        // the boat races
        assert_eq!(get(&s, npc, "IsControllableBoat", 0.0), Some(0.0));
        s.entity.npcs.get_mut(&npc).unwrap().race = 72;
        assert_eq!(get(&s, npc, "IsControllableBoat", 0.0), Some(1.0));
        // a level 10 druid: its level, and the fist of any class that is not a monk or beastlord
        assert_eq!(get(&s, c, "GetCasterLevel", 0.0), Some(10.0));
        assert_eq!(get(&s, c, "GetHandToHandDamage", 0.0), Some(2.0));
        assert_eq!(get(&s, c, "GetHandToHandDelay", 0.0), Some(35.0));
        // a buff with an effect
        assert_eq!(get(&s, c, "HasSpellEffect", 1.0), Some(0.0));
        let sp = spell(990, 1, 10, 100, false);
        s.spells.insert_for_test(sp.clone());
        let row = CharacterBuffs {
            spell_id: 990,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        s.add_spell_buff(c, &sp, Buff { row, caster: c }).unwrap();
        assert_eq!(get(&s, c, "HasSpellEffect", 1.0), Some(1.0));
        assert_eq!(get(&s, c, "HasSpellEffect", 2.0), Some(0.0));
        // no pets, no always-aggro
        assert_eq!(get(&s, npc, "IsPetOwnerNPC", 0.0), Some(0.0));
        assert_eq!(get(&s, npc, "IsAlwaysAggro", 0.0), Some(0.0));
        assert_eq!(get(&s, c, "HasProcs", 0.0), Some(0.0));
        // the effective casting level of the buffs counts for a caster that is not a bard
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .mob
            .buffs
            .stats
            .more
            .effective_casting_level = 3;
        assert_eq!(get(&s, c, "GetCasterLevel", 0.0), Some(13.0));
    }

    /// `Mob:GetMeleeMitigation` (SE_MeleeMitigation of the buffs) and `Mob:GetWeaponDamageBonus` (no weapon:
    /// 1 + (level - 28) / 3, as a uint8). Before, both calls were nil.
    #[test]
    fn melee_mitigation_and_the_weapon_damage_bonus() {
        let (mut s, c, _) = zone_fixture();
        let get = |s: &crate::Server, key: &str, a: [f64; 2]| s.quest_mob_reads(c, key, a);
        assert_eq!(get(&s, "GetMeleeMitigation", [0.0; 2]), Some(0.0));
        let sp = spell(991, 168, 12, 100, false);
        s.spells.insert_for_test(sp.clone());
        let row = CharacterBuffs {
            spell_id: 991,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        s.add_spell_buff(c, &sp, Buff { row, caster: c }).unwrap();
        assert_eq!(get(&s, "GetMeleeMitigation", [0.0; 2]), Some(12.0));
        // level 10: 1 + (10 - 28) / 3 = -5, a uint8 255 - 4
        assert_eq!(get(&s, "GetWeaponDamageBonus", [0.0; 2]), Some(251.0));
        s.entity.clients.get_mut(&c).unwrap().level = 60;
        assert_eq!(get(&s, "GetWeaponDamageBonus", [0.0, 1.0]), Some(11.0));
    }

    /// `Mob:GetModSkillDmgTaken(skill)` answers what `ModSkillDmgTaken` set (-1: all skills), not the buffs'
    /// SE_SkillDamageTaken. Before, it answered the buff value (`GetSkillDmgTaken`).
    #[test]
    fn mod_skill_dmg_taken_reads_the_scripts_modifier() {
        use eq_quest_lua::MobOp;
        let (mut s, _, npc) = zone_fixture();
        let set = |s: &mut crate::Server, skill, value| {
            s.quest_mob_op(npc, MobOp::ModSkillDmgTaken { skill, value });
        };
        set(&mut s, 1, 25);
        set(&mut s, -1, -10);
        let get = |s: &crate::Server, skill: f64| {
            s.quest_mob_reads(npc, "GetModSkillDmgTaken", [skill, 0.0])
        };
        assert_eq!(get(&s, 1.0), Some(25.0));
        assert_eq!(get(&s, -1.0), Some(-10.0));
        assert_eq!(get(&s, 2.0), Some(0.0));
        assert_eq!(get(&s, 500.0), Some(0.0));
    }

    #[test]
    fn items_models_the_flag_and_the_string_message() {
        use crate::item_instance::{ItemInstance, Serials};
        let (mut s, c, npc) = zone_fixture();
        let get =
            |s: &crate::Server, id: u16, key: &str, a: f64| s.quest_mob_reads(id, key, [a, 0.0]);
        // a worn helmet: its elite material, and its hero forge model (1 .. 999 is a model of the slot: 7 * 100 + 0)
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 3;
        d.EliteMaterial = 5;
        d.HerosForgeModel = 7;
        let inst = ItemInstance::new(std::sync::Arc::new(d), 0, &mut Serials::default());
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .items
            .inv
            .put_item(crate::inventory_profile::invslot::slotHead, inst);
        assert_eq!(get(&s, c, "IsEliteMaterialItem", 0.0), Some(5.0));
        assert_eq!(get(&s, c, "IsEliteMaterialItem", 1.0), Some(0.0));
        assert_eq!(get(&s, c, "GetHerosForgeModel", 0.0), Some(700.0));
        assert_eq!(get(&s, c, "GetHerosForgeModel", 9.0), Some(0.0));
        // what the other mob thinks of this one: nobody in the argument, nothing
        assert_eq!(get(&s, c, "GetReverseFactionCon", 0.0), Some(0.0));
        assert!(get(&s, c, "GetReverseFactionCon", f64::from(npc)).is_some());
        // SetAllowBeneficial
        assert_eq!(get(&s, npc, "GetAllowBeneficial", 0.0), Some(0.0));
        // IsBeneficialAllowed: a player and an NPC never, an NPC on itself always, until the NPC allows it
        let (cf, nf) = (f64::from(c), f64::from(npc));
        assert_eq!(get(&s, c, "IsBeneficialAllowed", nf), Some(0.0));
        assert_eq!(get(&s, npc, "IsBeneficialAllowed", cf), Some(0.0));
        assert_eq!(get(&s, npc, "IsBeneficialAllowed", nf), Some(1.0));
        assert_eq!(get(&s, c, "IsBeneficialAllowed", 0.0), None, "no target");
        s.quest_mob_set(npc, "SetAllowBeneficial", [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(get(&s, c, "IsBeneficialAllowed", nf), Some(1.0));
        assert_eq!(get(&s, npc, "GetAllowBeneficial", 0.0), Some(1.0));
        // MessageString: the string id and type reach the client
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.quest_mob_op(
            c,
            eq_quest_lua::MobOp::MessageString {
                typ: 13,
                string_id: 1234,
                distance: 0,
            },
        );
        assert!(s.entity.clients[&c].outbox.iter().any(|(op, b)| *op
            == eq_rof2::ops::OP_SimpleMessage
            && b[..4] == 1234u32.to_le_bytes()));
    }

    /// `Mob:GetSkill` for every skill id: a client's value with its item modifier, an NPC's caps by class and level
    #[test]
    fn get_skill_answers_every_skill_with_and_without_an_item_modifier() {
        use eq_formulas::mob::{HIGHEST_SKILL, skill};
        let (mut s, c, npc) = zone_fixture();
        let get =
            |s: &crate::Server, id: u16, sk: i64| s.quest_mob_get(id, "GetSkill", [sk as f64, 0.0]);
        let cl = s.entity.clients.get_mut(&c).unwrap();
        // the profile is packed: fill a copy
        let mut skills: [u32; 100] = std::array::from_fn(|i| i as u32 * 3 + 1);
        // past 16 bits the value is cut; a modified one stops at the top; a modifier of 0 or less changes nothing
        skills[7] = 0x1_0005;
        skills[8] = 60000;
        cl.pp.skills = skills;
        let mods = [
            (0, 10),
            (5, 50),
            (6, -20),
            (8, 50),
            (9, 0),
            (HIGHEST_SKILL, 100),
        ];
        cl.vitals.item.skillmod = mods.into();
        for sk in -1..=101i64 {
            // the modified ones, e.g. skill 5: 16 * 150 / 100
            let modified = [(0, 1), (5, 24), (7, 5), (8, 65535), (77, 464)];
            let plain = if (0..=77).contains(&sk) {
                sk as u32 * 3 + 1
            } else {
                0
            };
            let want = modified.iter().find(|m| m.0 == sk).map_or(plain, |m| m.1);
            assert_eq!(get(&s, c, sk), Some(f64::from(want)), "client skill {sk}");
        }

        let cd = std::sync::Arc::get_mut(&mut s.combat_data).unwrap();
        for level in [3u8, 60] {
            for i in 0..=HIGHEST_SKILL + 1 {
                cd.caps.insert((1, level, i as u8), i as u16 + 100);
            }
        }
        for level in [3u8, 60] {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            (n.class_, n.level) = (1, level);
            for sk in -1..=101i64 {
                let want = match sk as usize {
                    // from the level, not the caps; no dual wield before level 4
                    skill::DOUBLE_ATTACK => {
                        if level == 3 {
                            15
                        } else {
                            250
                        }
                    }
                    skill::DUAL_WIELD if level > 3 => 250,
                    i if i <= HIGHEST_SKILL => i as u32 + 100,
                    _ => 0,
                };
                assert_eq!(
                    get(&s, npc, sk),
                    Some(f64::from(want)),
                    "level {level} npc skill {sk}"
                );
            }
        }
        assert_eq!(get(&s, 60000, 0), None);
    }
}
