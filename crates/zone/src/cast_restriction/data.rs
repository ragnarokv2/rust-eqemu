//! Transcribed by tools/gen_cast_restrictions.py from upstream 57a09d4: `enum SpellRestriction`
//! (common/spdat.h),
//! `Mob::PassCastRestriction` and `Mob::SendCastRestrictionMessage` (zone/spell_effects.cpp) and the
//! body type, race, class and spell constants they read. The cases the script does not
//! transcribe are written by hand in cast_restriction.rs (`special`).
#![allow(
    dead_code,
    unused_parens,
    clippy::nonminimal_bool,
    clippy::manual_range_contains,
    clippy::manual_range_patterns
)]

use super::{RestrictionMob, special};

/// `enum SpellRestriction`
pub(crate) mod r {
    pub const UNKNOWN_3: i32 = 3;
    pub const IS_NOT_ON_HORSE: i32 = 5;
    pub const IS_ANIMAL_OR_HUMANOID: i32 = 100;
    pub const IS_DRAGON: i32 = 101;
    pub const IS_ANIMAL_OR_INSECT: i32 = 102;
    pub const IS_BODY_TYPE_MISC: i32 = 103;
    pub const IS_BODY_TYPE_MISC2: i32 = 104;
    pub const IS_PLANT: i32 = 105;
    pub const IS_GIANT: i32 = 106;
    pub const IS_NOT_ANIMAL_OR_HUMANOID: i32 = 108;
    pub const IS_BIXIE: i32 = 109;
    pub const IS_HARPY: i32 = 110;
    pub const IS_GNOLL: i32 = 111;
    pub const IS_SPORALI: i32 = 112;
    pub const IS_KOBOLD: i32 = 113;
    pub const IS_FROSTCRYPT_SHADE: i32 = 114;
    pub const IS_DRAKKIN: i32 = 115;
    pub const IS_UNDEAD_OR_VALDEHOLM_GIANT: i32 = 116;
    pub const IS_ANIMAL_OR_PLANT: i32 = 117;
    pub const IS_SUMMONED: i32 = 118;
    pub const IS_WIZARD_USED_ON_MAGE_FIRE_PET: i32 = 119;
    pub const IS_UNDEAD: i32 = 120;
    pub const IS_NOT_UNDEAD_OR_SUMMONED_OR_VAMPIRE: i32 = 121;
    pub const IS_FAE_OR_PIXIE: i32 = 122;
    pub const IS_HUMANOID: i32 = 123;
    pub const IS_UNDEAD_AND_HP_LESS_THAN_10_PCT: i32 = 124;
    pub const IS_CLOCKWORK_AND_HP_LESS_THAN_45_PCT: i32 = 125;
    pub const IS_WISP_AND_HP_LESS_THAN_10_PCT: i32 = 126;
    pub const IS_CLASS_MELEE_THAT_CAN_BASH_OR_KICK_EXCEPT_BARD: i32 = 127;
    pub const IS_CLASS_PURE_MELEE: i32 = 128;
    pub const IS_CLASS_PURE_CASTER: i32 = 129;
    pub const IS_CLASS_HYBRID_CLASS: i32 = 130;
    pub const IS_CLASS_WARRIOR: i32 = 131;
    pub const IS_CLASS_CLERIC: i32 = 132;
    pub const IS_CLASS_PALADIN: i32 = 133;
    pub const IS_CLASS_RANGER: i32 = 134;
    pub const IS_CLASS_SHADOWKNIGHT: i32 = 135;
    pub const IS_CLASS_DRUID: i32 = 136;
    pub const IS_CLASS_MONK: i32 = 137;
    pub const IS_CLASS_BARD: i32 = 138;
    pub const IS_CLASS_ROGUE: i32 = 139;
    pub const IS_CLASS_SHAMAN: i32 = 140;
    pub const IS_CLASS_NECRO: i32 = 141;
    pub const IS_CLASS_WIZARD: i32 = 142;
    pub const IS_CLASS_MAGE: i32 = 143;
    pub const IS_CLASS_ENCHANTER: i32 = 144;
    pub const IS_CLASS_BEASTLORD: i32 = 145;
    pub const IS_CLASS_BERSERKER: i32 = 146;
    pub const IS_CLASS_CLR_SHM_DRU: i32 = 147;
    pub const IS_CLASS_NOT_WAR_PAL_SK: i32 = 148;
    pub const IS_LEVEL_UNDER_100: i32 = 150;
    pub const IS_NOT_RAID_BOSS: i32 = 190;
    pub const IS_RAID_BOSS: i32 = 191;
    pub const FRENZIED_BURNOUT_ACTIVE: i32 = 192;
    pub const FRENZIED_BURNOUT_NOT_ACTIVE: i32 = 193;
    pub const UNKNOWN_199: i32 = 199;
    pub const IS_HP_ABOVE_75_PCT: i32 = 201;
    pub const IS_HP_LESS_THAN_20_PCT: i32 = 203;
    pub const IS_HP_LESS_THAN_50_PCT: i32 = 204;
    pub const IS_HP_LESS_THAN_75_PCT: i32 = 205;
    pub const IS_NOT_IN_COMBAT: i32 = 216;
    pub const HAS_AT_LEAST_1_PET_ON_HATELIST: i32 = 221;
    pub const HAS_AT_LEAST_2_PETS_ON_HATELIST: i32 = 222;
    pub const HAS_AT_LEAST_3_PETS_ON_HATELIST: i32 = 223;
    pub const HAS_AT_LEAST_4_PETS_ON_HATELIST: i32 = 224;
    pub const HAS_AT_LEAST_5_PETS_ON_HATELIST: i32 = 225;
    pub const HAS_AT_LEAST_6_PETS_ON_HATELIST: i32 = 226;
    pub const HAS_AT_LEAST_7_PETS_ON_HATELIST: i32 = 227;
    pub const HAS_AT_LEAST_8_PETS_ON_HATELIST: i32 = 228;
    pub const HAS_AT_LEAST_9_PETS_ON_HATELIST: i32 = 229;
    pub const HAS_AT_LEAST_10_PETS_ON_HATELIST: i32 = 230;
    pub const HAS_AT_LEAST_11_PETS_ON_HATELIST: i32 = 231;
    pub const HAS_AT_LEAST_12_PETS_ON_HATELIST: i32 = 232;
    pub const HAS_AT_LEAST_13_PETS_ON_HATELIST: i32 = 233;
    pub const HAS_AT_LEAST_14_PETS_ON_HATELIST: i32 = 234;
    pub const HAS_AT_LEAST_15_PETS_ON_HATELIST: i32 = 235;
    pub const HAS_AT_LEAST_16_PETS_ON_HATELIST: i32 = 236;
    pub const HAS_AT_LEAST_17_PETS_ON_HATELIST: i32 = 237;
    pub const HAS_AT_LEAST_18_PETS_ON_HATELIST: i32 = 238;
    pub const HAS_AT_LEAST_19_PETS_ON_HATELIST: i32 = 239;
    pub const HAS_AT_LEAST_20_PETS_ON_HATELIST: i32 = 240;
    pub const IS_HP_LESS_THAN_35_PCT: i32 = 250;
    pub const HAS_BETWEEN_1_TO_2_PETS_ON_HATELIST: i32 = 260;
    pub const HAS_BETWEEN_3_TO_5_PETS_ON_HATELIST: i32 = 261;
    pub const HAS_BETWEEN_6_TO_9_PETS_ON_HATELIST: i32 = 262;
    pub const HAS_BETWEEN_10_TO_14_PETS_ON_HATELIST: i32 = 263;
    pub const HAS_MORE_THAN_14_PETS_ON_HATELIST: i32 = 264;
    pub const IS_CLASS_CHAIN_OR_PLATE: i32 = 304;
    pub const IS_HP_BETWEEN_5_AND_9_PCT: i32 = 350;
    pub const IS_HP_BETWEEN_10_AND_14_PCT: i32 = 351;
    pub const IS_HP_BETWEEN_15_AND_19_PCT: i32 = 352;
    pub const IS_HP_BETWEEN_20_AND_24_PCT: i32 = 353;
    pub const IS_HP_BETWEEN_25_AND_29_PCT: i32 = 354;
    pub const IS_HP_BETWEEN_30_AND_34_PCT: i32 = 355;
    pub const IS_HP_BETWEEN_35_AND_39_PCT: i32 = 356;
    pub const IS_HP_BETWEEN_40_AND_44_PCT: i32 = 357;
    pub const IS_HP_BETWEEN_45_AND_49_PCT: i32 = 358;
    pub const IS_HP_BETWEEN_50_AND_54_PCT: i32 = 359;
    pub const IS_HP_BETWEEN_55_AND_59_PCT: i32 = 360;
    pub const IS_HP_BETWEEN_5_AND_15_PCT: i32 = 398;
    pub const IS_HP_BETWEEN_15_AND_25_PCT: i32 = 399;
    pub const IS_HP_BETWEEN_1_AND_25_PCT: i32 = 400;
    pub const IS_HP_BETWEEN_25_AND_35_PCT: i32 = 401;
    pub const IS_HP_BETWEEN_35_AND_45_PCT: i32 = 402;
    pub const IS_HP_BETWEEN_45_AND_55_PCT: i32 = 403;
    pub const IS_HP_BETWEEN_55_AND_65_PCT: i32 = 404;
    pub const IS_HP_BETWEEN_65_AND_75_PCT: i32 = 405;
    pub const IS_HP_BETWEEN_75_AND_85_PCT: i32 = 406;
    pub const IS_HP_BETWEEN_85_AND_95_PCT: i32 = 407;
    pub const IS_HP_ABOVE_45_PCT: i32 = 408;
    pub const IS_HP_ABOVE_55_PCT: i32 = 409;
    pub const UNKNOWN_TOO_MUCH_HP_410: i32 = 410;
    pub const UNKNOWN_TOO_MUCH_HP_411: i32 = 411;
    pub const IS_HP_ABOVE_99_PCT: i32 = 412;
    pub const IS_MANA_ABOVE_10_PCT: i32 = 429;
    pub const IS_HP_BELOW_5_PCT: i32 = 501;
    pub const IS_HP_BELOW_10_PCT: i32 = 502;
    pub const IS_HP_BELOW_15_PCT: i32 = 503;
    pub const IS_HP_BELOW_20_PCT: i32 = 504;
    pub const IS_HP_BELOW_25_PCT: i32 = 505;
    pub const IS_HP_BELOW_30_PCT: i32 = 506;
    pub const IS_HP_BELOW_35_PCT: i32 = 507;
    pub const IS_HP_BELOW_40_PCT: i32 = 508;
    pub const IS_HP_BELOW_45_PCT: i32 = 509;
    pub const IS_HP_BELOW_50_PCT: i32 = 510;
    pub const IS_HP_BELOW_55_PCT: i32 = 511;
    pub const IS_HP_BELOW_60_PCT: i32 = 512;
    pub const IS_HP_BELOW_65_PCT: i32 = 513;
    pub const IS_HP_BELOW_70_PCT: i32 = 514;
    pub const IS_HP_BELOW_75_PCT: i32 = 515;
    pub const IS_HP_BELOW_80_PCT: i32 = 516;
    pub const IS_HP_BELOW_85_PCT: i32 = 517;
    pub const IS_HP_BELOW_90_PCT: i32 = 518;
    pub const IS_HP_BELOW_95_PCT: i32 = 519;
    pub const IS_MANA_BELOW_UNKNOWN_PCT: i32 = 521;
    pub const IS_ENDURANCE_BELOW_40_PCT: i32 = 522;
    pub const IS_MANA_BELOW_40_PCT: i32 = 523;
    pub const IS_HP_ABOVE_20_PCT: i32 = 524;
    pub const IS_BODY_TYPE_UNDEFINED: i32 = 600;
    pub const IS_BODY_TYPE_HUMANOID: i32 = 601;
    pub const IS_BODY_TYPE_WEREWOLF: i32 = 602;
    pub const IS_BODY_TYPE_UNDEAD: i32 = 603;
    pub const IS_BODY_TYPE_GIANTS: i32 = 604;
    pub const IS_BODY_TYPE_CONSTRUCTS: i32 = 605;
    pub const IS_BODY_TYPE_EXTRAPLANAR: i32 = 606;
    pub const IS_BODY_TYPE_MAGICAL_CREATURE: i32 = 607;
    pub const IS_BODY_TYPE_UNDEADPET: i32 = 608;
    pub const IS_BODY_TYPE_KAELGIANT: i32 = 609;
    pub const IS_BODY_TYPE_COLDAIN: i32 = 610;
    pub const IS_BODY_TYPE_VAMPIRE: i32 = 612;
    pub const IS_BODY_TYPE_ATEN_HA_RA: i32 = 613;
    pub const IS_BODY_TYPE_GREATER_AHKEVANS: i32 = 614;
    pub const IS_BODY_TYPE_KHATI_SHA: i32 = 615;
    pub const IS_BODY_TYPE_LORD_INQUISITOR_SERU: i32 = 616;
    pub const IS_BODY_TYPE_GRIEG_VENEFICUS: i32 = 617;
    pub const IS_BODY_TYPE_FROM_PLANE_OF_WAR: i32 = 619;
    pub const IS_BODY_TYPE_LUGGALD: i32 = 620;
    pub const IS_BODY_TYPE_ANIMAL: i32 = 621;
    pub const IS_BODY_TYPE_INSECT: i32 = 622;
    pub const IS_BODY_TYPE_MONSTER: i32 = 623;
    pub const IS_BODY_TYPE_ELEMENTAL: i32 = 624;
    pub const IS_BODY_TYPE_PLANT: i32 = 625;
    pub const IS_BODY_TYPE_DRAGON2: i32 = 626;
    pub const IS_BODY_TYPE_SUMMONED_ELEMENTAL: i32 = 627;
    pub const IS_BODY_TYPE_WARDER: i32 = 628;
    pub const IS_BODY_TYPE_DRAGON_OF_TOV: i32 = 630;
    pub const IS_BODY_TYPE_FAMILIAR: i32 = 631;
    pub const IS_BODY_TYPE_MURAMITE: i32 = 634;
    pub const IS_NOT_UNDEAD_OR_SUMMONED: i32 = 635;
    pub const IS_NOT_PLANT: i32 = 636;
    pub const IS_NOT_CLIENT: i32 = 700;
    pub const IS_CLIENT: i32 = 701;
    pub const IS_LEVEL_ABOVE_42_AND_IS_CLIENT: i32 = 800;
    pub const UNKNOWN_812: i32 = 812;
    pub const UNKNOWN_814: i32 = 814;
    pub const IS_TREANT: i32 = 815;
    pub const IS_BIXIE2: i32 = 816;
    pub const IS_SCARECROW: i32 = 817;
    pub const IS_VAMPIRE_OR_UNDEAD_OR_UNDEADPET: i32 = 818;
    pub const IS_NOT_VAMPIRE_OR_UNDEAD: i32 = 819;
    pub const IS_CLASS_KNIGHT_HYBRID_MELEE: i32 = 820;
    pub const IS_CLASS_WARRIOR_CASTER_PRIEST: i32 = 821;
    pub const UNKNOWN_822: i32 = 822;
    pub const IS_END_BELOW_21_PCT: i32 = 825;
    pub const IS_END_BELOW_25_PCT: i32 = 826;
    pub const IS_END_BELOW_29_PCT: i32 = 827;
    pub const IS_REGULAR_SERVER: i32 = 836;
    pub const IS_PROGRESSION_SERVER: i32 = 837;
    pub const IS_GOD_EXPANSION_UNLOCKED: i32 = 839;
    pub const UNKNOWN_840: i32 = 840;
    pub const UNKNOWN_841: i32 = 841;
    pub const IS_HUMANOID_LEVEL_84_MAX: i32 = 842;
    pub const IS_HUMANOID_LEVEL_86_MAX: i32 = 843;
    pub const IS_HUMANOID_LEVEL_88_MAX: i32 = 844;
    pub const HAS_CRYSTALLIZED_FLAME_BUFF: i32 = 845;
    pub const HAS_INCENDIARY_OOZE_BUFF: i32 = 847;
    pub const IS_LEVEL_90_MAX: i32 = 860;
    pub const IS_LEVEL_92_MAX: i32 = 861;
    pub const IS_LEVEL_94_MAX: i32 = 862;
    pub const IS_LEVEL_95_MAX: i32 = 863;
    pub const IS_LEVEL_97_MAX: i32 = 864;
    pub const IS_LEVEL_99_MAX: i32 = 865;
    pub const HAS_WEAPONSTANCE_DEFENSIVE_PROFICIENCY: i32 = 866;
    pub const HAS_WEAPONSTANCE_TWO_HAND_PROFICIENCY: i32 = 867;
    pub const HAS_WEAPONSTANCE_DUAL_WEILD_PROFICIENCY: i32 = 868;
    pub const IS_LEVEL_100_MAX: i32 = 869;
    pub const IS_LEVEL_102_MAX: i32 = 870;
    pub const IS_LEVEL_104_MAX: i32 = 871;
    pub const IS_LEVEL_105_MAX: i32 = 872;
    pub const IS_LEVEL_107_MAX: i32 = 873;
    pub const IS_LEVEL_109_MAX: i32 = 874;
    pub const IS_LEVEL_110_MAX: i32 = 875;
    pub const IS_LEVEL_112_MAX: i32 = 876;
    pub const IS_LEVEL_114_MAX: i32 = 877;
    pub const HAS_TBL_ESIANTI_ACCESS: i32 = 997;
    pub const HAS_ITEM_CLOCKWORK_SCRAPS: i32 = 999;
    pub const IS_BETWEEN_LEVEL_1_AND_75: i32 = 1000;
    pub const IS_BETWEEN_LEVEL_76_AND_85: i32 = 1001;
    pub const IS_BETWEEN_LEVEL_86_AND_95: i32 = 1002;
    pub const IS_BETWEEN_LEVEL_96_AND_105: i32 = 1003;
    pub const IS_HP_LESS_THAN_80_PCT: i32 = 1004;
    pub const IS_LEVEL_ABOVE_34: i32 = 1474;
    pub const IN_TWO_HANDED_STANCE: i32 = 2000;
    pub const IN_DUAL_WIELD_HANDED_STANCE: i32 = 2001;
    pub const IN_SHIELD_STANCE: i32 = 2002;
    pub const NOT_IN_TWO_HANDED_STANCE: i32 = 2010;
    pub const NOT_IN_DUAL_WIELD_HANDED_STANCE: i32 = 2011;
    pub const NOT_IN_SHIELD_STANCE: i32 = 2012;
    pub const LEVEL_46_MAX: i32 = 2761;
    pub const DISABLED_UNTIL_EXPANSION_ROK: i32 = 7000;
    pub const DISABLED_UNTIL_EXPANSION_SOV: i32 = 7001;
    pub const DISABLED_UNTIL_EXPANSION_SOL: i32 = 7002;
    pub const DISABLED_UNTIL_EXPANSION_POP: i32 = 7003;
    pub const DISABLED_UNTIL_EXPANSION_LOY: i32 = 7004;
    pub const DISABLED_UNTIL_EXPANSION_LDON: i32 = 7005;
    pub const DISABLED_UNTIL_EXPANSION_GOD: i32 = 7006;
    pub const DISABLED_UNTIL_EXPANSION_OOW: i32 = 7007;
    pub const DISABLED_UNTIL_EXPANSION_DON: i32 = 7008;
    pub const DISABLED_UNTIL_EXPANSION_DOD: i32 = 7009;
    pub const DISABLED_UNTIL_EXPANSION_POR: i32 = 7010;
    pub const DISABLED_UNTIL_EXPANSION_TSS: i32 = 7011;
    pub const DISABLED_UNTIL_EXPANSION_TBS: i32 = 7012;
    pub const DISABLED_UNTIL_EXPANSION_SOF: i32 = 7013;
    pub const DISABLED_UNTIL_EXPANSION_SOD: i32 = 7014;
    pub const DISABLED_UNTIL_EXPANSION_UF: i32 = 7015;
    pub const DISABLED_UNTIL_EXPANSION_HOT: i32 = 7016;
    pub const DISABLED_UNTIL_EXPANSION_VOA: i32 = 7017;
    pub const DISABLED_UNTIL_EXPANSION_ROF: i32 = 7018;
    pub const DISABLED_UNTIL_EXPANSION_COF: i32 = 7019;
    pub const DISABLED_UNTIL_EXPANSION_TDS: i32 = 7020;
    pub const DISABLED_UNTIL_EXPANSION_TBM: i32 = 7021;
    pub const DISABLED_UNTIL_EXPANSION_EOK: i32 = 7022;
    pub const DISABLED_UNTIL_EXPANSION_ROS: i32 = 7023;
    pub const DISABLED_UNTIL_EXPANSION_TBL: i32 = 7024;
    pub const DISABLED_UNTIL_EXPANSION_TOV: i32 = 7025;
    pub const DISABLED_UNTIL_EXPANSION_COV: i32 = 7026;
    pub const HAS_NO_MANA_BURN_BUFF: i32 = 8450;
    pub const IS_RACE_FIRST_CUSTOM: i32 = 10000;
    pub const IS_RACE_LAST_CUSTOM: i32 = 11000;
    pub const IS_CLIENT_AND_MALE_PLATE_USER: i32 = 11044;
    pub const IS_CLEINT_AND_MALE_DRUID_ENCHANTER_MAGICIAN_NECROANCER_SHAMAN_OR_WIZARD: i32 = 11090;
    pub const IS_CLIENT_AND_MALE_BEASTLORD_BERSERKER_MONK_RANGER_OR_ROGUE: i32 = 11209;
    pub const IS_CLIENT_AND_FEMALE_PLATE_USER: i32 = 11210;
    pub const IS_CLIENT_AND_FEMALE_DRUID_ENCHANTER_MAGICIAN_NECROANCER_SHAMAN_OR_WIZARD: i32 =
        11211;
    pub const IS_CLIENT_AND_FEMALE_BEASTLORD_BERSERKER_MONK_RANGER_OR_ROGUE: i32 = 11248;
    pub const HAS_TRAVELED_TO_STRATOS: i32 = 11260;
    pub const HAS_TRAVELED_TO_AALISHAI: i32 = 11261;
    pub const HAS_TRAVELED_TO_MEARATS: i32 = 11268;
    pub const HAS_NO_ILLUSIONS_OF_GRANDEUR_BUFF: i32 = 12519;
    pub const IS_HP_ABOVE_50_PCT: i32 = 16010;
    pub const IS_HP_UNDER_50_PCT: i32 = 16031;
    pub const IS_OFF_HAND_EQUIPPED: i32 = 27672;
    pub const HAS_NO_PACT_OF_FATE_RECOURSE_BUFF: i32 = 29556;
    pub const HAS_NO_SHROUD_OF_PRAYER_BUFF: i32 = 32339;
    pub const IS_MANA_BELOW_20_PCT: i32 = 38311;
    pub const IS_MANA_ABOVE_50_PCT: i32 = 38312;
    pub const COMPLETED_ACHIEVEMENT_LEGENDARY_ANSWERER: i32 = 39281;
    pub const HAS_NO_ROGUES_FURY_BUFF: i32 = 40297;
    pub const NOT_COMPLETED_ACHIEVEMENT_LEGENDARY_ANSWERER: i32 = 42280;
    pub const IS_SUMMONED_OR_UNDEAD: i32 = 49326;
    pub const IS_CLASS_CASTER_PRIEST: i32 = 49529;
    pub const IS_END_OR_MANA_ABOVE_20_PCT: i32 = 49543;
    pub const IS_END_OR_MANA_BELOW_10_PCT: i32 = 49545;
    pub const IS_END_OR_MANA_BELOW_30_PCT: i32 = 49573;
    pub const IS_CLASS_BARD2: i32 = 49574;
    pub const IS_NOT_CLASS_BARD: i32 = 49575;
    pub const HAS_NO_FURIOUS_RAMPAGE_BUFF: i32 = 49612;
    pub const IS_END_OR_MANA_BELOW_30_PCT2: i32 = 49809;
    pub const HAS_NO_HARMONIOUS_PRECISION_BUFF: i32 = 50003;
    pub const HAS_NO_HARMONIOUS_EXPANSE_BUFF: i32 = 50009;
    pub const UNKNOWN_99999: i32 = 99999;
}

