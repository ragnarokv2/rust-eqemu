//! The inputs a formula reads from a mob: the values of its getters (`GetLevel()`, `GetSTR()`, ...) and
//! its three `StatBonuses` (zone/common.h). The zone fills one of these from its entity; the formulas
//! never reach back into the zone.

use crate::Formulas;
use crate::input::input_struct;

/// `EQ::skills::SkillCount`
pub const SKILL_COUNT: usize = 78;
/// `EQ::skills::HIGHEST_SKILL`; bonus arrays have `HIGHEST_SKILL + 2` slots, the last one is "all skills".
pub const HIGHEST_SKILL: usize = 77;
/// The "all skills" slot of a bonus array (`HIGHEST_SKILL + 1`).
pub const ALL_SKILLS: usize = HIGHEST_SKILL + 1;
const SK: usize = HIGHEST_SKILL + 2;

/// `EQ::skills::SkillType` values (common/skills.h) the formulas name.
pub mod skill {
    pub const ONE_HAND_BLUNT: usize = 0;
    pub const ONE_HAND_SLASHING: usize = 1;
    pub const TWO_HAND_BLUNT: usize = 2;
    pub const TWO_HAND_SLASHING: usize = 3;
    pub const ARCHERY: usize = 7;
    pub const BACKSTAB: usize = 8;
    pub const BLOCK: usize = 11;
    pub const CHANNELING: usize = 13;
    pub const DEFENSE: usize = 15;
    pub const DODGE: usize = 19;
    pub const DOUBLE_ATTACK: usize = 20;
    pub const DUAL_WIELD: usize = 22;
    pub const HAND_TO_HAND: usize = 28;
    pub const OFFENSE: usize = 33;
    pub const PARRY: usize = 34;
    pub const ONE_HAND_PIERCING: usize = 36;
    pub const RIPOSTE: usize = 37;
    pub const THROWING: usize = 51;
    pub const FRENZY: usize = 74;
    pub const TRIPLE_ATTACK: usize = 76;
    pub const TWO_HAND_PIERCING: usize = 77;
}

