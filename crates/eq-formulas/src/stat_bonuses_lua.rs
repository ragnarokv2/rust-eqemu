//! `Lua_StatBonuses` (zone/lua_stat_bonuses.cpp): every getter of the read-only bonus object by its Lua name.
//! An index outside the array answers 0 (the C++ reads out of bounds).

// the field types differ (`as i64` is a no-op for some)
#![allow(clippy::unnecessary_cast)]

use crate::mob::{ALL_SKILLS, StatBonuses};

/// What one getter answers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SbValue {
    I(i64),
    B(bool),
    F(f64),
}

/// The Lua names of the getters.
pub const STAT_BONUS_GETTERS: &[&str] = &[
    "AbsorbMagicAtt",
    "AC",
    "Accuracy",
    "adjusted_casting_skill",
    "AggroRange",
    "AGI",
    "AGICapMod",
    "AlterNPCLevel",
    "Ambidexterity",
    "Amplification",
    "AntiGate",
    "ArcheryDamageModifier",
    "Assassinate",
    "AssassinateLevel",
    "AssistRange",
    "AStacker",
    "ATK",
    "AvoidMeleeChance",
    "AvoidMeleeChanceEffect",
    "BaseMovementSpeed",
    "BerserkSPA",
    "BindWound",
    "BlockBehind",
    "BlockNextSpell",
    "brassMod",
    "BStacker",
    "BuffSlotIncrease",
    "CHA",
    "CHACapMod",
    "ChannelChanceItems",
    "ChannelChanceSpells",
    "CharmBreakChance",
    "Clairvoyance",
    "CombatStability",
    "ConsumeProjectile",
    "Corrup",
    "CorrupCapMod",
    "CR",
    "CRCapMod",
    "CrippBlowChance",
    "CritDmgMod",
    "CriticalDoTChance",
    "CriticalDotDecay",
    "CriticalHealChance",
    "CriticalHealDecay",
    "CriticalHealOverTime",
    "CriticalHitChance",
    "CriticalMend",
    "CriticalRegenDecay",
    "CriticalSpellChance",
    "CStacker",
    "DamageModifier",
    "DamageModifier2",
    "DamageShield",
    "DamageShieldSpellID",
    "DamageShieldType",
    "DeathSave",
    "DelayDeath",
    "DEX",
    "DEXCapMod",
    "DistanceRemoval",
    "DivineAura",
    "DivineSaveChance",
    "DodgeChance",
    "DotCritDmgIncrease",
    "DoTShielding",
    "DoubleAttackChance",
    "DoubleRangedAttack",
    "DoubleRiposte",
    "DoubleSpecialAttack",
    "DR",
    "DRCapMod",
    "DSMitigation",
    "DSMitigationOffHand",
    "DStacker",
    "DualWieldChance",
    "effective_casting_level",
    "EndPercCap",
    "Endurance",
    "EnduranceReduction",
    "EnduranceRegen",
    "extra_xtargets",
    "ExtraAttackChance",
    "FactionModPct",
    "Fearless",
    "FeignedCastOnChance",
    "FinishingBlow",
    "FinishingBlowLvl",
    "FlatMaxHPChange",
    "FlurryChance",
    "FocusEffects",
    "FocusEffectsWorn",
    "ForageAdditionalItems",
    "FR",
    "FRCapMod",
    "FrenziedDevastation",
    "FrontalBackstabChance",
    "FrontalBackstabMinDmg",
    "FrontalStunResist",
    "GiveDoubleAttack",
    "GiveDoubleRiposte",
    "GivePetGroupTarget",
    "GravityEffect",
    "haste",
    "hastetype2",
    "hastetype3",
    "hatemod",
    "HeadShot",
    "HealAmt",
    "HealRate",
    "HeroicAGI",
    "HeroicCHA",
    "HeroicCorrup",
    "HeroicCR",
    "HeroicDEX",
    "HeroicDR",
    "HeroicFR",
    "HeroicINT",
    "HeroicMR",
    "HeroicPR",
    "HeroicSTA",
    "HeroicSTR",
    "HeroicWIS",
    "HitChance",
    "HitChanceEffect",
    "HP",
    "HPPercCap",
    "HPRegen",
    "HPToManaConvert",
    "HSLevel",
    "HundredHands",
    "IllusionPersistence",
    "ImmuneToFlee",
    "ImprovedReclaimEnergy",
    "ImprovedTaunt",
    "IncreaseBlockChance",
    "IncreaseChanceMemwipe",
    "IncreaseRunSpeedCap",
    "inhibitmelee",
    "INT",
    "INTCapMod",
    "IsBlind",
    "IsFeared",
    "ItemATKCap",
    "ItemHPRegenCap",
    "ItemManaRegenCap",
    "LimitToSkill",
    "MagicWeapon",
    "Mana",
    "ManaAbsorbPercentDamage",
    "ManaPercCap",
    "ManaRegen",
    "MasteryofPast",
    "MaxBindWound",
    "MaxHP",
    "MaxHPChange",
    "MeleeLifetap",
    "MeleeMitigation",
    "MeleeMitigationEffect",
    "MeleeRune",
    "MeleeSkillCheck",
    "MeleeSkillCheckSkill",
    "MeleeThresholdGuard",
    "Metabolism",
    "MinDamageModifier",
    "MitigateDotRune",
    "MitigateMeleeRune",
    "MitigateSpellRune",
    "movementspeed",
    "MR",
    "MRCapMod",
    "NegateAttacks",
    "NegateEffects",
    "NegateIfCombat",
    "NoBreakAESneak",
    "OffhandRiposteFail",
    "Packrat",
    "ParryChance",
    "PC_Pet_Flurry",
    "PC_Pet_Rampage",
    "percussionMod",
    "PersistantCasting",
    "PetAvoidance",
    "PetCriticalHit",
    "PetFlurry",
    "PetMaxHP",
    "PetMeleeMitigation",
    "PR",
    "PRCapMod",
    "ProcChance",
    "ProcChanceSPA",
    "RaiseSkillCap",
    "ReduceFallDamage",
    "ReduceTradeskillFail",
    "reflect_chance",
    "ResistFearChance",
    "ResistSpellChance",
    "ReverseDamageShield",
    "ReverseDamageShieldSpellID",
    "ReverseDamageShieldType",
    "RiposteChance",
    "Root",
    "RootBreakChance",
    "SalvageChance",
    "Sanctuary",
    "Screech",
    "SecondaryDmgInc",
    "SeeInvis",
    "SEResist",
    "ShieldBlock",
    "ShieldEquipDmgMod",
    "ShroudofStealth",
    "singingMod",
    "SkillAttackProc",
    "SkillDamageAmount",
    "SkillDamageAmount2",
    "SkillDmgTaken",
    "skillmod",
    "skillmodmax",
    "SkillProc",
    "SkillProcSuccess",
    "SkillReuseTime",
    "SlayUndead",
    "songModCap",
    "SongRange",
    "SpellCritDmgIncNoStack",
    "SpellCritDmgIncrease",
    "SpellDamageShield",
    "SpellDmg",
    "SpellOnDeath",
    "SpellOnKill",
    "SpellProcChance",
    "SpellShield",
    "SpellThresholdGuard",
    "SpellTriggers",
    "STA",
    "STACapMod",
    "STR",
    "STRCapMod",
    "StrikeThrough",
    "stringedMod",
    "StunBashChance",
    "StunResist",
    "TradeSkillMastery",
    "TriggerMeleeThreshold",
    "TriggerOnValueAmount",
    "TriggerSpellThreshold",
    "TripleAttackChance",
    "TripleBackstab",
    "TwoHandBluntBlock",
    "UnfailingDivinity",
    "Vampirism",
    "VoiceGraft",
    "windMod",
    "WIS",
    "WISCapMod",
    "XPRateMod",
];