mod body {
    pub const HUMANOID: i32 = 1;
    pub const LYCANTHROPE: i32 = 2;
    pub const UNDEAD: i32 = 3;
    pub const GIANT: i32 = 4;
    pub const CONSTRUCT: i32 = 5;
    pub const MAGICAL: i32 = 7;
    pub const SUMMONED_UNDEAD: i32 = 8;
    pub const RAID_GIANT: i32 = 9;
    pub const RAID_COLDAIN: i32 = 10;
    pub const VAMPIRE: i32 = 12;
    pub const ANIMAL: i32 = 21;
    pub const INSECT: i32 = 22;
    pub const SUMMONED: i32 = 24;
    pub const PLANT: i32 = 25;
    pub const DRAGON: i32 = 26;
    pub const VELIOUS_DRAGON: i32 = 30;
    pub const DRAGON3: i32 = 32;
    pub const MURAMITE: i32 = 34;
}

mod race {
    pub const FUNGUSMAN: i32 = 28;
    pub const GNOLL: i32 = 39;
    pub const KOBOLD: i32 = 48;
    pub const PIXIE: i32 = 56;
    pub const TREANT: i32 = 64;
    pub const WISP: i32 = 69;
    pub const BIXIE: i32 = 79;
    pub const SCARECROW: i32 = 82;
    pub const CLOCKWORK_GNOME: i32 = 88;
    pub const HARPY: i32 = 111;
    pub const FAY_DRAKE: i32 = 154;
    pub const TREANT2: i32 = 244;
    pub const GIANT2: i32 = 453;
    pub const KOBOLD2: i32 = 455;
    pub const SPORALI: i32 = 456;
    pub const GNOMEWORK: i32 = 457;
    pub const TREANT3: i32 = 496;
    pub const BIXIE2: i32 = 520;
    pub const DRAKKIN: i32 = 522;
    pub const GIANT3: i32 = 523;
    pub const GNOLL2: i32 = 524;
    pub const GIANT_SHADE: i32 = 526;
    pub const HARPY2: i32 = 527;
    pub const SCARECROW2: i32 = 575;
    pub const GNOLL3: i32 = 617;
}