/// `Class::` ids (common/classes.h).
pub mod class {
    pub const NONE: u8 = 0;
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

/// `SpecialAbility::` ids (common/emu_constants.h).
pub mod special {
    pub const STUN_IMMUNITY: usize = 15;
    pub const ASSASSINATE_IMMUNITY: usize = 54;
    pub const HEADSHOT_IMMUNITY: usize = 55;
    pub const MAGIC_IMMUNITY: usize = 20;
    pub const CASTING_FROM_RANGE_IMMUNITY: usize = 26;
    pub const CASTING_RESIST_DIFFICULTY: usize = 43;
    pub const COUNTER_AVOID_DAMAGE: usize = 44;
    pub const MODIFY_AVOID_DAMAGE: usize = 51;
    /// `SpecialAbility::Max`
    pub const MAX: usize = 58;
    /// `SpecialAbility::MaxParameters`
    pub const MAX_PARAMETERS: usize = 9;
}

input_struct! {
    /// `StatBonuses` (zone/common.h): the fields the ported formulas read, same types.
    pub struct StatBonuses {
        "AC" ac: i32 = 0,
        "ATK" atk: i32 = 0,
        "HeroicDEX" heroic_dex: i32 = 0,
        "HeroicAGI" heroic_agi: i32 = 0,
        "haste" haste: i32 = 0,
        "hastetype2" hastetype2: i32 = 0,
        "hastetype3" hastetype3: i32 = 0,
        "inhibitmelee" inhibitmelee: i32 = 0,
        "increase_archery" increase_archery: i32 = 0,
        "StrikeThrough" strike_through: i32 = 0,
        "CriticalHitChance" critical_hit_chance: [i32; SK] = [0; SK],
        "DamageModifier" damage_modifier: [i32; SK] = [0; SK],
        "DamageModifier2" damage_modifier2: [i32; SK] = [0; SK],
        "DamageModifier3" damage_modifier3: [i32; SK] = [0; SK],
        "MinDamageModifier" min_damage_modifier: [i32; SK] = [0; SK],
        "SkillDamageAmount" skill_damage_amount: [i32; SK] = [0; SK],
        "SkillDamageAmount2" skill_damage_amount2: [i32; SK] = [0; SK],
        "SkillDmgTaken" skill_dmg_taken: [i32; SK] = [0; SK],
        "MeleeMitigationEffect" melee_mitigation_effect: i32 = 0,
        "CrippBlowChance" cripp_blow_chance: i32 = 0,
        "AvoidMeleeChance" avoid_melee_chance: i32 = 0,
        "AvoidMeleeChanceEffect" avoid_melee_chance_effect: i32 = 0,
        "RiposteChance" riposte_chance: i32 = 0,
        "DodgeChance" dodge_chance: i32 = 0,
        "ParryChance" parry_chance: i32 = 0,
        "DualWieldChance" dual_wield_chance: i32 = 0,
        "DoubleAttackChance" double_attack_chance: i32 = 0,
        "TripleAttackChance" triple_attack_chance: i32 = 0,
        "ResistSpellChance" resist_spell_chance: i32 = 0,
        "ResistFearChance" resist_fear_chance: i32 = 0,
        "Fearless" fearless: bool = false,
        "HitChance" hit_chance: i32 = 0,
        "HitChanceEffect" hit_chance_effect: [i32; SK] = [0; SK],
        "Accuracy" accuracy: [i32; SK] = [0; SK],
        "CritDmgMod" crit_dmg_mod: [i32; SK] = [0; SK],
        "CritDmgModNoStack" crit_dmg_mod_no_stack: [i32; SK] = [0; SK],
        "TwoHandBluntBlock" two_hand_blunt_block: i32 = 0,
        "IncreaseBlockChance" increase_block_chance: i32 = 0,
        "ShieldBlock" shield_block: i32 = 0,
        "BlockBehind" block_behind: i32 = 0,
        "BerserkSPA" berserk_spa: bool = false,
        "Attack_Accuracy_Max_Percent" attack_accuracy_max_percent: i32 = 0,
        "AC_Mitigation_Max_Percent" ac_mitigation_max_percent: i32 = 0,
        "AC_Avoidance_Max_Percent" ac_avoidance_max_percent: i32 = 0,
        "GiveDoubleAttack" give_double_attack: u32 = 0,
        /// `[SLAYUNDEAD_DMG_MOD, SLAYUNDEAD_RATE_MOD]`
        "SlayUndead" slay_undead: [i32; 2] = [0; 2],
        "CombatStability" combat_stability: i32 = 0,
        "Ambidexterity" ambidexterity: i32 = 0,
        "OffhandRiposteFail" offhand_riposte_fail: i32 = 0,
        /// `[FINISHING_EFFECT_PROC_CHANCE, FINISHING_EFFECT_DMG]`
        "FinishingBlow" finishing_blow: [i32; 2] = [0; 2],
        /// `[FINISHING_EFFECT_LEVEL_MAX, FINISHING_BLOW_LEVEL_HP_RATIO]`
        "FinishingBlowLvl" finishing_blow_lvl: [u32; 2] = [0; 2],
        "IllusionPersistence" illusion_persistence: i32 = 0,
        "Pet_Crit_Melee_Damage_Pct_Owner" pet_crit_melee_damage_pct_owner: i32 = 0,
        "heroic_str_shield_ac" heroic_str_shield_ac: i32 = 0,
        "heroic_agi_avoidance" heroic_agi_avoidance: i32 = 0,
        "heroic_str_melee_damage" heroic_str_melee_damage: i32 = 0,
        "heroic_dex_ranged_damage" heroic_dex_ranged_damage: i32 = 0,
        /// pairs of (spell effect id, resist chance)
        "SEResist" se_resist: [i32; 24] = [0; 24],
        "Clairvoyance" clairvoyance: i32 = 0,
        "FrenziedDevastation" frenzied_devastation: i32 = 0,
        "HeroicCHA" heroic_cha: i32 = 0,
        "STR" str: i32 = 0,
        "STA" sta: i32 = 0,
        "DEX" dex: i32 = 0,
        "AGI" agi: i32 = 0,
        "INT" int: i32 = 0,
        "WIS" wis: i32 = 0,
        "CHA" cha: i32 = 0,
        "MR" mr: i32 = 0,
        "FR" fr: i32 = 0,
        "CR" cr: i32 = 0,
        "PR" pr: i32 = 0,
        "DR" dr: i32 = 0,
        "Corrup" corrup: i32 = 0,
        "STRCapMod" str_cap_mod: i32 = 0,
        "STACapMod" sta_cap_mod: i32 = 0,
        "DEXCapMod" dex_cap_mod: i32 = 0,
        "AGICapMod" agi_cap_mod: i32 = 0,
        "INTCapMod" int_cap_mod: i32 = 0,
        "WISCapMod" wis_cap_mod: i32 = 0,
        "CHACapMod" cha_cap_mod: i32 = 0,
        "MRCapMod" mr_cap_mod: i32 = 0,
        "FRCapMod" fr_cap_mod: i32 = 0,
        "CRCapMod" cr_cap_mod: i32 = 0,
        "PRCapMod" pr_cap_mod: i32 = 0,
        "DRCapMod" dr_cap_mod: i32 = 0,
        "CorrupCapMod" corrup_cap_mod: i32 = 0,
        "HP" hp: i64 = 0,
        "Mana" mana: i64 = 0,
        "Endurance" endurance: i64 = 0,
        "hatemod" hatemod: i32 = 0,
        "hunger" hunger: bool = false,
        "HundredHands" hundred_hands: i32 = 0,
        "MeleeLifetap" melee_lifetap: i32 = 0,
        "Vampirism" vampirism: i32 = 0,
        "ProcChanceSPA" proc_chance_spa: i32 = 0,
        "FlurryChance" flurry_chance: i32 = 0,
        /// the instrument mods (tenths of a percent): `singingMod`, `brassMod`, `stringedMod`,
        /// `percussionMod`, `windMod`, SE_Amplification 118 and SE_SongModCap 261
        "singingMod" singing_mod: i32 = 0,
        "brassMod" brass_mod: i32 = 0,
        "stringedMod" stringed_mod: i32 = 0,
        "percussionMod" percussion_mod: i32 = 0,
        "windMod" wind_mod: i32 = 0,
        "Amplification" amplification: i32 = 0,
        "songModCap" song_mod_cap: i32 = 0,
        /// SE_SpellProcChance 250: the chance of the buff procs (`TrySpellProc`)
        "SpellProcChance" spell_proc_chance: i32 = 0,
        /// `ExtraAttackChance[EXTRA_ATTACK_CHANCE, EXTRA_ATTACK_NUM_ATKS]` (SE 266, two handed primary), the
        /// `Primary` (498, one handed primary) and `Secondary` (499) forms
        "ExtraAttackChance" extra_attack_chance: [i32; 2] = [0; 2],
        "ExtraAttackChancePrimary" extra_attack_chance_primary: [i32; 2] = [0; 2],
        "ExtraAttackChanceSecondary" extra_attack_chance_secondary: [i32; 2] = [0; 2],
        "HPRegen" hp_regen: i64 = 0,
        "EnduranceRegen" endurance_regen: i64 = 0,
        "PercentMaxHPChange" percent_max_hp_change: i64 = 0,
        "FlatMaxHPChange" flat_max_hp_change: i64 = 0,
        "heroic_max_hp" heroic_max_hp: i64 = 0,
        "heroic_max_mana" heroic_max_mana: i64 = 0,
        "heroic_max_end" heroic_max_end: i64 = 0,
        "heroic_hp_regen" heroic_hp_regen: i64 = 0,
        "heroic_mana_regen" heroic_mana_regen: i64 = 0,
        /// `[RESOURCE_PERCENT_CAP, RESOURCE_AMOUNT_CAP]`
        "HPPercCap" hp_perc_cap: [i32; 2] = [0; 2],
        "ManaPercCap" mana_perc_cap: [i32; 2] = [0; 2],
        "EndPercCap" end_perc_cap: [i32; 2] = [0; 2],
        /// `SpellEffect::ChangeFrenzyRad` (the buff's aggro range, -1 for none)
        "AggroRange" aggro_range: f32 = -1.0,
        /// `SpellEffect::Harmony` (the buff's assist range, -1 for none)
        "AssistRange" assist_range: f32 = -1.0,
        /// `[REFLECT_CHANCE, REFLECT_RESISTANCE_MOD, REFLECT_DMG_EFFECTIVENESS]`
        "reflect" reflect: [i32; 3] = [0; 3],
        "EnduranceReduction" endurance_reduction: i64 = 0,
        "invisibility" invisibility: i32 = 0,
        "invisibility_verse_undead" invisibility_verse_undead: i32 = 0,
        "invisibility_verse_animal" invisibility_verse_animal: i32 = 0,
        "SeeInvis" see_invis: i32 = 0,
        "NegateIfCombat" negate_if_combat: bool = false,
        "NegateEffects" negate_effects: bool = false,
        "DistanceRemoval" distance_removal: bool = false,
        /// `SpellEffect::PercentXPIncrease`: the best one counts
        "XPRateMod" xp_rate_mod: i32 = 0,
        /// `SpellEffect::AdditionalAura` / `IncreaseTrapCount`: the best one counts
        "aura_slots" aura_slots: i32 = 0,
        /// `[DIVINE_SAVE_CHANCE, DIVINE_SAVE_SPELL_TRIGGER_ID]`
        "DivineSaveChance" divine_save_chance: [i32; 2] = [0; 2],
        /// `[DEATH_SAVE_TYPE, DEATH_SAVE_BUFFSLOT, DEATH_SAVE_MIN_LEVEL_FOR_HEAL, DEATH_SAVE_HEAL_AMT]`
        "DeathSave" death_save: [i32; 4] = [0; 4],
        "DelayDeath" delay_death: i32 = 0,
        /// `SpellOnKill[MAX_SPELL_TRIGGER * 3]`: (spell, chance, minimum level of the kill) of SE_ProcOnKillShot (360)
        "SpellOnKill" spell_on_kill: [i32; 36] = [0; 36],
        /// `SpellOnDeath[MAX_SPELL_TRIGGER * 2]`: (spell, chance) of SE_SpellOnDeath (361)
        "SpellOnDeath" spell_on_death: [i32; 24] = [0; 24],
        /// `[BUFFSTACKER_EXISTS, BUFFSTACKER_VALUE]` of SE_AStacker .. SE_DStacker (446 - 449)
        "AStacker" a_stacker: [i32; 2] = [0; 2],
        "BStacker" b_stacker: [i32; 2] = [0; 2],
        "CStacker" c_stacker: [i32; 2] = [0; 2],
        "DStacker" d_stacker: [i32; 2] = [0; 2],
        "trap_slots" trap_slots: i32 = 0,
        /// `MAX_SKILL_PROCS` (4) spell ids of `SkillProcAttempt` (`SkillProc`) and `SkillProcSuccess`
        "SkillProc" skill_proc: [u32; 4] = [0; 4],
        "SkillProcSuccess" skill_proc_success: [u32; 4] = [0; 4],
        /// the rest of the C++ struct for `Lua_StatBonuses`, kept apart (boxed) so the three bonus sets of a
        /// `Mob` stay small: the fields no ported formula reads, and no ported effect writes, yet
        "more" more: Box<StatBonusesMore> = Box::default(),
    }
}

input_struct! {
    /// The `StatBonuses` fields only `Lua_StatBonuses` reads (see `StatBonuses::more`). A field a ported
    /// effect starts to write moves up to `StatBonuses`.
    pub struct StatBonusesMore {
        "AbsorbMagicAtt" absorb_magic_att: [u32; 2] = [0; 2],
        "adjusted_casting_skill" adjusted_casting_skill: i32 = 0,
        "AlterNPCLevel" alter_npc_level: i32 = 0,
        "Amplification" amplification: u32 = 0,
        "AntiGate" anti_gate: bool = false,
        "ArcheryDamageModifier" archery_damage_modifier: u32 = 0,
        "Assassinate" assassinate: [u32; 2] = [0; 2],
        "AssassinateLevel" assassinate_level: [u8; 2] = [0; 2],
        "BaseMovementSpeed" base_movement_speed: i8 = 0,
        "BindWound" bind_wound: i32 = 0,
        "brassMod" brass_mod: u32 = 0,
        "BuffSlotIncrease" buff_slot_increase: u8 = 0,
        "ChannelChanceItems" channel_chance_items: i32 = 0,
        "ChannelChanceSpells" channel_chance_spells: i32 = 0,
        "CharmBreakChance" charm_break_chance: i32 = 0,
        "ConsumeProjectile" consume_projectile: u8 = 0,
        "CriticalDoTChance" critical_do_t_chance: i32 = 0,
        "CriticalDotDecay" critical_dot_decay: bool = false,
        "CriticalHealChance" critical_heal_chance: i32 = 0,
        "CriticalHealDecay" critical_heal_decay: bool = false,
        "CriticalHealOverTime" critical_heal_over_time: i32 = 0,
        "CriticalMend" critical_mend: i8 = 0,
        "CriticalRegenDecay" critical_regen_decay: bool = false,
        "CriticalSpellChance" critical_spell_chance: i32 = 0,
        "DamageShield" damage_shield: i32 = 0,
        "DamageShieldSpellID" damage_shield_spell_id: u16 = 0,
        "DamageShieldType" damage_shield_type: u8 = 0,
        "DivineAura" divine_aura: bool = false,
        "DotCritDmgIncrease" dot_crit_dmg_increase: i32 = 0,
        "DoTShielding" do_t_shielding: i32 = 0,
        "DoubleRangedAttack" double_ranged_attack: i32 = 0,
        "DoubleRiposte" double_riposte: i32 = 0,
        "DoubleSpecialAttack" double_special_attack: i32 = 0,
        "DSMitigation" ds_mitigation: i32 = 0,
        "DSMitigationOffHand" ds_mitigation_off_hand: i32 = 0,
        "effective_casting_level" effective_casting_level: i32 = 0,
        "extra_xtargets" extra_xtargets: u16 = 0,
        "ExtraAttackChance" extra_attack_chance: [i32; 2] = [0; 2],
        "ShieldTargetSpa" shield_target_spa: [i32; 2] = [0; 2],
        "Melee_Damage_Position_Mod" melee_damage_position_mod: [i32; 2] = [0; 2],
        "Melee_Damage_Position_Amt" melee_damage_position_amt: [i32; 2] = [0; 2],
        "Damage_Taken_Position_Mod" damage_taken_position_mod: [i32; 2] = [0; 2],
        "Damage_Taken_Position_Amt" damage_taken_position_amt: [i32; 2] = [0; 2],
        "FactionModPct" faction_mod_pct: i32 = 0,
        "FeignedCastOnChance" feigned_cast_on_chance: i16 = 0,
        "FocusEffects" focus_effects: [i32; 45] = [0; 45],
        "FocusEffectsWorn" focus_effects_worn: [i16; 45] = [0; 45],
        "ForageAdditionalItems" forage_additional_items: u8 = 0,
        "FrontalBackstabChance" frontal_backstab_chance: u8 = 0,
        "FrontalBackstabMinDmg" frontal_backstab_min_dmg: bool = false,
        "FrontalStunResist" frontal_stun_resist: u8 = 0,
        "GiveDoubleRiposte" give_double_riposte: [i32; 3] = [0; 3],
        "GivePetGroupTarget" give_pet_group_target: bool = false,
        "GravityEffect" gravity_effect: i32 = 0,
        "HeadShot" head_shot: [u32; 2] = [0; 2],
        "HealAmt" heal_amt: i32 = 0,
        "HealRate" heal_rate: i32 = 0,
        "HeroicCorrup" heroic_corrup: i32 = 0,
        "HeroicCR" heroic_cr: i32 = 0,
        "HeroicDR" heroic_dr: i32 = 0,
        "HeroicFR" heroic_fr: i32 = 0,
        "HeroicINT" heroic_int: i32 = 0,
        "HeroicMR" heroic_mr: i32 = 0,
        "HeroicPR" heroic_pr: i32 = 0,
        "HeroicSTA" heroic_sta: i32 = 0,
        "HeroicSTR" heroic_str: i32 = 0,
        "HeroicWIS" heroic_wis: i32 = 0,
        "HPToManaConvert" hp_to_mana_convert: u32 = 0,
        "HSLevel" hs_level: [u8; 2] = [0; 2],
        "ImmuneToFlee" immune_to_flee: bool = false,
        "ImprovedReclaimEnergy" improved_reclaim_energy: i32 = 0,
        "ImprovedTaunt" improved_taunt: [i32; 3] = [0; 3],
        "IncreaseChanceMemwipe" increase_chance_memwipe: i8 = 0,
        "IncreaseRunSpeedCap" increase_run_speed_cap: u8 = 0,
        "IsBlind" is_blind: bool = false,
        "IsFeared" is_feared: bool = false,
        "ItemATKCap" item_atk_cap: i32 = 0,
        "ItemHPRegenCap" item_hp_regen_cap: i32 = 0,
        "ItemManaRegenCap" item_mana_regen_cap: u32 = 0,
        "ItemEnduranceRegenCap" item_endurance_regen_cap: i32 = 0,
        "DoubleMeleeRound" double_melee_round: [i32; 2] = [0; 2],
        "LimitToSkill" limit_to_skill: [bool; SK + 1] = [false; SK + 1],
        "MagicWeapon" magic_weapon: bool = false,
        "ManaAbsorbPercentDamage" mana_absorb_percent_damage: u32 = 0,
        "ManaRegen" mana_regen: i64 = 0,
        "MasteryofPast" masteryof_past: u8 = 0,
        "MaxBindWound" max_bind_wound: i32 = 0,
        "MeleeMitigation" melee_mitigation: i32 = 0,
        "MeleeRune" melee_rune: [u32; 2] = [0; 2],
        "MeleeSkillCheck" melee_skill_check: i32 = 0,
        "MeleeSkillCheckSkill" melee_skill_check_skill: u8 = 0,
        "MeleeThresholdGuard" melee_threshold_guard: [u32; 3] = [0; 3],
        "Metabolism" metabolism: i32 = 0,
        "MitigateDotRune" mitigate_dot_rune: [u32; 4] = [0; 4],
        "MitigateMeleeRune" mitigate_melee_rune: [u32; 4] = [0; 4],
        "MitigateSpellRune" mitigate_spell_rune: [u32; 4] = [0; 4],
        "movementspeed" movementspeed: i32 = 0,
        "NegateAttacks" negate_attacks: [u32; 3] = [0; 3],
        "NoBreakAESneak" no_break_ae_sneak: i16 = 0,
        "Packrat" packrat: i8 = 0,
        "PC_Pet_Flurry" pc_pet_flurry: u32 = 0,
        "PC_Pet_Rampage" pc_pet_rampage: [u32; 2] = [0; 2],
        "percussionMod" percussion_mod: u32 = 0,
        "PersistantCasting" persistant_casting: u32 = 0,
        "PetAvoidance" pet_avoidance: i32 = 0,
        "PetCriticalHit" pet_critical_hit: i32 = 0,
        "PetFlurry" pet_flurry: i32 = 0,
        "PetMaxHP" pet_max_hp: i32 = 0,
        "PetMeleeMitigation" pet_melee_mitigation: i32 = 0,
        "ProcChance" proc_chance: i32 = 0,
        "RaiseSkillCap" raise_skill_cap: [u32; SK - 1] = [0; SK - 1],
        "ReduceFallDamage" reduce_fall_damage: u16 = 0,
        "ReduceTradeskillFail" reduce_tradeskill_fail: [i32; SK - 1] = [0; SK - 1],
        "ReverseDamageShield" reverse_damage_shield: i32 = 0,
        "ReverseDamageShieldSpellID" reverse_damage_shield_spell_id: u16 = 0,
        "ReverseDamageShieldType" reverse_damage_shield_type: u8 = 0,
        "Root" root: [i8; 2] = [0; 2],
        "RootBreakChance" root_break_chance: i32 = 0,
        "SalvageChance" salvage_chance: u8 = 0,
        "Sanctuary" sanctuary: bool = false,
        "Screech" screech: i8 = 0,
        "SecondaryDmgInc" secondary_dmg_inc: bool = false,
        "ShieldEquipDmgMod" shield_equip_dmg_mod: i32 = 0,
        "ShroudofStealth" shroudof_stealth: bool = false,
        "singingMod" singing_mod: u32 = 0,
        "SkillAttackProc" skill_attack_proc: [i32; 36] = [0; 36],
        "skillmod" skillmod: [i32; SK - 1] = [0; SK - 1],
        "skillmodmax" skillmodmax: [i32; SK - 1] = [0; SK - 1],
        "SkillReuseTime" skill_reuse_time: [i32; SK - 1] = [0; SK - 1],
        "songModCap" song_mod_cap: u32 = 0,
        "SongRange" song_range: i32 = 0,
        "SpellCritDmgIncNoStack" spell_crit_dmg_inc_no_stack: i32 = 0,
        "SpellCritDmgIncrease" spell_crit_dmg_increase: i32 = 0,
        "SpellDamageShield" spell_damage_shield: i32 = 0,
        "SpellDmg" spell_dmg: i32 = 0,
        "SpellProcChance" spell_proc_chance: i32 = 0,
        "SpellShield" spell_shield: i32 = 0,
        "SpellThresholdGuard" spell_threshold_guard: [u32; 3] = [0; 3],
        "SpellTriggers" spell_triggers: [u32; 12] = [0; 12],
        "stringedMod" stringed_mod: u32 = 0,
        "StunBashChance" stun_bash_chance: i8 = 0,
        "StunResist" stun_resist: i32 = 0,
        "TradeSkillMastery" trade_skill_mastery: u8 = 0,
        "TriggerMeleeThreshold" trigger_melee_threshold: bool = false,
        "TriggerOnCastRequirement" trigger_on_cast_requirement: bool = false,
        "TriggerSpellThreshold" trigger_spell_threshold: bool = false,
        "TripleBackstab" triple_backstab: u8 = 0,
        "UnfailingDivinity" unfailing_divinity: i32 = 0,
        "VoiceGraft" voice_graft: u32 = 0,
        "windMod" wind_mod: u32 = 0,
    }
}

input_struct! {
    /// The equipped shield as ACSum reads it (`GetItemRecommendedLevel(true)`, `GetItemArmorClass(true)`).
    pub struct ShieldItem {
        "rec_level" rec_level: i32 = 0,
        "ac" ac: i32 = 0,
    }
}

input_struct! {
    /// `m_pp` base stats (the player profile).
    pub struct PpStats {
        "STR" str: u32 = 0,
        "STA" sta: u32 = 0,
        "DEX" dex: u32 = 0,
        "AGI" agi: u32 = 0,
        "INT" int: u32 = 0,
        "WIS" wis: u32 = 0,
        "CHA" cha: u32 = 0,
    }
}

input_struct! {
    /// One mob as the formulas see it. Values are what the zone's getters return for it.
    pub struct Mob {
        "level" level: u8 = 1,
        "class_" class: u8 = 1,
        "gender" gender: u8 = 0,
        "race" race: u16 = 1,
        "bodytype" bodytype: u8 = 1,
        "is_client" is_client: bool = false,
        "is_npc" is_npc: bool = false,
        "is_bot" is_bot: bool = false,
        /// `Bot::GetActSpellDuration`: the percent that Spell Casting Reinforcement (and its Mastery) add to a beneficial
        /// spell's duration, and the tics Mesmerization Mastery adds to a mesmerize spell: worked out by the zone for the
        /// spell asked about
        "bot_aa_dur_increase" bot_aa_dur_increase: i32 = 0,
        "bot_aa_dur_tics" bot_aa_dur_tics: i32 = 0,
        "is_merc" is_merc: bool = false,
        "is_pet" is_pet: bool = false,
        "is_temp_pet" is_temp_pet: bool = false,
        /// `IsPetOwnerClient()`
        "pet_owner_client" pet_owner_client: bool = false,
        /// `IsPetOwnerBot()`
        "pet_owner_bot" pet_owner_bot: bool = false,
        /// `GetSkill(n)`
        "skill" skill: [u16; SKILL_COUNT + 1] = [0; SKILL_COUNT + 1],
        /// `Client::HasSkill(n)`
        "has_skill" has_skill: [bool; SKILL_COUNT + 1] = [false; SKILL_COUNT + 1],
        "STR" str: i32 = 0,
        "STA" sta: i32 = 0,
        "DEX" dex: i32 = 0,
        "AGI" agi: i32 = 0,
        "INT" int: i32 = 0,
        "WIS" wis: i32 = 0,
        "CHA" cha: i32 = 0,
        /// `GetATK()`
        "ATK" atk: i32 = 0,
        "heroic_str" heroic_str: i32 = 0,
        "heroic_agi" heroic_agi: i32 = 0,
        "heroic_dex" heroic_dex: i32 = 0,
        "intoxication" intoxication: i32 = 0,
        "berserk" berserk: bool = false,
        "sitting" sitting: bool = false,
        "enraged" enraged: bool = false,
        /// `GetSpecialAbility(n)`
        "special" special: [i32; special::MAX] = [0; special::MAX],
        /// `GetSpecialAbilityParam(n, p)`
        "special_param" special_param: [[i32; special::MAX_PARAMETERS]; special::MAX] = [[0; special::MAX_PARAMETERS]; special::MAX],
        "accuracy_rating" accuracy_rating: i32 = 0,
        "avoidance_rating" avoidance_rating: i32 = 0,
        "mitigation_ac" mitigation_ac: i32 = 0,
        "heroic_strikethrough" heroic_strikethrough: i32 = 0,
        /// `GetAC()` (the NPC's own AC)
        "AC" ac: i32 = 0,
        /// `GetPetAvoidanceBonusFromOwner()`
        "pet_avoidance_bonus" pet_avoidance_bonus: i32 = 0,
        /// `GetPetACBonusFromOwner()`
        "pet_ac_bonus" pet_ac_bonus: i32 = 0,
        /// `Combat:PetBaseCritChance` + the owner's `PetCriticalHit` (`TryPetCriticalHit`)
        "pet_crit_chance" pet_crit_chance: i32 = 0,
        /// The owner's `Pet_Crit_Melee_Damage_Pct_Owner` (SE 474), which `GetCritDmgMod(skill, owner)` adds to the
        /// pet's own critical damage modifier (`TryPetCriticalHit`)
        "pet_crit_dmg_pct_owner" pet_crit_dmg_pct_owner: i32 = 0,
        /// `GetPetATKBonusFromOwner()`
        "pet_atk_bonus" pet_atk_bonus: i32 = 0,
        "shield" shield: bool = false,
        "two_hand_blunt" two_hand_blunt: bool = false,
        "two_hander" two_hander: bool = false,
        "hp_ratio" hp_ratio: f32 = 100.0,
        "extra_haste" extra_haste: i32 = 0,
        /// `Client::CalcCurrentWeight()`
        "weight" weight: i32 = 0,
        /// `NPC::GetSwarmOwner()`
        "swarm_owner" swarm_owner: u16 = 0,
        /// `BehindMob(defender)` as this mob sees it
        "behind" behind: bool = false,
        /// `TryAssassinate()` result
        "assassinate_damage" assassinate_damage: i32 = 0,
        /// `GetTarget() == defender` (TryHeadShot)
        "target_is_defender" target_is_defender: bool = false,
        /// `IsMoving()` / `IsRooted()` of the defender (the archery bonus)
        "moving" moving: bool = false,
        "rooted" rooted: bool = false,
        /// `IsSpecialAttack(ChaoticStab)`
        "chaotic_stab" chaotic_stab: bool = false,
        /// `Combat:RogueBackstabHasteCorrection`
        "backstab_haste_correction" backstab_haste_correction: bool = false,
        "currently_fleeing" currently_fleeing: bool = false,
        "has_shield_item" has_shield_item: bool = false,
        "shield_item" shield_item: ShieldItem = ShieldItem::default(),
        "FR" fr: i32 = 0,
        "CR" cr: i32 = 0,
        "MR" mr: i32 = 0,
        "DR" dr: i32 = 0,
        "PR" pr: i32 = 0,
        "Corrup" corrup: i32 = 0,
        "PhR" phr: i32 = 0,
        /// `CombatRange(target)` as the caster sees it
        "in_combat_range" in_combat_range: bool = false,
        /// the zone's entity id of the mob (the Lua mods' `self` / `other`)
        "entity_id" entity_id: u16 = 0,
        /// `GetUseDoubleMeleeRoundDmgBonus()`: a round of the double melee round (SE 471) adds its damage mod
        "use_double_melee_round_dmg_bonus" use_double_melee_round_dmg_bonus: bool = false,
        /// `FindBuff(DISC_UNHOLY_AURA)`
        "unholy_aura" unholy_aura: bool = false,
        "max_hp" max_hp: i64 = 0,
        "current_hp" current_hp: i64 = 0,
        /// `GetCasterLevel(spell)`
        "caster_level" caster_level: i32 = 1,
        /// `HasBaseEffectFocus()`
        "base_effect_focus" base_effect_focus: bool = false,
        /// `GetFocusEffect(type, spell)` by `focusType` (see `spells::focus`)
        "focus" focus: [i64; crate::spells::focus::HIGHEST + 1] = [0; crate::spells::focus::HIGHEST + 1],
        /// `Client::XPRate`
        "XPRate" xp_rate: i32 = 100,
        /// `m_epp.perAA`: percent of exp going to AA
        "per_aa" per_aa: u32 = 0,
        /// `GetEXP()`
        "exp" exp: u32 = 0,
        /// `GetBaseRace()`
        "base_race" base_race: u16 = 1,
        /// `GetDrakkinHeritage()`
        "drakkin_heritage" drakkin_heritage: u32 = 0,
        /// `GetKillExpMod()`
        "kill_exp_mod" kill_exp_mod: i32 = 100,
        /// `NPC::MerchantType`
        "MerchantType" merchant_type: u32 = 0,
        /// `IsAIControlled()`
        "ai_controlled" ai_controlled: bool = false,
        /// `GetPrimaryFaction()`
        "primary_faction" primary_faction: i32 = 0,
        /// `SeeInvisibleUndead()`
        "see_invis_undead" see_invis_undead: bool = false,
        /// `NPC::CheckAggro(client)`
        "check_aggro" check_aggro: bool = false,
        "invisible_undead" invisible_undead: bool = false,
        /// `GetFeigned()`
        "feigned" feigned: bool = false,
        /// `IsInvisible(npc)`
        "invisible" invisible: bool = false,
        /// `CharacterID()`
        "char_id" char_id: u32 = 0,
        /// `GetCharacterFactionLevel(faction)`
        "char_faction" char_faction: i32 = 0,
        /// `GetFactionBonus(faction)` (alliance spells)
        "faction_bonus" faction_bonus: i32 = 0,
        /// `GetItemFactionBonus(faction)`
        "item_faction_bonus" item_faction_bonus: i32 = 0,
        /// `GetDeity()`
        "deity" deity: u32 = 0,
        /// `GetFactionRace()`
        "faction_race" faction_race: u32 = 0,
        /// `m_pp.gm`
        "gm" gm: u8 = 0,
        /// `ClientVersion()` as the `EQ::versions::ClientVersion` value (RoF2 = 7)
        "client_version" client_version: u32 = 7,
        "pp" pp: PpStats = PpStats::default(),
        /// `GroupLeadershipAAHealthEnhancement()`
        "group_lead_hp" group_lead_hp: i32 = 0,
        /// `GroupLeadershipAAManaEnhancement()`
        "group_lead_mana" group_lead_mana: i32 = 0,
        "current_mana" current_mana: i64 = 0,
        "current_endurance" current_endurance: i64 = 0,
        "itembonuses" itembonuses: StatBonuses = StatBonuses::default(),
        "aabonuses" aabonuses: StatBonuses = StatBonuses::default(),
        "spellbonuses" spellbonuses: StatBonuses = StatBonuses::default(),
    }
}

pub(crate) fn is_player_class(class_id: u8) -> bool {
    (class::WARRIOR..=class::BERSERKER).contains(&class_id)
}

pub(crate) fn player_class_bit<F: Formulas + ?Sized>(f: &F, class_id: u8) -> u32 {
    if f.is_player_class(class_id) {
        1 << (class_id - 1)
    } else {
        0
    }
}

impl Mob {
    /// `Mob::GetCasterLevel`: the level plus the effective casting level (SE_CastingLevel2) of items, AAs and spells;
    /// a bard's own spells do not count.
    pub fn caster_level(&self) -> i32 {
        let mut l = i32::from(self.level)
            + self.itembonuses.more.effective_casting_level
            + self.aabonuses.more.effective_casting_level;
        if self.class != 8 {
            l += self.spellbonuses.more.effective_casting_level;
        }
        l.max(1)
    }
    pub fn get_skill(&self, s: usize) -> i32 {
        self.skill.get(s).map_or(0, |&v| i32::from(v))
    }
    pub fn is_of_client_bot(&self) -> bool {
        self.is_client || self.is_bot
    }
    pub fn is_of_client_bot_merc(&self) -> bool {
        self.is_client || self.is_bot || self.is_merc
    }
    pub fn is_pet_owner_of_client_bot(&self) -> bool {
        self.pet_owner_client || self.pet_owner_bot
    }
    /// `GetSpecialAbility` (abilities out of range read 0)
    pub fn special_ability(&self, a: usize) -> i32 {
        self.special.get(a).copied().unwrap_or(0)
    }
}

pub(crate) fn is_warrior_class<F: Formulas + ?Sized>(m: &F::M) -> bool {
    let mob = m.as_ref();
    matches!(mob.class,
        class::WARRIOR | class::PALADIN | class::RANGER | class::SHADOW_KNIGHT |
        class::MONK | class::BARD | class::ROGUE | class::BEASTLORD | class::BERSERKER |
        20 | 22..=24 | 26..=28 | 34..=35)
}
pub(crate) fn can_this_class_double_attack<F: Formulas + ?Sized>(m: &F::M) -> bool {
    let mob = m.as_ref();
    if !mob.is_client {
        mob.get_skill(skill::DOUBLE_ATTACK) > 0
    } else if mob.aabonuses.give_double_attack != 0
        || mob.itembonuses.give_double_attack != 0
        || mob.spellbonuses.give_double_attack != 0
    {
        true
    } else {
        mob.has_skill[skill::DOUBLE_ATTACK]
    }
}
fn can_this_class(m: &Mob, s: usize) -> bool {
    let mob = m;
    if !mob.is_client {
        mob.get_skill(s) > 0
    } else {
        mob.has_skill.get(s).copied().unwrap_or(false)
    }
}
pub(crate) fn can_this_class_parry<F: Formulas + ?Sized>(m: &F::M) -> bool {
    let mob = m.as_ref();
    can_this_class(mob, skill::PARRY)
}
pub(crate) fn can_this_class_dodge<F: Formulas + ?Sized>(m: &F::M) -> bool {
    let mob = m.as_ref();
    can_this_class(mob, skill::DODGE)
}
pub(crate) fn can_this_class_riposte<F: Formulas + ?Sized>(m: &F::M) -> bool {
    let mob = m.as_ref();
    can_this_class(mob, skill::RIPOSTE)
}
pub(crate) fn can_this_class_block<F: Formulas + ?Sized>(m: &F::M) -> bool {
    let mob = m.as_ref();
    can_this_class(mob, skill::BLOCK)
}

/// The three bonus sets summed, as the C++ writes `itembonuses.X + aabonuses.X + spellbonuses.X`.
/// One skill's slot of a bonus array. A skill id past `HIGHEST_SKILL` (a spell or hit can carry one) has no
/// slot and adds nothing; the all-skills slot is read by name.
pub(crate) fn per_skill(a: &[i32; SK], s: usize) -> i32 {
    if s <= HIGHEST_SKILL { a[s] } else { 0 }
}

pub(crate) fn sum3(m: &Mob, f: impl Fn(&StatBonuses) -> i32) -> i32 {
    f(&m.itembonuses) + f(&m.aabonuses) + f(&m.spellbonuses)
}