impl StatBonuses {
    /// A getter by its Lua name; `idx` is the argument of the indexed ones (0 when none).
    pub fn lua_get(&self, name: &str, idx: i64) -> Option<SbValue> {
        use SbValue as V;
        match name {
            "AbsorbMagicAtt" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.absorb_magic_att.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "AC" => Some(V::I(self.ac as i64)),
            "Accuracy" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.accuracy.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "adjusted_casting_skill" => Some(V::I(self.more.adjusted_casting_skill as i64)),
            "AggroRange" => Some(V::F(f64::from(self.aggro_range))),
            "AGI" => Some(V::I(self.agi as i64)),
            "AGICapMod" => Some(V::I(self.agi_cap_mod as i64)),
            "AlterNPCLevel" => Some(V::I(self.more.alter_npc_level as i64)),
            "Ambidexterity" => Some(V::I(self.ambidexterity as i64)),
            "Amplification" => Some(V::I(self.more.amplification as i64)),
            "AntiGate" => Some(V::B(self.more.anti_gate)),
            "ArcheryDamageModifier" => Some(V::I(self.more.archery_damage_modifier as i64)),
            "Assassinate" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.assassinate.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "AssassinateLevel" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.assassinate_level.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "AssistRange" => Some(V::F(f64::from(self.assist_range))),
            "AStacker" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.a_stacker.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "ATK" => Some(V::I(self.atk as i64)),
            "AvoidMeleeChance" => Some(V::I(self.avoid_melee_chance as i64)),
            "AvoidMeleeChanceEffect" => Some(V::I(self.avoid_melee_chance_effect as i64)),
            "BaseMovementSpeed" => Some(V::I(self.more.base_movement_speed as i64)),
            "BerserkSPA" => Some(V::B(self.berserk_spa)),
            "BindWound" => Some(V::I(self.more.bind_wound as i64)),
            "BlockBehind" => Some(V::I(self.block_behind as i64)),
            "BlockNextSpell" => Some(V::B(false)),
            "brassMod" => Some(V::I(self.more.brass_mod as i64)),
            "BStacker" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.b_stacker.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "BuffSlotIncrease" => Some(V::I(self.more.buff_slot_increase as i64)),
            "CHA" => Some(V::I(self.cha as i64)),
            "CHACapMod" => Some(V::I(self.cha_cap_mod as i64)),
            "ChannelChanceItems" => Some(V::I(self.more.channel_chance_items as i64)),
            "ChannelChanceSpells" => Some(V::I(self.more.channel_chance_spells as i64)),
            "CharmBreakChance" => Some(V::I(self.more.charm_break_chance as i64)),
            "Clairvoyance" => Some(V::I(self.clairvoyance as i64)),
            "CombatStability" => Some(V::I(self.combat_stability as i64)),
            "ConsumeProjectile" => Some(V::I(self.more.consume_projectile as i64)),
            "Corrup" => Some(V::I(self.corrup as i64)),
            "CorrupCapMod" => Some(V::I(self.corrup_cap_mod as i64)),
            "CR" => Some(V::I(self.cr as i64)),
            "CRCapMod" => Some(V::I(self.cr_cap_mod as i64)),
            "CrippBlowChance" => Some(V::I(self.cripp_blow_chance as i64)),
            "CritDmgMod" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.crit_dmg_mod.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "CriticalDoTChance" => Some(V::I(self.more.critical_do_t_chance as i64)),
            "CriticalDotDecay" => Some(V::B(self.more.critical_dot_decay)),
            "CriticalHealChance" => Some(V::I(self.more.critical_heal_chance as i64)),
            "CriticalHealDecay" => Some(V::B(self.more.critical_heal_decay)),
            "CriticalHealOverTime" => Some(V::I(self.more.critical_heal_over_time as i64)),
            "CriticalHitChance" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.critical_hit_chance.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "CriticalMend" => Some(V::I(self.more.critical_mend as i64)),
            "CriticalRegenDecay" => Some(V::B(self.more.critical_regen_decay)),
            "CriticalSpellChance" => Some(V::I(self.more.critical_spell_chance as i64)),
            "CStacker" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.c_stacker.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "DamageModifier" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.damage_modifier.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "DamageModifier2" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.damage_modifier2.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "DamageShield" => Some(V::I(self.more.damage_shield as i64)),
            "DamageShieldSpellID" => Some(V::I(self.more.damage_shield_spell_id as i64)),
            "DamageShieldType" => Some(V::I(self.more.damage_shield_type as i64)),
            "DeathSave" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.death_save.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "DelayDeath" => Some(V::I(self.delay_death as i64)),
            "DEX" => Some(V::I(self.dex as i64)),
            "DEXCapMod" => Some(V::I(self.dex_cap_mod as i64)),
            "DistanceRemoval" => Some(V::B(self.distance_removal)),
            "DivineAura" => Some(V::B(self.more.divine_aura)),
            "DivineSaveChance" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.divine_save_chance.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "DodgeChance" => Some(V::I(self.dodge_chance as i64)),
            "DotCritDmgIncrease" => Some(V::I(self.more.dot_crit_dmg_increase as i64)),
            "DoTShielding" => Some(V::I(self.more.do_t_shielding as i64)),
            "DoubleAttackChance" => Some(V::I(self.double_attack_chance as i64)),
            "DoubleRangedAttack" => Some(V::I(self.more.double_ranged_attack as i64)),
            "DoubleRiposte" => Some(V::I(self.more.double_riposte as i64)),
            "DoubleSpecialAttack" => Some(V::I(self.more.double_special_attack as i64)),
            "DR" => Some(V::I(self.dr as i64)),
            "DRCapMod" => Some(V::I(self.dr_cap_mod as i64)),
            "DSMitigation" => Some(V::I(self.more.ds_mitigation as i64)),
            "DSMitigationOffHand" => Some(V::I(self.more.ds_mitigation_off_hand as i64)),
            "DStacker" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.d_stacker.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "DualWieldChance" => Some(V::I(self.dual_wield_chance as i64)),
            "effective_casting_level" => Some(V::I(self.more.effective_casting_level as i64)),
            "EndPercCap" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.end_perc_cap.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "Endurance" => Some(V::I(self.endurance as i64)),
            "EnduranceReduction" => Some(V::I(self.endurance_reduction as i64)),
            "EnduranceRegen" => Some(V::I(self.endurance_regen as i64)),
            "extra_xtargets" => Some(V::I(self.more.extra_xtargets as i64)),
            "ExtraAttackChance" => Some(V::I(i64::from(self.more.extra_attack_chance[0]))),
            "FactionModPct" => Some(V::I(self.more.faction_mod_pct as i64)),
            "Fearless" => Some(V::B(self.fearless)),
            "FeignedCastOnChance" => Some(V::I(self.more.feigned_cast_on_chance as i64)),
            "FinishingBlow" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.finishing_blow.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "FinishingBlowLvl" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.finishing_blow_lvl.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "FlatMaxHPChange" => Some(V::I(self.flat_max_hp_change as i64)),
            "FlurryChance" => Some(V::I(self.flurry_chance as i64)),
            "FocusEffects" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.focus_effects.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "FocusEffectsWorn" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.focus_effects_worn.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "ForageAdditionalItems" => Some(V::I(self.more.forage_additional_items as i64)),
            "FR" => Some(V::I(self.fr as i64)),
            "FRCapMod" => Some(V::I(self.fr_cap_mod as i64)),
            "FrenziedDevastation" => Some(V::I(self.frenzied_devastation as i64)),
            "FrontalBackstabChance" => Some(V::I(self.more.frontal_backstab_chance as i64)),
            "FrontalBackstabMinDmg" => Some(V::B(self.more.frontal_backstab_min_dmg)),
            "FrontalStunResist" => Some(V::I(self.more.frontal_stun_resist as i64)),
            "GiveDoubleAttack" => Some(V::I(self.give_double_attack as i64)),
            "GiveDoubleRiposte" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.give_double_riposte.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "GivePetGroupTarget" => Some(V::B(self.more.give_pet_group_target)),
            "GravityEffect" => Some(V::I(self.more.gravity_effect as i64)),
            "haste" => Some(V::I(self.haste as i64)),
            "hastetype2" => Some(V::I(self.hastetype2 as i64)),
            "hastetype3" => Some(V::I(self.hastetype3 as i64)),
            "hatemod" => Some(V::I(self.hatemod as i64)),
            "HeadShot" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.head_shot.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "HealAmt" => Some(V::I(self.more.heal_amt as i64)),
            "HealRate" => Some(V::I(self.more.heal_rate as i64)),
            "HeroicAGI" => Some(V::I(self.heroic_agi as i64)),
            "HeroicCHA" => Some(V::I(self.heroic_cha as i64)),
            "HeroicCorrup" => Some(V::I(self.more.heroic_corrup as i64)),
            "HeroicCR" => Some(V::I(self.more.heroic_cr as i64)),
            "HeroicDEX" => Some(V::I(self.heroic_dex as i64)),
            "HeroicDR" => Some(V::I(self.more.heroic_dr as i64)),
            "HeroicFR" => Some(V::I(self.more.heroic_fr as i64)),
            "HeroicINT" => Some(V::I(self.more.heroic_int as i64)),
            "HeroicMR" => Some(V::I(self.more.heroic_mr as i64)),
            "HeroicPR" => Some(V::I(self.more.heroic_pr as i64)),
            "HeroicSTA" => Some(V::I(self.more.heroic_sta as i64)),
            "HeroicSTR" => Some(V::I(self.more.heroic_str as i64)),
            "HeroicWIS" => Some(V::I(self.more.heroic_wis as i64)),
            "HitChance" => Some(V::I(self.hit_chance as i64)),
            "HitChanceEffect" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.hit_chance_effect.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "HP" => Some(V::I(self.hp as i64)),
            "HPPercCap" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.hp_perc_cap.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "HPRegen" => Some(V::I(self.hp_regen as i64)),
            "HPToManaConvert" => Some(V::I(self.more.hp_to_mana_convert as i64)),
            "HSLevel" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.hs_level.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "HundredHands" => Some(V::I(self.hundred_hands as i64)),
            "IllusionPersistence" => Some(V::I(self.illusion_persistence as i64)),
            "ImmuneToFlee" => Some(V::B(self.more.immune_to_flee)),
            "ImprovedReclaimEnergy" => Some(V::I(self.more.improved_reclaim_energy as i64)),
            "ImprovedTaunt" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.improved_taunt.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "IncreaseBlockChance" => Some(V::I(self.increase_block_chance as i64)),
            "IncreaseChanceMemwipe" => Some(V::I(self.more.increase_chance_memwipe as i64)),
            "IncreaseRunSpeedCap" => Some(V::I(self.more.increase_run_speed_cap as i64)),
            "inhibitmelee" => Some(V::I(self.inhibitmelee as i64)),
            "INT" => Some(V::I(self.int as i64)),
            "INTCapMod" => Some(V::I(self.int_cap_mod as i64)),
            "IsBlind" => Some(V::B(self.more.is_blind)),
            "IsFeared" => Some(V::B(self.more.is_feared)),
            "ItemATKCap" => Some(V::I(self.more.item_atk_cap as i64)),
            "ItemHPRegenCap" => Some(V::I(self.more.item_hp_regen_cap as i64)),
            "ItemManaRegenCap" => Some(V::I(self.more.item_mana_regen_cap as i64)),
            "LimitToSkill" => Some(V::B(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.limit_to_skill.get(i))
                    .copied()
                    .unwrap_or(false),
            )),
            "MagicWeapon" => Some(V::B(self.more.magic_weapon)),
            "Mana" => Some(V::I(self.mana as i64)),
            "ManaAbsorbPercentDamage" => Some(V::I(self.more.mana_absorb_percent_damage as i64)),
            "ManaPercCap" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.mana_perc_cap.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "ManaRegen" => Some(V::I(self.more.mana_regen as i64)),
            "MasteryofPast" => Some(V::I(self.more.masteryof_past as i64)),
            "MaxBindWound" => Some(V::I(self.more.max_bind_wound as i64)),
            "MaxHP" => Some(V::I(self.percent_max_hp_change as i64)),
            "MaxHPChange" => Some(V::I(self.percent_max_hp_change as i64)),
            "MeleeLifetap" => Some(V::I(self.melee_lifetap as i64)),
            "MeleeMitigation" => Some(V::I(self.more.melee_mitigation as i64)),
            "MeleeMitigationEffect" => Some(V::I(self.melee_mitigation_effect as i64)),
            "MeleeRune" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.melee_rune.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "MeleeSkillCheck" => Some(V::I(self.more.melee_skill_check as i64)),
            "MeleeSkillCheckSkill" => Some(V::I(self.more.melee_skill_check_skill as i64)),
            "MeleeThresholdGuard" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.melee_threshold_guard.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "Metabolism" => Some(V::I(self.more.metabolism as i64)),
            "MinDamageModifier" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.min_damage_modifier.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "MitigateDotRune" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.mitigate_dot_rune.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "MitigateMeleeRune" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.mitigate_melee_rune.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "MitigateSpellRune" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.mitigate_spell_rune.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "movementspeed" => Some(V::I(self.more.movementspeed as i64)),
            "MR" => Some(V::I(self.mr as i64)),
            "MRCapMod" => Some(V::I(self.mr_cap_mod as i64)),
            "NegateAttacks" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.negate_attacks.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "NegateEffects" => Some(V::B(self.negate_effects)),
            "NegateIfCombat" => Some(V::B(self.negate_if_combat)),
            "NoBreakAESneak" => Some(V::I(self.more.no_break_ae_sneak as i64)),
            "OffhandRiposteFail" => Some(V::I(self.offhand_riposte_fail as i64)),
            "Packrat" => Some(V::I(self.more.packrat as i64)),
            "ParryChance" => Some(V::I(self.parry_chance as i64)),
            "PC_Pet_Flurry" => Some(V::I(self.more.pc_pet_flurry as i64)),
            "PC_Pet_Rampage" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.pc_pet_rampage.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "percussionMod" => Some(V::I(self.more.percussion_mod as i64)),
            "PersistantCasting" => Some(V::I(self.more.persistant_casting as i64)),
            "PetAvoidance" => Some(V::I(self.more.pet_avoidance as i64)),
            "PetCriticalHit" => Some(V::I(self.more.pet_critical_hit as i64)),
            "PetFlurry" => Some(V::I(self.more.pet_flurry as i64)),
            "PetMaxHP" => Some(V::I(self.more.pet_max_hp as i64)),
            "PetMeleeMitigation" => Some(V::I(self.more.pet_melee_mitigation as i64)),
            "PR" => Some(V::I(self.pr as i64)),
            "PRCapMod" => Some(V::I(self.pr_cap_mod as i64)),
            "ProcChance" => Some(V::I(self.more.proc_chance as i64)),
            "ProcChanceSPA" => Some(V::I(self.proc_chance_spa as i64)),
            "RaiseSkillCap" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.raise_skill_cap.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "ReduceFallDamage" => Some(V::I(self.more.reduce_fall_damage as i64)),
            "ReduceTradeskillFail" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.reduce_tradeskill_fail.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "reflect_chance" => Some(V::I(i64::from(self.reflect[0]))),
            "ResistFearChance" => Some(V::I(self.resist_fear_chance as i64)),
            "ResistSpellChance" => Some(V::I(self.resist_spell_chance as i64)),
            "ReverseDamageShield" => Some(V::I(self.more.reverse_damage_shield as i64)),
            "ReverseDamageShieldSpellID" => {
                Some(V::I(self.more.reverse_damage_shield_spell_id as i64))
            }
            "ReverseDamageShieldType" => Some(V::I(self.more.reverse_damage_shield_type as i64)),
            "RiposteChance" => Some(V::I(self.riposte_chance as i64)),
            "Root" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.root.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "RootBreakChance" => Some(V::I(self.more.root_break_chance as i64)),
            "SalvageChance" => Some(V::I(self.more.salvage_chance as i64)),
            "Sanctuary" => Some(V::B(self.more.sanctuary)),
            "Screech" => Some(V::I(self.more.screech as i64)),
            "SecondaryDmgInc" => Some(V::B(self.more.secondary_dmg_inc)),
            "SeeInvis" => Some(V::I(self.see_invis as i64)),
            "SEResist" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.se_resist.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "ShieldBlock" => Some(V::I(self.shield_block as i64)),
            "ShieldEquipDmgMod" => Some(V::I(self.more.shield_equip_dmg_mod as i64)),
            "ShroudofStealth" => Some(V::B(self.more.shroudof_stealth)),
            "singingMod" => Some(V::I(self.more.singing_mod as i64)),
            "SkillAttackProc" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.skill_attack_proc.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "SkillDamageAmount" => Some(V::I(match idx {
                -1 => i64::from(self.skill_damage_amount[ALL_SKILLS]),
                0..=77 => i64::from(self.skill_damage_amount[idx as usize]),
                _ => 0,
            })),
            "SkillDamageAmount2" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.skill_damage_amount2.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "SkillDmgTaken" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.skill_dmg_taken.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "skillmod" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.skillmod.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "skillmodmax" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.skillmodmax.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "SkillProc" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.skill_proc.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "SkillProcSuccess" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.skill_proc_success.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "SkillReuseTime" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.skill_reuse_time.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "SlayUndead" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.slay_undead.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "songModCap" => Some(V::I(self.more.song_mod_cap as i64)),
            "SongRange" => Some(V::I(self.more.song_range as i64)),
            "SpellCritDmgIncNoStack" => Some(V::I(self.more.spell_crit_dmg_inc_no_stack as i64)),
            "SpellCritDmgIncrease" => Some(V::I(self.more.spell_crit_dmg_increase as i64)),
            "SpellDamageShield" => Some(V::I(self.more.spell_damage_shield as i64)),
            "SpellDmg" => Some(V::I(self.more.spell_dmg as i64)),
            "SpellOnDeath" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.spell_on_death.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "SpellOnKill" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.spell_on_kill.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "SpellProcChance" => Some(V::I(self.more.spell_proc_chance as i64)),
            "SpellShield" => Some(V::I(self.more.spell_shield as i64)),
            "SpellThresholdGuard" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.spell_threshold_guard.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "SpellTriggers" => Some(V::I(
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.more.spell_triggers.get(i))
                    .map_or(0, |&v| v as i64),
            )),
            "STA" => Some(V::I(self.sta as i64)),
            "STACapMod" => Some(V::I(self.sta_cap_mod as i64)),
            "STR" => Some(V::I(self.str as i64)),
            "STRCapMod" => Some(V::I(self.str_cap_mod as i64)),
            "StrikeThrough" => Some(V::I(self.strike_through as i64)),
            "stringedMod" => Some(V::I(self.more.stringed_mod as i64)),
            "StunBashChance" => Some(V::I(self.more.stun_bash_chance as i64)),
            "StunResist" => Some(V::I(self.more.stun_resist as i64)),
            "TradeSkillMastery" => Some(V::I(self.more.trade_skill_mastery as i64)),
            "TriggerMeleeThreshold" => Some(V::B(self.more.trigger_melee_threshold)),
            "TriggerOnValueAmount" => Some(V::B(self.more.trigger_on_cast_requirement)),
            "TriggerSpellThreshold" => Some(V::B(self.more.trigger_spell_threshold)),
            "TripleAttackChance" => Some(V::I(self.triple_attack_chance as i64)),
            "TripleBackstab" => Some(V::I(self.more.triple_backstab as i64)),
            "TwoHandBluntBlock" => Some(V::I(self.two_hand_blunt_block as i64)),
            "UnfailingDivinity" => Some(V::I(self.more.unfailing_divinity as i64)),
            "Vampirism" => Some(V::I(self.vampirism as i64)),
            "VoiceGraft" => Some(V::I(self.more.voice_graft as i64)),
            "windMod" => Some(V::I(self.more.wind_mod as i64)),
            "WIS" => Some(V::I(self.wis as i64)),
            "WISCapMod" => Some(V::I(self.wis_cap_mod as i64)),
            "XPRateMod" => Some(V::I(self.xp_rate_mod as i64)),
            _ => None,
        }
    }
}