mod class {
    pub const WARRIOR: i32 = 1;
    pub const CLERIC: i32 = 2;
    pub const PALADIN: i32 = 3;
    pub const RANGER: i32 = 4;
    pub const SHADOW_KNIGHT: i32 = 5;
    pub const DRUID: i32 = 6;
    pub const MONK: i32 = 7;
    pub const BARD: i32 = 8;
    pub const ROGUE: i32 = 9;
    pub const SHAMAN: i32 = 10;
    pub const NECROMANCER: i32 = 11;
    pub const WIZARD: i32 = 12;
    pub const MAGICIAN: i32 = 13;
    pub const ENCHANTER: i32 = 14;
    pub const BEASTLORD: i32 = 15;
    pub const BERSERKER: i32 = 16;
}

const SPELLGROUP_FRENZIED_BURNOUT: i32 = 2754;
const SPELLGROUP_FURIOUS_RAMPAGE: i32 = 38106;
const SPELLGROUP_HARMONIOUS_EXPANSE: i32 = 15633;
const SPELLGROUP_HARMONIOUS_PRECISION: i32 = 15634;
const SPELLGROUP_ILLUSION_OF_GRANDEUR: i32 = 38603;
const SPELLGROUP_ROGUES_FURY: i32 = 16861;
const SPELLGROUP_SHROUD_OF_PRAYER: i32 = 41050;
const SPELL_INCENDIARY_OOZE_BUFF: i32 = 32513;
const SPELL_PACT_OF_HATE_RECOURSE: i32 = 40375;

/// common/classes.cpp (Warrior Paladin Ranger ShadowKnight Monk Bard Rogue Beastlord Berserker)
pub(super) fn is_fighter_class(class: i32) -> bool {
    matches!(class, 1 | 3 | 4 | 5 | 7 | 8 | 9 | 15 | 16)
}

/// common/classes.cpp (Warrior Monk Bard Rogue Berserker)
pub(super) fn is_non_spell_fighter_class(class: i32) -> bool {
    matches!(class, 1 | 7 | 8 | 9 | 16)
}

/// common/classes.cpp (Paladin Ranger ShadowKnight Bard Beastlord)
pub(super) fn is_hybrid_class(class: i32) -> bool {
    matches!(class, 3 | 4 | 5 | 8 | 15)
}

/// common/classes.cpp (Cleric Druid Shaman Necromancer Wizard Magician Enchanter)
pub(super) fn is_caster_class(class: i32) -> bool {
    matches!(class, 2 | 6 | 10 | 11 | 12 | 13 | 14)
}

/// common/classes.cpp (Necromancer Wizard Magician Enchanter)
pub(super) fn is_int_caster_class(class: i32) -> bool {
    matches!(class, 11 | 12 | 13 | 14)
}

/// common/classes.cpp (Cleric Druid Shaman)
pub(super) fn is_wis_caster_class(class: i32) -> bool {
    matches!(class, 2 | 6 | 10)
}

/// common/classes.cpp (Warrior Cleric Paladin ShadowKnight Bard)
pub(super) fn is_plate_class(class: i32) -> bool {
    matches!(class, 1 | 2 | 3 | 5 | 8)
}

/// The switch of `Mob::PassCastRestriction`: Some(passes) for an id it names, None for the others
/// (the ranges that follow it).
pub(super) fn switch(value: i32, m: &RestrictionMob) -> Option<bool> {
    Some(match value {
        1 => true,
        r::IS_NOT_ON_HORSE => (m.is_client && !m.on_horse),
        r::IS_ANIMAL_OR_HUMANOID => (m.body == body::ANIMAL) || (m.body == body::HUMANOID),
        r::IS_DRAGON => {
            m.body == body::DRAGON || m.body == body::VELIOUS_DRAGON || m.body == body::DRAGON3
        }
        r::IS_ANIMAL_OR_INSECT => (m.body == body::ANIMAL) || (m.body == body::INSECT),
        r::IS_BODY_TYPE_MISC => {
            (m.body == body::HUMANOID)
                || (m.body == body::LYCANTHROPE)
                || (m.body == body::GIANT)
                || (m.body == body::RAID_GIANT)
                || (m.body == body::RAID_COLDAIN)
                || (m.body == body::ANIMAL)
                || (m.body == body::CONSTRUCT)
                || (m.body == body::DRAGON)
                || (m.body == body::INSECT)
                || (m.body == body::VELIOUS_DRAGON)
                || (m.body == body::MURAMITE)
                || (m.body == body::MAGICAL)
        }
        r::IS_BODY_TYPE_MISC2 => {
            (m.body == body::HUMANOID)
                || (m.body == body::LYCANTHROPE)
                || (m.body == body::GIANT)
                || (m.body == body::RAID_GIANT)
                || (m.body == body::RAID_COLDAIN)
                || (m.body == body::ANIMAL)
                || (m.body == body::INSECT)
        }
        r::IS_PLANT => m.body == body::PLANT,
        r::IS_GIANT => m.body == body::GIANT,
        r::IS_NOT_ANIMAL_OR_HUMANOID => (m.body != body::ANIMAL) || (m.body != body::HUMANOID),
        r::IS_BIXIE | r::IS_BIXIE2 => (m.race == race::BIXIE) || (m.race == race::BIXIE2),
        r::IS_HARPY => (m.race == race::HARPY) || (m.race == race::HARPY2),
        r::IS_GNOLL => {
            (m.race == race::GNOLL) || (m.race == race::GNOLL2) || (m.race == race::GNOLL3)
        }
        r::IS_SPORALI => (m.race == race::SPORALI) || (m.race == race::FUNGUSMAN),
        r::IS_KOBOLD => (m.race == race::KOBOLD) || (m.race == race::KOBOLD2),
        r::IS_FROSTCRYPT_SHADE => m.race == race::GIANT_SHADE,
        r::IS_DRAKKIN => m.race == race::DRAKKIN,
        r::IS_UNDEAD_OR_VALDEHOLM_GIANT => {
            m.body == body::UNDEAD || m.race == race::GIANT2 || m.race == race::GIANT3
        }
        r::IS_ANIMAL_OR_PLANT => (m.body == body::ANIMAL) || (m.body == body::PLANT),
        r::IS_SUMMONED => m.body == body::SUMMONED,
        r::IS_CLASS_WIZARD | r::IS_WIZARD_USED_ON_MAGE_FIRE_PET => m.class == class::WIZARD,
        r::IS_UNDEAD => m.body == body::UNDEAD,
        r::IS_NOT_UNDEAD_OR_SUMMONED_OR_VAMPIRE => {
            (m.body != body::UNDEAD) && (m.body != body::SUMMONED) && (m.body != body::VAMPIRE)
        }
        r::IS_FAE_OR_PIXIE => (m.race == race::PIXIE) || (m.race == race::FAY_DRAKE),
        r::IS_HUMANOID => m.body == body::HUMANOID,
        r::IS_UNDEAD_AND_HP_LESS_THAN_10_PCT => (m.body == body::UNDEAD) && (m.hp_ratio < 10.0),
        r::IS_CLOCKWORK_AND_HP_LESS_THAN_45_PCT => {
            (m.race == race::GNOMEWORK || m.race == race::CLOCKWORK_GNOME) && (m.hp_ratio < 45.0)
        }
        r::IS_WISP_AND_HP_LESS_THAN_10_PCT => (m.race == race::WISP) && (m.hp_ratio < 10.0),
        r::IS_CLASS_MELEE_THAT_CAN_BASH_OR_KICK_EXCEPT_BARD => {
            (m.class != class::BARD) && (m.class != class::ROGUE) && is_fighter_class(m.class)
        }
        r::IS_CLASS_PURE_MELEE => {
            m.class == class::ROGUE
                || m.class == class::WARRIOR
                || m.class == class::BERSERKER
                || m.class == class::MONK
        }
        r::IS_CLASS_PURE_CASTER => is_int_caster_class(m.class),
        r::IS_CLASS_HYBRID_CLASS => is_hybrid_class(m.class),
        r::IS_CLASS_WARRIOR => m.class == class::WARRIOR,
        r::IS_CLASS_CLERIC => m.class == class::CLERIC,
        r::IS_CLASS_PALADIN => m.class == class::PALADIN,
        r::IS_CLASS_RANGER => m.class == class::RANGER,
        r::IS_CLASS_SHADOWKNIGHT => m.class == class::SHADOW_KNIGHT,
        r::IS_CLASS_DRUID => m.class == class::DRUID,
        r::IS_CLASS_MONK => m.class == class::MONK,
        r::IS_CLASS_BARD2 | r::IS_CLASS_BARD => m.class == class::BARD,
        r::IS_CLASS_ROGUE => m.class == class::ROGUE,
        r::IS_CLASS_SHAMAN => m.class == class::SHAMAN,
        r::IS_CLASS_NECRO => m.class == class::NECROMANCER,
        r::IS_CLASS_MAGE => m.class == class::MAGICIAN,
        r::IS_CLASS_ENCHANTER => m.class == class::ENCHANTER,
        r::IS_CLASS_BEASTLORD => m.class == class::BEASTLORD,
        r::IS_CLASS_BERSERKER => m.class == class::BERSERKER,
        r::IS_CLASS_CLR_SHM_DRU => is_wis_caster_class(m.class),
        r::IS_CLASS_NOT_WAR_PAL_SK => {
            (m.class != class::WARRIOR)
                && (m.class != class::PALADIN)
                && (m.class != class::SHADOW_KNIGHT)
        }
        r::IS_LEVEL_UNDER_100 => m.level < 100,
        r::IS_NOT_RAID_BOSS => !m.raid_target,
        r::IS_RAID_BOSS => m.raid_target,
        r::FRENZIED_BURNOUT_ACTIVE => m.spell_groups.contains(&SPELLGROUP_FRENZIED_BURNOUT),
        r::FRENZIED_BURNOUT_NOT_ACTIVE => !m.spell_groups.contains(&SPELLGROUP_FRENZIED_BURNOUT),
        r::IS_HP_ABOVE_75_PCT => m.hp_ratio > 75.0,
        r::IS_HP_LESS_THAN_20_PCT => m.hp_ratio <= 20.0,
        r::IS_HP_LESS_THAN_50_PCT => m.hp_ratio <= 50.0,
        r::IS_HP_LESS_THAN_75_PCT => m.hp_ratio <= 75.0,
        r::IS_NOT_IN_COMBAT => !m.engaged,
        r::IS_HP_LESS_THAN_35_PCT => m.hp_ratio <= 35.0,
        r::IS_CLASS_CHAIN_OR_PLATE => {
            (m.class == class::WARRIOR)
                || (m.class == class::BARD)
                || (m.class == class::SHADOW_KNIGHT)
                || (m.class == class::PALADIN)
                || (m.class == class::CLERIC)
                || (m.class == class::RANGER)
                || (m.class == class::SHAMAN)
                || (m.class == class::ROGUE)
                || (m.class == class::BERSERKER)
        }
        r::IS_HP_BETWEEN_5_AND_9_PCT => m.hp_ratio >= 5.0 && m.hp_ratio <= 9.0,
        r::IS_HP_BETWEEN_10_AND_14_PCT => m.hp_ratio >= 10.0 && m.hp_ratio <= 14.0,
        r::IS_HP_BETWEEN_15_AND_19_PCT => m.hp_ratio >= 15.0 && m.hp_ratio <= 19.0,
        r::IS_HP_BETWEEN_20_AND_24_PCT => m.hp_ratio >= 20.0 && m.hp_ratio <= 24.0,
        r::IS_HP_BETWEEN_25_AND_29_PCT => m.hp_ratio >= 25.0 && m.hp_ratio <= 29.0,
        r::IS_HP_BETWEEN_30_AND_34_PCT => m.hp_ratio >= 30.0 && m.hp_ratio <= 34.0,
        r::IS_HP_BETWEEN_35_AND_39_PCT => m.hp_ratio >= 35.0 && m.hp_ratio <= 39.0,
        r::IS_HP_BETWEEN_40_AND_44_PCT => m.hp_ratio >= 40.0 && m.hp_ratio <= 44.0,
        r::IS_HP_BETWEEN_45_AND_49_PCT => m.hp_ratio >= 45.0 && m.hp_ratio <= 49.0,
        r::IS_HP_BETWEEN_50_AND_54_PCT => m.hp_ratio >= 50.0 && m.hp_ratio <= 54.0,
        r::IS_HP_BETWEEN_55_AND_59_PCT => m.hp_ratio >= 55.0 && m.hp_ratio <= 59.0,
        r::IS_HP_BETWEEN_5_AND_15_PCT => m.hp_ratio >= 5.0 && m.hp_ratio <= 15.0,
        r::IS_HP_BETWEEN_15_AND_25_PCT => m.hp_ratio >= 15.0 && m.hp_ratio <= 25.0,
        r::IS_HP_BETWEEN_1_AND_25_PCT => m.hp_ratio <= 25.0,
        r::IS_HP_BETWEEN_25_AND_35_PCT => m.hp_ratio > 25.0 && m.hp_ratio <= 35.0,
        r::IS_HP_BETWEEN_35_AND_45_PCT => m.hp_ratio > 35.0 && m.hp_ratio <= 45.0,
        r::IS_HP_BETWEEN_45_AND_55_PCT => m.hp_ratio > 45.0 && m.hp_ratio <= 55.0,
        r::IS_HP_BETWEEN_55_AND_65_PCT => m.hp_ratio > 55.0 && m.hp_ratio <= 65.0,
        r::IS_HP_BETWEEN_65_AND_75_PCT => m.hp_ratio > 65.0 && m.hp_ratio <= 75.0,
        r::IS_HP_BETWEEN_75_AND_85_PCT => m.hp_ratio > 75.0 && m.hp_ratio <= 85.0,
        r::IS_HP_BETWEEN_85_AND_95_PCT => m.hp_ratio > 85.0 && m.hp_ratio <= 95.0,
        r::IS_HP_ABOVE_45_PCT => m.hp_ratio > 45.0,
        r::IS_HP_ABOVE_55_PCT => m.hp_ratio > 55.0,
        r::IS_MANA_ABOVE_10_PCT => m.mana_ratio > 10.0,
        r::IS_ENDURANCE_BELOW_40_PCT => m.is_client && m.endurance_pct <= 40,
        r::IS_MANA_BELOW_40_PCT => m.mana_ratio <= 40.0,
        r::IS_HP_ABOVE_20_PCT => m.hp_ratio > 20.0,
        r::IS_NOT_UNDEAD_OR_SUMMONED => (m.body != body::UNDEAD) && (m.body != body::SUMMONED),
        r::IS_NOT_PLANT => m.body != body::PLANT,
        r::IS_NOT_CLIENT => !m.is_client,
        r::IS_CLIENT => m.is_client,
        r::IS_LEVEL_ABOVE_42_AND_IS_CLIENT => m.is_client && m.level > 42,
        r::IS_TREANT => {
            m.race == race::TREANT || m.race == race::TREANT2 || m.race == race::TREANT3
        }
        r::IS_SCARECROW => m.race == race::SCARECROW || m.race == race::SCARECROW2,
        r::IS_VAMPIRE_OR_UNDEAD_OR_UNDEADPET => {
            m.body == body::VAMPIRE || m.body == body::UNDEAD || m.body == body::SUMMONED_UNDEAD
        }
        r::IS_NOT_VAMPIRE_OR_UNDEAD => {
            m.body != body::VAMPIRE && m.body != body::UNDEAD && m.body != body::SUMMONED_UNDEAD
        }
        r::IS_CLASS_KNIGHT_HYBRID_MELEE => {
            is_hybrid_class(m.class) || is_non_spell_fighter_class(m.class)
        }
        r::IS_CLASS_WARRIOR_CASTER_PRIEST => is_caster_class(m.class) || m.class == class::WARRIOR,
        r::IS_END_BELOW_21_PCT => m.is_client && m.endurance_pct <= 21,
        r::IS_END_BELOW_25_PCT => m.is_client && m.endurance_pct <= 25,
        r::IS_END_BELOW_29_PCT => m.is_client && m.endurance_pct <= 29,
        r::IS_REGULAR_SERVER => true,
        r::IS_PROGRESSION_SERVER => false,
        r::IS_GOD_EXPANSION_UNLOCKED => true,
        r::IS_HUMANOID_LEVEL_84_MAX => m.body == body::HUMANOID && m.level <= 84,
        r::IS_HUMANOID_LEVEL_86_MAX => m.body == body::HUMANOID && m.level <= 86,
        r::IS_HUMANOID_LEVEL_88_MAX => m.body == body::HUMANOID && m.level <= 88,
        r::IS_LEVEL_90_MAX => m.level <= 90,
        r::IS_LEVEL_92_MAX => m.level <= 92,
        r::IS_LEVEL_94_MAX => m.level <= 94,
        r::IS_LEVEL_95_MAX => m.level <= 95,
        r::IS_LEVEL_97_MAX => m.level <= 97,
        r::IS_LEVEL_99_MAX => m.level <= 99,
        r::IS_LEVEL_100_MAX => m.level <= 100,
        r::IS_LEVEL_102_MAX => m.level <= 102,
        r::IS_LEVEL_104_MAX => m.level <= 104,
        r::IS_LEVEL_105_MAX => m.level <= 105,
        r::IS_LEVEL_107_MAX => m.level <= 107,
        r::IS_LEVEL_109_MAX => m.level <= 109,
        r::IS_LEVEL_110_MAX => m.level <= 110,
        r::IS_LEVEL_112_MAX => m.level <= 112,
        r::IS_LEVEL_114_MAX => m.level <= 114,
        r::IS_BETWEEN_LEVEL_1_AND_75 => m.level >= 1 && m.level <= 75,
        r::IS_BETWEEN_LEVEL_76_AND_85 => m.level >= 76 && m.level <= 85,
        r::IS_BETWEEN_LEVEL_86_AND_95 => m.level >= 86 && m.level <= 95,
        r::IS_BETWEEN_LEVEL_96_AND_105 => m.level >= 96 && m.level <= 105,
        r::IS_HP_LESS_THAN_80_PCT => m.hp_ratio < 80.0,
        r::IS_LEVEL_ABOVE_34 => m.level < 34,
        r::IS_CLIENT_AND_MALE_PLATE_USER => m.is_client && m.gender == 0 && is_plate_class(m.class),
        r::IS_CLEINT_AND_MALE_DRUID_ENCHANTER_MAGICIAN_NECROANCER_SHAMAN_OR_WIZARD => {
            m.is_client && m.gender == 0 && (is_caster_class(m.class) && m.class != class::CLERIC)
        }
        r::IS_CLIENT_AND_MALE_BEASTLORD_BERSERKER_MONK_RANGER_OR_ROGUE => {
            m.is_client
                && m.gender == 0
                && (m.class == class::BEASTLORD
                    || m.class == class::BERSERKER
                    || m.class == class::MONK
                    || m.class == class::RANGER
                    || m.class == class::ROGUE)
        }
        r::IS_CLIENT_AND_FEMALE_PLATE_USER => {
            m.is_client && m.gender == 1 && is_plate_class(m.class)
        }
        r::IS_CLIENT_AND_FEMALE_DRUID_ENCHANTER_MAGICIAN_NECROANCER_SHAMAN_OR_WIZARD => {
            m.is_client && m.gender == 1 && (is_caster_class(m.class) && m.class != class::CLERIC)
        }
        r::IS_CLIENT_AND_FEMALE_BEASTLORD_BERSERKER_MONK_RANGER_OR_ROGUE => {
            m.is_client
                && m.gender == 1
                && (m.class == class::BEASTLORD
                    || m.class == class::BERSERKER
                    || m.class == class::MONK
                    || m.class == class::RANGER
                    || m.class == class::ROGUE)
        }
        r::IS_HP_ABOVE_50_PCT => m.hp_ratio > 50.0,
        r::IS_HP_BELOW_50_PCT => m.hp_ratio <= 50.0,
        r::IS_OFF_HAND_EQUIPPED => m.shield || m.can_dual_wield,
        r::IS_MANA_BELOW_20_PCT => m.mana_ratio <= 20.0,
        r::IS_MANA_ABOVE_50_PCT => m.mana_ratio >= 50.0,
        r::IS_SUMMONED_OR_UNDEAD => m.body == body::SUMMONED || m.body == body::UNDEAD,
        r::IS_CLASS_CASTER_PRIEST => is_caster_class(m.class),
        r::IS_NOT_CLASS_BARD => m.class != class::BARD,
        r::HAS_NO_PACT_OF_FATE_RECOURSE_BUFF => {
            !m.buff_spells.contains(&SPELL_PACT_OF_HATE_RECOURSE)
        }
        r::HAS_NO_ROGUES_FURY_BUFF => !m.spell_groups.contains(&SPELLGROUP_ROGUES_FURY),
        r::HAS_NO_ILLUSIONS_OF_GRANDEUR_BUFF => {
            !m.spell_groups.contains(&SPELLGROUP_ILLUSION_OF_GRANDEUR)
        }
        r::HAS_NO_HARMONIOUS_PRECISION_BUFF => {
            !m.spell_groups.contains(&SPELLGROUP_HARMONIOUS_PRECISION)
        }
        r::HAS_NO_HARMONIOUS_EXPANSE_BUFF => {
            !m.spell_groups.contains(&SPELLGROUP_HARMONIOUS_EXPANSE)
        }
        r::HAS_NO_FURIOUS_RAMPAGE_BUFF => !m.spell_groups.contains(&SPELLGROUP_FURIOUS_RAMPAGE),
        r::HAS_NO_SHROUD_OF_PRAYER_BUFF => !m.spell_groups.contains(&SPELLGROUP_SHROUD_OF_PRAYER),
        r::HAS_INCENDIARY_OOZE_BUFF => m.buff_spells.contains(&SPELL_INCENDIARY_OOZE_BUFF),
        r::UNKNOWN_3
        | r::HAS_CRYSTALLIZED_FLAME_BUFF
        | r::UNKNOWN_199
        | r::UNKNOWN_TOO_MUCH_HP_410
        | r::UNKNOWN_TOO_MUCH_HP_411
        | r::HAS_TBL_ESIANTI_ACCESS
        | r::HAS_ITEM_CLOCKWORK_SCRAPS
        | r::IN_TWO_HANDED_STANCE
        | r::IN_DUAL_WIELD_HANDED_STANCE
        | r::IN_SHIELD_STANCE
        | r::NOT_IN_TWO_HANDED_STANCE
        | r::NOT_IN_DUAL_WIELD_HANDED_STANCE
        | r::NOT_IN_SHIELD_STANCE
        | r::DISABLED_UNTIL_EXPANSION_ROK
        | r::DISABLED_UNTIL_EXPANSION_SOV
        | r::DISABLED_UNTIL_EXPANSION_SOL
        | r::DISABLED_UNTIL_EXPANSION_POP
        | r::DISABLED_UNTIL_EXPANSION_LOY
        | r::DISABLED_UNTIL_EXPANSION_LDON
        | r::DISABLED_UNTIL_EXPANSION_GOD
        | r::DISABLED_UNTIL_EXPANSION_OOW
        | r::DISABLED_UNTIL_EXPANSION_DON
        | r::DISABLED_UNTIL_EXPANSION_DOD
        | r::DISABLED_UNTIL_EXPANSION_POR
        | r::DISABLED_UNTIL_EXPANSION_TSS
        | r::DISABLED_UNTIL_EXPANSION_TBS
        | r::DISABLED_UNTIL_EXPANSION_SOF
        | r::DISABLED_UNTIL_EXPANSION_SOD
        | r::DISABLED_UNTIL_EXPANSION_UF
        | r::DISABLED_UNTIL_EXPANSION_HOT
        | r::DISABLED_UNTIL_EXPANSION_VOA
        | r::DISABLED_UNTIL_EXPANSION_ROF
        | r::DISABLED_UNTIL_EXPANSION_COF
        | r::DISABLED_UNTIL_EXPANSION_TDS
        | r::DISABLED_UNTIL_EXPANSION_TBM
        | r::DISABLED_UNTIL_EXPANSION_EOK
        | r::DISABLED_UNTIL_EXPANSION_ROS
        | r::DISABLED_UNTIL_EXPANSION_TBL
        | r::DISABLED_UNTIL_EXPANSION_TOV
        | r::DISABLED_UNTIL_EXPANSION_COV
        | r::HAS_TRAVELED_TO_STRATOS
        | r::HAS_TRAVELED_TO_AALISHAI
        | r::HAS_TRAVELED_TO_MEARATS
        | r::COMPLETED_ACHIEVEMENT_LEGENDARY_ANSWERER
        | r::NOT_COMPLETED_ACHIEVEMENT_LEGENDARY_ANSWERER
        | r::HAS_WEAPONSTANCE_DEFENSIVE_PROFICIENCY
        | r::HAS_WEAPONSTANCE_TWO_HAND_PROFICIENCY
        | r::HAS_WEAPONSTANCE_DUAL_WEILD_PROFICIENCY
        | r::UNKNOWN_812
        | r::UNKNOWN_814
        | r::UNKNOWN_822
        | r::UNKNOWN_840
        | r::UNKNOWN_841
        | r::UNKNOWN_99999 => true,
        r::HAS_BETWEEN_1_TO_2_PETS_ON_HATELIST => special(value, m),
        r::HAS_BETWEEN_3_TO_5_PETS_ON_HATELIST => special(value, m),
        r::HAS_BETWEEN_6_TO_9_PETS_ON_HATELIST => special(value, m),
        r::HAS_BETWEEN_10_TO_14_PETS_ON_HATELIST => special(value, m),
        r::HAS_MORE_THAN_14_PETS_ON_HATELIST => special(value, m),
        r::HAS_NO_MANA_BURN_BUFF => special(value, m),
        r::IS_END_OR_MANA_ABOVE_20_PCT => special(value, m),
        r::IS_END_OR_MANA_BELOW_10_PCT => special(value, m),
        r::IS_END_OR_MANA_BELOW_30_PCT | r::IS_END_OR_MANA_BELOW_30_PCT2 => special(value, m),
        _ => return None,
    })
}

/// The text `Mob::SendCastRestrictionMessage` adds for a restriction id: for a target that fails
/// it, and for a caster that does.
pub(super) fn text(id: i32) -> Option<(&'static str, &'static str)> {
    Some(match id {
        r::IS_ANIMAL_OR_HUMANOID => (
            "This spell will only work on animals or humanoid creatures.",
            "This spell will only work on animals or humanoid creatures.",
        ),
        r::IS_DRAGON => (
            "This spell will only work on dragons.",
            "This spell will only work on dragons.",
        ),
        r::IS_ANIMAL_OR_INSECT => (
            "This spell will only work on animals or insects.",
            "This spell will only work on animals or insects.",
        ),
        r::IS_BODY_TYPE_MISC => (
            "This spell will only work on humanoids, lycanthropes, giants, Kael Drakkel giants, Coldain, animals, insects, constructs, dragons, Skyshrine dragons, Muramites, or creatures constructed from magic.",
            "This spell will only work on humanoids, lycanthropes, giants, Kael Drakkel giants, Coldain, animals, insects, constructs, dragons, Skyshrine dragons, Muramites, or creatures constructed from magic.",
        ),
        r::IS_BODY_TYPE_MISC2 => (
            "This spell will only work on humanoids, lycanthropes, giants, Kael Drakkel giants, Coldain, animals, or insects.",
            "This spell will only work on humanoids, lycanthropes, giants, Kael Drakkel giants, Coldain, animals, or insects.",
        ),
        r::IS_PLANT => (
            "This spell will only work on plants.",
            "This spell will only work on plants.",
        ),
        r::IS_GIANT => (
            "This spell will only work on animals.",
            "This spell will only work on animals.",
        ),
        r::IS_NOT_ANIMAL_OR_HUMANOID => (
            "This spell will only work on targets that are neither animals or humanoid.",
            "This spell will only work on targets that are neither animals or humanoid.",
        ),
        r::IS_BIXIE => (
            "This spell will only work on bixies.",
            "This spell will only work on bixies.",
        ),
        r::IS_HARPY => (
            "This spell will only work on harpies.",
            "This spell will only work on harpies.",
        ),
        r::IS_GNOLL => (
            "This spell will only work on gnolls.",
            "This spell will only work on gnolls.",
        ),
        r::IS_SPORALI => (
            "This spell will only work on fungusoids.",
            "This spell will only work on fungusoids.",
        ),
        r::IS_KOBOLD => (
            "This spell will only work on kobolds.",
            "This spell will only work on kobolds.",
        ),
        r::IS_FROSTCRYPT_SHADE => (
            "This spell will only work on undead creatures or the Shades of Frostcrypt.",
            "This spell will only work on undead creatures or the Shades of Frostcrypt.",
        ),
        r::IS_DRAKKIN => (
            "This spell will only work on Drakkin.",
            "This spell will only work on Drakkin.",
        ),
        r::IS_UNDEAD_OR_VALDEHOLM_GIANT => (
            "This spell will only work on undead creatures or the inhabitants of Valdeholm.",
            "This spell will only work on undead creatures or the inhabitants of Valdeholm.",
        ),
        r::IS_ANIMAL_OR_PLANT => (
            "This spell will only work on plants or animals.",
            "This spell will only work on plants or animals.",
        ),
        r::IS_SUMMONED => (
            "This spell will only work on constructs, elementals, or summoned elemental minions.",
            "This spell will only work on constructs, elementals, or summoned elemental minions.",
        ),
        r::IS_WIZARD_USED_ON_MAGE_FIRE_PET => (
            "This spell will only work on wizards.",
            "This spell will only work on wizards.",
        ),
        r::IS_UNDEAD => (
            "This spell will only work on undead.",
            "This spell will only work on undead.",
        ),
        r::IS_NOT_UNDEAD_OR_SUMMONED_OR_VAMPIRE => (
            "This spell will only work on creatures that are not undead, constructs, elementals, or vampires.",
            "This spell will only work on creatures that are not undead, constructs, elementals, or vampires.",
        ),
        r::IS_FAE_OR_PIXIE => (
            "This spell will only work on Fae or pixies.",
            "This spell will only work on Fae or pixies.",
        ),
        r::IS_HUMANOID => (
            "This spell will only work on humanoids.",
            "This spell will only work on humanoids.",
        ),
        r::IS_UNDEAD_AND_HP_LESS_THAN_10_PCT => (
            "The Essence Extractor whirrs but does not light up.",
            "The Essence Extractor whirrs but does not light up.",
        ),
        r::IS_CLOCKWORK_AND_HP_LESS_THAN_45_PCT => (
            "This spell will only work on clockwork gnomes.",
            "This spell will only work on clockwork gnomes.",
        ),
        r::IS_WISP_AND_HP_LESS_THAN_10_PCT => (
            "This spell will only work on wisps at or below 10 pct of their maximum HP.",
            "This spell will only work on wisps at or below 10 pct of their maximum HP.",
        ),
        r::IS_CLASS_MELEE_THAT_CAN_BASH_OR_KICK_EXCEPT_BARD => (
            "This spell will only work on non-bard targets that can bash or kick.",
            "This spell will only work on non-bard targets that can bash or kick.",
        ),
        r::IS_CLASS_PURE_MELEE => (
            "This spell will only affect melee classes (warriors, monks, rogues, and berserkers).",
            "This ability can only be used by melee classes (warriors, monks, rogues, and berserkers).",
        ),
        r::IS_CLASS_PURE_CASTER => (
            "This spell will only affect pure caster classes (necromancers, wizards, magicians, and enchanters).",
            "This ability can only be used by pure caster classes (necromancers, wizards, magicians, and enchanters).",
        ),
        r::IS_CLASS_HYBRID_CLASS => (
            "This spell will only affect hybrid classes (paladins, rangers, shadow knights, bards, and beastlords).",
            "This ability can only be used by hybrid classes (paladins, rangers, shadow knights, bards, and beastlords).",
        ),
        r::IS_CLASS_WARRIOR => (
            "This spell will only affect Warriors.",
            "This ability can only be used by Warriors.",
        ),
        r::IS_CLASS_CLERIC => (
            "This spell will only affect Clerics.",
            "This ability can only be used by Clerics.",
        ),
        r::IS_CLASS_PALADIN => (
            "This spell will only affect Paladins.",
            "This ability can only be used by Paladins.",
        ),
        r::IS_CLASS_RANGER => (
            "This spell will only affect Warriors.",
            "This ability can only be used by Warriors.",
        ),
        r::IS_CLASS_SHADOWKNIGHT => (
            "This spell will only affect Shadow Knights.",
            "This ability can only be used by Shadow Knights.",
        ),
        r::IS_CLASS_DRUID => (
            "This spell will only affect Druids.",
            "This ability can only be used by Druids.",
        ),
        r::IS_CLASS_MONK => (
            "This spell will only affect Monks.",
            "This ability can only be used by Monks.",
        ),
        r::IS_CLASS_BARD => (
            "This spell will only affect Bards.",
            "This ability can only be used by Bards..",
        ),
        r::IS_CLASS_ROGUE => (
            "This spell will only affect Rogues.",
            "This ability can only be used by Rogues.",
        ),
        r::IS_CLASS_SHAMAN => (
            "This spell will only affect Shamans.",
            "This ability can only be used by Shamans.",
        ),
        r::IS_CLASS_NECRO => (
            "This spell will only affect Necromancers.",
            "This ability can only be used by Necromancers.",
        ),
        r::IS_CLASS_WIZARD => (
            "This spell will only affect Wizards.",
            "This ability can only be used by Wizards.",
        ),
        r::IS_CLASS_MAGE => (
            "This spell will only affect Magicians.",
            "This ability can only be used by Magicians.",
        ),
        r::IS_CLASS_ENCHANTER => (
            "This spell will only affect Enchanters.",
            "This ability can only be used by Enchanters.",
        ),
        r::IS_CLASS_BEASTLORD => (
            "This spell will only affect Beastlords.",
            "This ability can only be used by Beastlords.",
        ),
        r::IS_CLASS_BERSERKER => (
            "This spell will only affect Berserkers.",
            "This ability can only be used by Berserkers.",
        ),
        r::IS_CLASS_CLR_SHM_DRU => (
            "This spell will only affect priest classes (clerics, druids, and shaman).",
            "This ability can only be used by priest classes (clerics, druids, and shaman).",
        ),
        r::IS_CLASS_NOT_WAR_PAL_SK => (
            "This spell will not affect Warriors, Paladins, or Shadow Knights.",
            "This ability can only be used by Warriors, Paladins, or Shadow Knights.",
        ),
        r::IS_LEVEL_UNDER_100 => (
            "This spell will not affect any target over level 100.",
            "This spell will not affect any target over level 100.",
        ),
        r::IS_NOT_RAID_BOSS => (
            "This spell will not affect raid bosses.",
            "This spell will not affect raid bosses.",
        ),
        r::IS_RAID_BOSS => (
            "This spell will only affect raid bosses.",
            "This spell will only affect raid bosses.",
        ),
        r::FRENZIED_BURNOUT_ACTIVE => (
            "This spell will only cast if you have Frenzied Burnout active.",
            "This spell will only cast if you have Frenzied Burnout active.",
        ),
        r::FRENZIED_BURNOUT_NOT_ACTIVE => (
            "This spell will only cast if you do not have Frenzied Burnout active.",
            "This spell will only cast if you do not have Frenzied Burnout active.",
        ),
        r::IS_HP_ABOVE_75_PCT => (
            r#"Your taret's HP must be at or above 75 pct of its maximum."#,
            r#"Your taret's HP must be at or above 75 pct of its maximum."#,
        ),
        r::IS_HP_LESS_THAN_20_PCT => (
            r#"Your target's HP must be at 20 pct of its maximum or below."#,
            r#"Your target's HP must be at 20 pct of its maximum or below."#,
        ),
        r::IS_HP_LESS_THAN_50_PCT => (
            r#"Your target's HP must be at 50 pct of its maximum or below."#,
            r#"Your target's HP must be at 50 pct of its maximum or below."#,
        ),
        r::IS_HP_LESS_THAN_75_PCT => (
            r#"Your target's HP must be at 75 pct of its maximum or below."#,
            r#"Your target's HP must be at 75 pct of its maximum or below."#,
        ),
        r::IS_NOT_IN_COMBAT => (
            "This spell will only affect creatures that are not in combat.",
            "This spell will only affect creatures that are not in combat.",
        ),
        r::HAS_AT_LEAST_1_PET_ON_HATELIST => (
            "Your target must have least 1 pet on their hate list.",
            "Your target must have least 1 pet on their hate list.",
        ),
        r::HAS_AT_LEAST_2_PETS_ON_HATELIST => (
            "Your target must have least 2 pets on their hate list.",
            "Your target must have least 2 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_3_PETS_ON_HATELIST => (
            "Your target must have least 3 pets on their hate list.",
            "Your target must have least 3 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_4_PETS_ON_HATELIST => (
            "Your target must have least 4 pets on their hate list.",
            "Your target must have least 4 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_5_PETS_ON_HATELIST => (
            "Your target must have least 5 pets on their hate list.",
            "Your target must have least 5 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_6_PETS_ON_HATELIST => (
            "Your target must have least 6 pets on their hate list.",
            "Your target must have least 6 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_7_PETS_ON_HATELIST => (
            "Your target must have least 7 pets on their hate list.",
            "Your target must have least 7 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_8_PETS_ON_HATELIST => (
            "Your target must have least 8 pets on their hate list.",
            "Your target must have least 8 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_9_PETS_ON_HATELIST => (
            "Your target must have least 9 pets on their hate list.",
            "Your target must have least 9 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_10_PETS_ON_HATELIST => (
            "Your target must have least 10 pets on their hate list.",
            "Your target must have least 10 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_11_PETS_ON_HATELIST => (
            "Your target must have least 11 pets on their hate list.",
            "Your target must have least 11 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_12_PETS_ON_HATELIST => (
            "Your target must have least 12 pets on their hate list.",
            "Your target must have least 12 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_13_PETS_ON_HATELIST => (
            "Your target must have least 13 pets on their hate list.",
            "Your target must have least 13 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_14_PETS_ON_HATELIST => (
            "Your target must have least 14 pets on their hate list.",
            "Your target must have least 14 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_15_PETS_ON_HATELIST => (
            "Your target must have least 15 pets on their hate list.",
            "Your target must have least 15 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_16_PETS_ON_HATELIST => (
            "Your target must have least 16 pets on their hate list.",
            "Your target must have least 16 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_17_PETS_ON_HATELIST => (
            "Your target must have least 17 pets on their hate list.",
            "Your target must have least 17 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_18_PETS_ON_HATELIST => (
            "Your target must have least 18 pets on their hate list.",
            "Your target must have least 18 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_19_PETS_ON_HATELIST => (
            "Your target must have least 19 pets on their hate list.",
            "Your target must have least 19 pets on their hate list.",
        ),
        r::HAS_AT_LEAST_20_PETS_ON_HATELIST => (
            "Your target must have least 20 pets on their hate list.",
            "Your target must have least 20 pets on their hate list.",
        ),
        r::IS_HP_LESS_THAN_35_PCT => (
            r#"Your target's HP must be at 35 pct of its maximum or below."#,
            r#"Your target's HP must be at 35 pct of its maximum or below."#,
        ),
        r::HAS_BETWEEN_1_TO_2_PETS_ON_HATELIST => (
            "Your target must have between 1 and 2 pets on their hate list.",
            "Your target must have between 1 and 2 pets on their hate list.",
        ),
        r::HAS_BETWEEN_3_TO_5_PETS_ON_HATELIST => (
            "Your target must have between 3 and 5 pets on their hate list.",
            "Your target must have between 3 and 5 pets on their hate list.",
        ),
        r::HAS_BETWEEN_6_TO_9_PETS_ON_HATELIST => (
            "Your target must have between 6 and 9 pets on their hate list.",
            "Your target must have between 6 and 9 pets on their hate list.",
        ),
        r::HAS_BETWEEN_10_TO_14_PETS_ON_HATELIST => (
            "Your target must have between 10 and 14 pets on their hate list.",
            "Your target must have between 10 and 14 pets on their hate list.",
        ),
        r::HAS_MORE_THAN_14_PETS_ON_HATELIST => (
            "Your target must have between 15 or more pets on their hate list.",
            "Your target must have between 15 or more pets on their hate list.",
        ),
        r::IS_CLASS_CHAIN_OR_PLATE => (
            "This spell will only affect plate or chain wearing classes.",
            "This spell will only affect plate or chain wearing classes.",
        ),
        r::IS_HP_BETWEEN_5_AND_9_PCT => (
            r#"Your target's HP must be between 5 pct and 9 pct of its maximum."#,
            r#"This ability requires you to be between 5 pct and 9 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_10_AND_14_PCT => (
            r#"Your target's HP must be between 10 pct and 14 pct of its maximum."#,
            r#"This ability requires you to be between 10 pct and 14 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_15_AND_19_PCT => (
            r#"Your target's HP must be between 15 pct and 19 pct of its maximum."#,
            r#"This ability requires you to be between 15 pct and 19 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_20_AND_24_PCT => (
            r#"Your target's HP must be between 20 pct and 54 pct of its maximum."#,
            r#"This ability requires you to be between 20 pct and 24 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_25_AND_29_PCT => (
            r#"Your target's HP must be between 25 pct and 29 pct of its maximum."#,
            r#"This ability requires you to be between 25 pct and 29 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_30_AND_34_PCT => (
            r#"Your target's HP must be between 30 pct and 34 pct of its maximum."#,
            r#"This ability requires you to be between 30 pct and 34 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_35_AND_39_PCT => (
            r#"Your target's HP must be between 35 pct and 39 pct of its maximum."#,
            r#"This ability requires you to be between 35 pct and 39 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_40_AND_44_PCT => (
            r#"Your target's HP must be between 40 pct and 44 pct of its maximum."#,
            r#"This ability requires you to be between 40 pct and 44 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_45_AND_49_PCT => (
            r#"Your target's HP must be between 45 pct and 49 pct of its maximum."#,
            r#"This ability requires you to be between 45 pct and 49 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_50_AND_54_PCT => (
            r#"Your target's HP must be between 50 pct and 54 pct of its maximum."#,
            r#"This ability requires you to be between 50 pct and 54 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_55_AND_59_PCT => (
            r#"Your target's HP must be between 55 pct and 59 pct of its maximum."#,
            r#"This ability requires you to be between 55 pct and 59 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_5_AND_15_PCT => (
            r#"Your target's HP must be between 5 pct and 15 pct of its maximum."#,
            r#"This ability requires you to be between 5 pct and 15 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_15_AND_25_PCT => (
            r#"Your target's HP must be between 15 pct and 25 pct of its maximum."#,
            r#"This ability requires you to be between 15 pct and 25 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_1_AND_25_PCT => (
            r#"Your target's HP must be at 25 pct of its maximum or below."#,
            r#"Your target's HP must be at 25 pct of its maximum or below."#,
        ),
        r::IS_HP_BETWEEN_25_AND_35_PCT => (
            r#"Your target's HP must be between 25 pct and 35 pct of its maximum."#,
            r#"This ability requires you to be between 25 pct and 35 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_35_AND_45_PCT => (
            r#"Your target's HP must be between 35 pct and 45 pct of its maximum."#,
            r#"This ability requires you to be between 35 pct and 45 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_45_AND_55_PCT => (
            r#"Your target's HP must be between 45 pct and 55 pct of its maximum."#,
            r#"This ability requires you to be between 45 pct and 55 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_55_AND_65_PCT => (
            r#"Your target's HP must be between 55 pct and 65 pct of its maximum."#,
            r#"This ability requires you to be between 55 pct and 65 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_65_AND_75_PCT => (
            r#"Your target's HP must be between 65 pct and 75 pct of its maximum."#,
            r#"This ability requires you to be between 65 pct and 75 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_75_AND_85_PCT => (
            r#"Your target's HP must be between 75 pct and 85 pct of its maximum."#,
            r#"This ability requires you to be between 75 pct and 85 pct of your maximum HP."#,
        ),
        r::IS_HP_BETWEEN_85_AND_95_PCT => (
            r#"Your target's HP must be between 85 pct and 95 pct of its maximum."#,
            r#"This ability requires you to be between 85 pct and 95 pct of your maximum HP."#,
        ),
        r::IS_HP_ABOVE_45_PCT => (
            r#"Your target's HP must be at least 45 pct of its maximum."#,
            r#"This ability requires you to be at least 45 pct of your maximum HP."#,
        ),
        r::IS_HP_ABOVE_55_PCT => (
            r#"Your target's HP must be at least 55 pct of its maximum."#,
            r#"This ability requires you to be at least 55 pct of your maximum HP."#,
        ),
        r::UNKNOWN_TOO_MUCH_HP_410 => (
            "Your target has too much HP to be affected by this spell.",
            "Your target has too much HP to be affected by this spell.",
        ),
        r::UNKNOWN_TOO_MUCH_HP_411 => (
            "Your target has too much HP to be affected by this spell.",
            "Your target has too much HP to be affected by this spell.",
        ),
        r::IS_HP_ABOVE_99_PCT => (
            r#"Your target's HP must be at or above 99 pct of its maximum."#,
            r#"This ability requires you to be at or above 99 pct of your maximum HP."#,
        ),
        r::IS_MANA_ABOVE_10_PCT => (
            "You must have at least 10 pct of your maximum mana available to cast this spell.",
            "You must have at least 10 pct of your maximum mana available to cast this spell.",
        ),
        r::IS_HP_BELOW_5_PCT => (
            r#"Your target's HP must be at 5 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 5 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_10_PCT => (
            r#"Your target's HP must be at 10 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 10 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_15_PCT => (
            r#"Your target's HP must be at 15 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 15 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_20_PCT => (
            r#"Your target's HP must be at 20 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 20 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_25_PCT => (
            r#"Your target's HP must be at 25 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 25 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_30_PCT => (
            r#"Your target's HP must be at 30 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 30 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_35_PCT => (
            r#"Your target's HP must be at 35 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 35 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_40_PCT => (
            r#"Your target's HP must be at 40 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 40 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_45_PCT => (
            r#"Your target's HP must be at 45 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 45 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_50_PCT => (
            r#"Your target's HP must be at 50 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 50 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_55_PCT => (
            r#"Your target's HP must be at 55 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 55 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_60_PCT => (
            r#"Your target's HP must be at 60 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 60 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_65_PCT => (
            r#"Your target's HP must be at 65 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 65 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_70_PCT => (
            r#"Your target's HP must be at 70 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 70 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_75_PCT => (
            r#"Your target's HP must be at 75 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 75 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_80_PCT => (
            r#"Your target's HP must be at 80 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 80 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_85_PCT => (
            r#"Your target's HP must be at 85 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 85 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_90_PCT => (
            r#"Your target's HP must be at 90 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 90 pct of your maximum HP."#,
        ),
        r::IS_HP_BELOW_95_PCT => (
            r#"Your target's HP must be at 95 pct of its maximum or below."#,
            r#"This ability requires you to be at or below 95 pct of your maximum HP."#,
        ),
        r::IS_ENDURANCE_BELOW_40_PCT => (
            "This ability requires you to be at or below 40 pct of your maximum endurance.",
            "This ability requires you to be at or below 40 pct of your maximum endurance.",
        ),
        r::IS_MANA_BELOW_40_PCT => (
            "This spells requires you to be at or below 40 pct of your maximum mana.",
            "This spells requires you to be at or below 40 pct of your maximum mana.",
        ),
        r::IS_HP_ABOVE_20_PCT => (
            r#"Your target's HP must be at least 21 pct of its maximum."#,
            r#"Your target's HP must be at least 21 pct of its maximum."#,
        ),
        r::IS_BODY_TYPE_UNDEFINED => (
            "This spell will only work on creatures with an undefined body type.",
            "This spell will only work on creatures with an undefined body type.",
        ),
        r::IS_BODY_TYPE_HUMANOID => (
            "This spell will only work on humanoid creatures.",
            "This spell will only work on humanoid creatures.",
        ),
        r::IS_BODY_TYPE_WEREWOLF => (
            "This spell will only work on lycanthrope creatures.",
            "This spell will only work on lycanthrope creatures.",
        ),
        r::IS_BODY_TYPE_UNDEAD => (
            "This spell will only work on undead creatures.",
            "This spell will only work on undead creatures.",
        ),
        r::IS_BODY_TYPE_GIANTS => (
            "This spell will only work on giants.",
            "This spell will only work on giants.",
        ),
        r::IS_BODY_TYPE_CONSTRUCTS => (
            "This spell will only work on constructs.",
            "This spell will only work on constructs.",
        ),
        r::IS_BODY_TYPE_EXTRAPLANAR => (
            "This spell will only work on extraplanar creatures.",
            "This spell will only work on extraplanar creatures.",
        ),
        r::IS_BODY_TYPE_MAGICAL_CREATURE => (
            "This spell will only work on creatures constructed from magic.",
            "This spell will only work on creatures constructed from magic.",
        ),
        r::IS_BODY_TYPE_UNDEADPET => (
            "This spell will only work on animated undead servants.",
            "This spell will only work on animated undead servants.",
        ),
        r::IS_BODY_TYPE_KAELGIANT => (
            "This spell will only work on the Giants of Kael Drakkal.",
            "This spell will only work on the Giants of Kael Drakkal.",
        ),
        r::IS_BODY_TYPE_COLDAIN => (
            "This spell will only work on Coldain Dwarves.",
            "This spell will only work on Coldain Dwarves.",
        ),
        r::IS_BODY_TYPE_VAMPIRE => (
            "This spell will only work on vampires.",
            "This spell will only work on vampires.",
        ),
        r::IS_BODY_TYPE_ATEN_HA_RA => (
            "This spell will only work on Aten Ha Ra.",
            "This spell will only work on Aten Ha Ra.",
        ),
        r::IS_BODY_TYPE_GREATER_AHKEVANS => (
            "This spell will only work on Greater Ahkevans.",
            "This spell will only work on Greater Ahkevans.",
        ),
        r::IS_BODY_TYPE_KHATI_SHA => (
            "This spell will only work on Khati Sha.",
            "This spell will only work on Khati Sha.",
        ),
        r::IS_BODY_TYPE_LORD_INQUISITOR_SERU => (
            "This spell will only work on Lord Inquisitor Seru.",
            "This spell will only work on Lord Inquisitor Seru.",
        ),
        r::IS_BODY_TYPE_GRIEG_VENEFICUS => (
            "This spell will only work on Grieg Veneficus.",
            "This spell will only work on Grieg Veneficus.",
        ),
        r::IS_BODY_TYPE_FROM_PLANE_OF_WAR => (
            "This spell will only work on creatures from the Plane of War.",
            "This spell will only work on creatures from the Plane of War.",
        ),
        r::IS_BODY_TYPE_LUGGALD => (
            "This spell will only work on Luggalds.",
            "This spell will only work on Luggalds.",
        ),
        r::IS_BODY_TYPE_ANIMAL => (
            "This spell will only work on animals.",
            "This spell will only work on animals.",
        ),
        r::IS_BODY_TYPE_INSECT => (
            "This spell will only work on insects.",
            "This spell will only work on insects.",
        ),
        r::IS_BODY_TYPE_MONSTER => (
            "This spell will only work on monsters.",
            "This spell will only work on monsters.",
        ),
        r::IS_BODY_TYPE_ELEMENTAL => (
            "This spell will only work on elemental creatures.",
            "This spell will only work on elemental creatures.",
        ),
        r::IS_BODY_TYPE_PLANT => (
            "This spell will only work on plants.",
            "This spell will only work on plants.",
        ),
        r::IS_BODY_TYPE_DRAGON2 => (
            "This spell will only work on dragons.",
            "This spell will only work on dragons.",
        ),
        r::IS_BODY_TYPE_SUMMONED_ELEMENTAL => (
            "This spell will only work on summoned elementals.",
            "This spell will only work on summoned elementals.",
        ),
        r::IS_BODY_TYPE_DRAGON_OF_TOV => (
            r#"This spell will only work on Dragons of Veeshan's Temple."#,
            r#"This spell will only work on Dragons of Veeshan's Temple."#,
        ),
        r::IS_BODY_TYPE_FAMILIAR => (
            "This spell will only work on familiars.",
            "This spell will only work on familiars.",
        ),
        r::IS_BODY_TYPE_MURAMITE => (
            "This spell will only work on Muramites.",
            "This spell will only work on Muramites.",
        ),
        r::IS_NOT_UNDEAD_OR_SUMMONED => (
            "This spell will only targets that are not undead or summoned.",
            "This spell will only targets that are not undead or summoned.",
        ),
        r::IS_NOT_PLANT => (
            "This spell will not affect plants.",
            "This spell will not affect plants.",
        ),
        r::IS_NOT_CLIENT => (
            "This spell will not work on adventurers.",
            "This spell will not work on adventurers.",
        ),
        r::IS_CLIENT => (
            "This spell will only work on adventurers.",
            "This spell will only work on adventurers.",
        ),
        r::IS_LEVEL_ABOVE_42_AND_IS_CLIENT => (
            "This spell will only work on level 43 or higher adventurers.",
            "This spell will only work on level 43 or higher adventurers.",
        ),
        r::IS_TREANT => (
            "This spell will only work on treants.",
            "This spell will only work on treants.",
        ),
        r::IS_BIXIE2 => (
            "This spell will only work on bixies.",
            "This spell will only work on bixies.",
        ),
        r::IS_SCARECROW => (
            "This spell will only work on scarecrows.",
            "This spell will only work on scarecrows.",
        ),
        r::IS_VAMPIRE_OR_UNDEAD_OR_UNDEADPET => (
            "This spell will only work on vampires, undead, or animated undead creatures.",
            "This spell will only work on vampires, undead, or animated undead creatures.",
        ),
        r::IS_NOT_VAMPIRE_OR_UNDEAD => (
            "This spell will not work on vampires or undead creatures.",
            "This spell will not work on vampires or undead creatures.",
        ),
        r::IS_CLASS_KNIGHT_HYBRID_MELEE => (
            "This spell will only work on knights, hybrids, or melee classes.",
            "This spell will only work on knights, hybrids, or melee classes.",
        ),
        r::IS_CLASS_WARRIOR_CASTER_PRIEST => (
            "This spell will only work on warriors, casters, or priests.",
            "This spell will only work on warriors, casters, or priests.",
        ),
        r::IS_END_BELOW_21_PCT => (
            "This ability requires you to be at or below 21 pct of your maximum endurance.",
            "This ability requires you to be at or below 21 pct of your maximum endurance.",
        ),
        r::IS_END_BELOW_25_PCT => (
            "This ability requires you to be at or below 25 pct of your maximum endurance.",
            "This ability requires you to be at or below 25 pct of your maximum endurance.",
        ),
        r::IS_END_BELOW_29_PCT => (
            "This ability requires you to be at or below 29 pct of your maximum endurance.",
            "This ability requires you to be at or below 29 pct of your maximum endurance.",
        ),
        r::IS_HUMANOID_LEVEL_84_MAX => (
            "This spell will only work on humanoids up to level 84.",
            "This spell will only work on humanoids up to level 84.",
        ),
        r::IS_HUMANOID_LEVEL_86_MAX => (
            "This spell will only work on humanoids up to level 86.",
            "This spell will only work on humanoids up to level 86.",
        ),
        r::IS_HUMANOID_LEVEL_88_MAX => (
            "This spell will only work on humanoids up to level 88.",
            "This spell will only work on humanoids up to level 88.",
        ),
        r::HAS_CRYSTALLIZED_FLAME_BUFF => (
            "This spell will only work on targets afflicted by Crystallized Flame.",
            "This spell will only work on targets afflicted by Crystallized Flame.",
        ),
        r::HAS_INCENDIARY_OOZE_BUFF => (
            "This spell will only work on targets afflicted by Incendiary Ooze.",
            "This spell will only work on targets afflicted by Incendiary Ooze.",
        ),
        r::IS_LEVEL_90_MAX => (
            "This spell will ony work targets level up to level 90.",
            "This spell will ony work targets level up to level 90.",
        ),
        r::IS_LEVEL_92_MAX => (
            "This spell will ony work targets level up to level 92.",
            "This spell will ony work targets level up to level 92.",
        ),
        r::IS_LEVEL_94_MAX => (
            "This spell will ony work targets level up to level 94.",
            "This spell will ony work targets level up to level 94.",
        ),
        r::IS_LEVEL_95_MAX => (
            "This spell will ony work targets level up to level 95.",
            "This spell will ony work targets level up to level 95.",
        ),
        r::IS_LEVEL_97_MAX => (
            "This spell will ony work targets level up to level 97.",
            "This spell will ony work targets level up to level 97.",
        ),
        r::IS_LEVEL_99_MAX => (
            "This spell will ony work targets level up to level 99.",
            "This spell will ony work targets level up to level 99.",
        ),
        r::IS_LEVEL_100_MAX => (
            "This spell will ony work targets level up to level 100.",
            "This spell will ony work targets level up to level 100.",
        ),
        r::IS_LEVEL_102_MAX => (
            "This spell will ony work targets level up to level 102.",
            "This spell will ony work targets level up to level 102.",
        ),
        r::IS_LEVEL_104_MAX => (
            "This spell will ony work targets level up to level 104.",
            "This spell will ony work targets level up to level 104.",
        ),
        r::IS_LEVEL_105_MAX => (
            "This spell will ony work targets level up to level 105.",
            "This spell will ony work targets level up to level 105.",
        ),
        r::IS_LEVEL_107_MAX => (
            "This spell will ony work targets level up to level 107.",
            "This spell will ony work targets level up to level 107.",
        ),
        r::IS_LEVEL_109_MAX => (
            "This spell will ony work targets level up to level 109.",
            "This spell will ony work targets level up to level 109.",
        ),
        r::IS_LEVEL_110_MAX => (
            "This spell will ony work targets level up to level 110.",
            "This spell will ony work targets level up to level 110.",
        ),
        r::IS_LEVEL_112_MAX => (
            "This spell will ony work targets level up to level 112.",
            "This spell will ony work targets level up to level 112.",
        ),
        r::IS_LEVEL_114_MAX => (
            "This spell will ony work targets level up to level 114.",
            "This spell will ony work targets level up to level 114.",
        ),
        r::HAS_TBL_ESIANTI_ACCESS => (
            "This spell will only transport adventurers who have gained access to Esianti: Palace of the Winds.",
            "This spell will only transport adventurers who have gained access to Esianti: Palace of the Winds.",
        ),
        r::IS_BETWEEN_LEVEL_1_AND_75 => (
            "This spell will only work on targets between level 1 and 75.",
            "This spell will only work on targets between level 1 and 75.",
        ),
        r::IS_BETWEEN_LEVEL_76_AND_85 => (
            "This spell will only work on targets between level 76 and 85.",
            "This spell will only work on targets between level 76 and 85.",
        ),
        r::IS_BETWEEN_LEVEL_86_AND_95 => (
            "This spell will only work on targets between level 86 and 95.",
            "This spell will only work on targets between level 86 and 95.",
        ),
        r::IS_BETWEEN_LEVEL_96_AND_105 => (
            "This spell will only work on targets between level 96 and 105.",
            "This spell will only work on targets between level 96 and 105.",
        ),
        r::IS_HP_LESS_THAN_80_PCT => (
            r#"Your target's HP must be at 80 pct of its maximum or below."#,
            r#"Your target's HP must be at 80 pct of its maximum or below."#,
        ),
        r::IS_LEVEL_ABOVE_34 => (
            "Your target must be level 35 or higher.",
            "Your target must be level 35 or higher.",
        ),
        r::IN_TWO_HANDED_STANCE => (
            "You must be in your two-handed stance to use this ability.",
            "You must be in your two-handed stance to use this ability.",
        ),
        r::IN_DUAL_WIELD_HANDED_STANCE => (
            "You must be in your dual-wielding stance to use this ability.",
            "You must be in your dual-wielding stance to use this ability.",
        ),
        r::IN_SHIELD_STANCE => (
            "You must be in your shield stance to use this ability.",
            "You must be in your shield stance to use this ability.",
        ),
        r::NOT_IN_TWO_HANDED_STANCE => (
            "You may not use this ability if you are in your two-handed stance.",
            "You may not use this ability if you are in your two-handed stance.",
        ),
        r::NOT_IN_DUAL_WIELD_HANDED_STANCE => (
            "You may not use this ability if you are in your dual-wielding stance.",
            "You may not use this ability if you are in your dual-wielding stance.",
        ),
        r::NOT_IN_SHIELD_STANCE => (
            "You may not use this ability if you are in your shield stance.",
            "You may not use this ability if you are in your shield stance.",
        ),
        r::LEVEL_46_MAX => (
            "Your target must be level 46 or below.",
            "Your target must be level 46 or below.",
        ),
        r::HAS_NO_MANA_BURN_BUFF => (
            "This spell will not take hold until the effects of the previous Mana Burn have expired.",
            "This spell will not take hold until the effects of the previous Mana Burn have expired.",
        ),
        r::IS_CLIENT_AND_MALE_PLATE_USER => (
            r#"Your target wouldn't look right as that Jann."#,
            r#"Your target wouldn't look right as that Jann."#,
        ),
        r::IS_CLEINT_AND_MALE_DRUID_ENCHANTER_MAGICIAN_NECROANCER_SHAMAN_OR_WIZARD => (
            r#"Your target wouldn't look right as that Jann."#,
            r#"Your target wouldn't look right as that Jann."#,
        ),
        r::IS_CLIENT_AND_MALE_BEASTLORD_BERSERKER_MONK_RANGER_OR_ROGUE => (
            r#"Your target wouldn't look right as that Jann."#,
            r#"Your target wouldn't look right as that Jann."#,
        ),
        r::IS_CLIENT_AND_FEMALE_PLATE_USER => (
            r#"Your target wouldn't look right as that Jann."#,
            r#"Your target wouldn't look right as that Jann."#,
        ),
        r::IS_CLIENT_AND_FEMALE_DRUID_ENCHANTER_MAGICIAN_NECROANCER_SHAMAN_OR_WIZARD => (
            r#"Your target wouldn't look right as that Jann."#,
            r#"Your target wouldn't look right as that Jann."#,
        ),
        r::IS_CLIENT_AND_FEMALE_BEASTLORD_BERSERKER_MONK_RANGER_OR_ROGUE => (
            r#"Your target wouldn't look right as that Jann."#,
            r#"Your target wouldn't look right as that Jann."#,
        ),
        r::HAS_TRAVELED_TO_STRATOS => (
            "You must travel to Stratos at least once before wishing to go there.",
            "You must travel to Stratos at least once before wishing to go there.",
        ),
        r::HAS_TRAVELED_TO_AALISHAI => (
            "You must travel to Aalishai at least once before wishing to go there.",
            "You must travel to Aalishai at least once before wishing to go there.",
        ),
        r::HAS_TRAVELED_TO_MEARATS => (
            "You must travel to Mearatas at least once before wishing to go there.",
            "You must travel to Mearatas at least once before wishing to go there.",
        ),
        r::IS_HP_ABOVE_50_PCT => (
            "This target must be above 50 pct of its maximum hit points.",
            "This target must be above 50 pct of its maximum hit points.",
        ),
        r::IS_HP_UNDER_50_PCT => (
            " This target must be at oe below 50 pct of its maximum hit points.",
            " This target must be at oe below 50 pct of its maximum hit points.",
        ),
        r::IS_OFF_HAND_EQUIPPED => (
            "You must be wielding a weapon or shield in your offhand to use this ability.",
            "You must be wielding a weapon or shield in your offhand to use this ability.",
        ),
        r::HAS_NO_PACT_OF_FATE_RECOURSE_BUFF => (
            "This spell will not work while Pact of Fate Recourse is active.",
            "This spell will not work while Pact of Fate Recourse is active.",
        ),
        r::HAS_NO_SHROUD_OF_PRAYER_BUFF => (
            "Your target cannot receive another Quiet Prayer this soon.",
            "Your target cannot receive another Quiet Prayer this soon.",
        ),
        r::IS_MANA_BELOW_20_PCT => (
            "This ability requires you to be at or below 20 pct of your maximum mana.",
            "This ability requires you to be at or below 20 pct of your maximum mana.",
        ),
        r::IS_MANA_ABOVE_50_PCT => (
            "This ability requires you to be at or above 50 pct of your maximum mana.",
            "This ability requires you to be at or above 50 pct of your maximum mana.",
        ),
        r::COMPLETED_ACHIEVEMENT_LEGENDARY_ANSWERER => (
            "You have completed Legendary Answerer.",
            "You have completed Legendary Answerer.",
        ),
        r::HAS_NO_ROGUES_FURY_BUFF => (
            r#"This spell will not affect anyone that currently has Rogue's Fury active."#,
            r#"This spell will not affect anyone that currently has Rogue's Fury active."#,
        ),
        r::NOT_COMPLETED_ACHIEVEMENT_LEGENDARY_ANSWERER => (
            "You must complete Legendary Answerer.",
            "You must complete Legendary Answerer.",
        ),
        r::IS_SUMMONED_OR_UNDEAD => (
            "This spell can only be used on summoned or undead.",
            "This spell can only be used on summoned or undead.",
        ),
        r::IS_CLASS_CASTER_PRIEST => (
            "This ability requires you to be a caster or priest.",
            "This ability requires you to be a caster or priest.",
        ),
        r::IS_END_OR_MANA_ABOVE_20_PCT => (
            "You must have at least 20 pct of your maximum mana and endurance to use this ability.",
            "You must have at least 20 pct of your maximum mana and endurance to use this ability.",
        ),
        r::IS_END_OR_MANA_BELOW_30_PCT => (
            "Your target already has 30 pct or more of their maximum mana or endurance.",
            "Your target already has 30 pct or more of their maximum mana or endurance.",
        ),
        r::IS_CLASS_BARD2 => (
            "This spell will only affect Bards.",
            "This ability can only be used by Bards.",
        ),
        r::IS_NOT_CLASS_BARD => (
            "This spell can not affect Bards.",
            "This ability can not be used by Bards.",
        ),
        r::HAS_NO_FURIOUS_RAMPAGE_BUFF => (
            "This ability cannot be activated while Furious Rampage is active.",
            "This ability cannot be activated while Furious Rampage is active.",
        ),
        r::IS_END_OR_MANA_BELOW_30_PCT2 => (
            "You can only perform this solo if you have less than 30 pct mana or endurance.",
            "You can only perform this solo if you have less than 30 pct mana or endurance.",
        ),
        r::HAS_NO_HARMONIOUS_PRECISION_BUFF => (
            "This spell will not work if you have the Harmonious Precision line active.",
            "This spell will not work if you have the Harmonious Precision line active.",
        ),
        r::HAS_NO_HARMONIOUS_EXPANSE_BUFF => (
            "This spell will not work if you have the Harmonious Expanse line active.",
            "This spell will not work if you have the Harmonious Expanse line active.",
        ),
        _ => return None,
    })
}
