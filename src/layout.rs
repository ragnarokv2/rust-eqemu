// Generated from C:/eqdev/server/zone.pdb (MSVC x64) by tools/genlayout.py from the tools/pdbdump output.
// Field order and names follow common/item_data.h and common/spdat.h of the NMS build tree.
// Every offset and size below is asserted at compile time against the PDB values.
#![allow(non_snake_case)]
use std::mem::{offset_of, size_of};

/// `EQ::item::ItemEffect_Struct`, 8 bytes.
#[repr(C)]
pub struct ItemEffect {
    pub Effect: i32,
    pub Type: u8,
    pub Level: u8,
    pub Level2: u8,
}
const _: () = assert!(size_of::<ItemEffect>() == 8);
const _: () = assert!(offset_of!(ItemEffect, Effect) == 0);
const _: () = assert!(offset_of!(ItemEffect, Type) == 4);
const _: () = assert!(offset_of!(ItemEffect, Level) == 5);
const _: () = assert!(offset_of!(ItemEffect, Level2) == 6);

/// `EQ::ItemData`, 1332 bytes.
#[repr(C)]
pub struct ItemData {
    pub MinStatus: u8,
    pub Comment: [u8; 255],
    pub OriginalID: u32,
    pub Season: u16,
    pub ItemClass: u8,
    pub Name: [u8; 64],
    pub Lore: [u8; 80],
    pub IDFile: [u8; 30],
    pub ID: u32,
    pub Weight: i32,
    pub NoRent: u8,
    pub NoDrop: u8,
    pub Size: u8,
    pub Slots: u32,
    pub Price: u32,
    pub Icon: u32,
    pub LoreGroup: i32,
    pub LoreFlag: bool,
    pub PendingLoreFlag: bool,
    pub ArtifactFlag: bool,
    pub SummonedFlag: bool,
    pub FVNoDrop: u8,
    pub Favor: u32,
    pub GuildFavor: u32,
    pub PointType: u32,
    pub BagType: u8,
    pub BagSlots: u8,
    pub BagSize: u8,
    pub BagWR: u8,
    pub BenefitFlag: bool,
    pub Tradeskills: bool,
    pub CR: i8,
    pub DR: i8,
    pub PR: i8,
    pub MR: i8,
    pub FR: i8,
    pub AStr: i8,
    pub ASta: i8,
    pub AAgi: i8,
    pub ADex: i8,
    pub ACha: i8,
    pub AInt: i8,
    pub AWis: i8,
    pub HP: i32,
    pub Mana: i32,
    pub AC: i32,
    pub Deity: u32,
    pub SkillModValue: i32,
    pub SkillModMax: i32,
    pub SkillModType: u32,
    pub BaneDmgRace: u32,
    pub BaneDmgAmt: i32,
    pub BaneDmgBody: u32,
    pub Magic: bool,
    pub CastTime_: i32,
    pub ReqLevel: u8,
    pub BardType: u32,
    pub BardValue: i32,
    pub Light: i8,
    pub Delay: u8,
    pub RecLevel: u8,
    pub RecSkill: u8,
    pub ElemDmgType: u8,
    pub ElemDmgAmt: u8,
    pub Range: u8,
    pub Damage: u32,
    pub Color: u32,
    pub Classes: u32,
    pub Races: u32,
    pub MaxCharges: i16,
    pub ItemType: u8,
    pub SubType: i32,
    pub Material: u8,
    pub HerosForgeModel: u32,
    pub SellRate: f32,
    pub CastTime: u32,
    pub EliteMaterial: u32,
    pub ProcRate: i32,
    pub CombatEffects: i8,
    pub Shielding: i8,
    pub StunResist: i8,
    pub StrikeThrough: i8,
    pub ExtraDmgSkill: i32,
    pub ExtraDmgAmt: i32,
    pub SpellShield: i8,
    pub Avoidance: i8,
    pub Accuracy: i8,
    pub CharmFileID: u32,
    pub FactionMod1: i32,
    pub FactionMod2: i32,
    pub FactionMod3: i32,
    pub FactionMod4: i32,
    pub FactionAmt1: i32,
    pub FactionAmt2: i32,
    pub FactionAmt3: i32,
    pub FactionAmt4: i32,
    pub CharmFile: [u8; 32],
    pub AugType: u32,
    pub AugSlotType: [u8; 6],
    pub AugSlotVisible: [u8; 6],
    pub AugSlotUnk2: [u8; 6],
    pub LDoNTheme: u32,
    pub LDoNPrice: u32,
    pub LDoNSold: u32,
    pub BaneDmgRaceAmt: u32,
    pub AugRestrict: u32,
    pub Endur: i32,
    pub DotShielding: i32,
    pub Attack: i32,
    pub Regen: i32,
    pub ManaRegen: i32,
    pub EnduranceRegen: i32,
    pub Haste: i32,
    pub DamageShield: i32,
    pub RecastDelay: u32,
    pub RecastType: i32,
    pub AugDistiller: u32,
    pub Attuneable: bool,
    pub NoPet: bool,
    pub PotionBelt: bool,
    pub Stackable: bool,
    pub NoTransfer: bool,
    pub QuestItemFlag: bool,
    pub StackSize: i16,
    pub PotionBeltSlots: u8,
    pub Click: ItemEffect,
    pub Proc: ItemEffect,
    pub Worn: ItemEffect,
    pub Focus: ItemEffect,
    pub Scroll: ItemEffect,
    pub Bard: ItemEffect,
    pub Book: u8,
    pub BookType: u32,
    pub Filename: [u8; 33],
    pub SVCorruption: i32,
    pub Purity: u32,
    pub EvolvingItem: u8,
    pub EvolvingID: u32,
    pub EvolvingLevel: u8,
    pub EvolvingMax: u8,
    pub BackstabDmg: u32,
    pub DSMitigation: u32,
    pub HeroicStr: i32,
    pub HeroicInt: i32,
    pub HeroicWis: i32,
    pub HeroicAgi: i32,
    pub HeroicDex: i32,
    pub HeroicSta: i32,
    pub HeroicCha: i32,
    pub HeroicMR: i32,
    pub HeroicFR: i32,
    pub HeroicCR: i32,
    pub HeroicDR: i32,
    pub HeroicPR: i32,
    pub HeroicSVCorrup: i32,
    pub HealAmt: i32,
    pub SpellDmg: i32,
    pub LDoNSellBackRate: u32,
    pub ScriptFileID: u32,
    pub ExpendableArrow: u16,
    pub Clairvoyance: u32,
    pub ClickName: [u8; 65],
    pub ProcName: [u8; 65],
    pub WornName: [u8; 65],
    pub FocusName: [u8; 65],
    pub ScrollName: [u8; 65],
}
const _: () = assert!(size_of::<ItemData>() == 1332);
const _: () = assert!(offset_of!(ItemData, MinStatus) == 0);
const _: () = assert!(offset_of!(ItemData, Comment) == 1);
const _: () = assert!(offset_of!(ItemData, OriginalID) == 256);
const _: () = assert!(offset_of!(ItemData, Season) == 260);
const _: () = assert!(offset_of!(ItemData, ItemClass) == 262);
const _: () = assert!(offset_of!(ItemData, Name) == 263);
const _: () = assert!(offset_of!(ItemData, Lore) == 327);
const _: () = assert!(offset_of!(ItemData, IDFile) == 407);
const _: () = assert!(offset_of!(ItemData, ID) == 440);
const _: () = assert!(offset_of!(ItemData, Weight) == 444);
const _: () = assert!(offset_of!(ItemData, NoRent) == 448);
const _: () = assert!(offset_of!(ItemData, NoDrop) == 449);
const _: () = assert!(offset_of!(ItemData, Size) == 450);
const _: () = assert!(offset_of!(ItemData, Slots) == 452);
const _: () = assert!(offset_of!(ItemData, Price) == 456);
const _: () = assert!(offset_of!(ItemData, Icon) == 460);
const _: () = assert!(offset_of!(ItemData, LoreGroup) == 464);
const _: () = assert!(offset_of!(ItemData, LoreFlag) == 468);
const _: () = assert!(offset_of!(ItemData, PendingLoreFlag) == 469);
const _: () = assert!(offset_of!(ItemData, ArtifactFlag) == 470);
const _: () = assert!(offset_of!(ItemData, SummonedFlag) == 471);
const _: () = assert!(offset_of!(ItemData, FVNoDrop) == 472);
const _: () = assert!(offset_of!(ItemData, Favor) == 476);
const _: () = assert!(offset_of!(ItemData, GuildFavor) == 480);
const _: () = assert!(offset_of!(ItemData, PointType) == 484);
const _: () = assert!(offset_of!(ItemData, BagType) == 488);
const _: () = assert!(offset_of!(ItemData, BagSlots) == 489);
const _: () = assert!(offset_of!(ItemData, BagSize) == 490);
const _: () = assert!(offset_of!(ItemData, BagWR) == 491);
const _: () = assert!(offset_of!(ItemData, BenefitFlag) == 492);
const _: () = assert!(offset_of!(ItemData, Tradeskills) == 493);
const _: () = assert!(offset_of!(ItemData, CR) == 494);
const _: () = assert!(offset_of!(ItemData, DR) == 495);
const _: () = assert!(offset_of!(ItemData, PR) == 496);
const _: () = assert!(offset_of!(ItemData, MR) == 497);
const _: () = assert!(offset_of!(ItemData, FR) == 498);
const _: () = assert!(offset_of!(ItemData, AStr) == 499);
const _: () = assert!(offset_of!(ItemData, ASta) == 500);
const _: () = assert!(offset_of!(ItemData, AAgi) == 501);
const _: () = assert!(offset_of!(ItemData, ADex) == 502);
const _: () = assert!(offset_of!(ItemData, ACha) == 503);
const _: () = assert!(offset_of!(ItemData, AInt) == 504);
const _: () = assert!(offset_of!(ItemData, AWis) == 505);
const _: () = assert!(offset_of!(ItemData, HP) == 508);
const _: () = assert!(offset_of!(ItemData, Mana) == 512);
const _: () = assert!(offset_of!(ItemData, AC) == 516);
const _: () = assert!(offset_of!(ItemData, Deity) == 520);
const _: () = assert!(offset_of!(ItemData, SkillModValue) == 524);
const _: () = assert!(offset_of!(ItemData, SkillModMax) == 528);
const _: () = assert!(offset_of!(ItemData, SkillModType) == 532);
const _: () = assert!(offset_of!(ItemData, BaneDmgRace) == 536);
const _: () = assert!(offset_of!(ItemData, BaneDmgAmt) == 540);
const _: () = assert!(offset_of!(ItemData, BaneDmgBody) == 544);
const _: () = assert!(offset_of!(ItemData, Magic) == 548);
const _: () = assert!(offset_of!(ItemData, CastTime_) == 552);
const _: () = assert!(offset_of!(ItemData, ReqLevel) == 556);
const _: () = assert!(offset_of!(ItemData, BardType) == 560);
const _: () = assert!(offset_of!(ItemData, BardValue) == 564);
const _: () = assert!(offset_of!(ItemData, Light) == 568);
const _: () = assert!(offset_of!(ItemData, Delay) == 569);
const _: () = assert!(offset_of!(ItemData, RecLevel) == 570);
const _: () = assert!(offset_of!(ItemData, RecSkill) == 571);
const _: () = assert!(offset_of!(ItemData, ElemDmgType) == 572);
const _: () = assert!(offset_of!(ItemData, ElemDmgAmt) == 573);
const _: () = assert!(offset_of!(ItemData, Range) == 574);
const _: () = assert!(offset_of!(ItemData, Damage) == 576);
const _: () = assert!(offset_of!(ItemData, Color) == 580);
const _: () = assert!(offset_of!(ItemData, Classes) == 584);
const _: () = assert!(offset_of!(ItemData, Races) == 588);
const _: () = assert!(offset_of!(ItemData, MaxCharges) == 592);
const _: () = assert!(offset_of!(ItemData, ItemType) == 594);
const _: () = assert!(offset_of!(ItemData, SubType) == 596);
const _: () = assert!(offset_of!(ItemData, Material) == 600);
const _: () = assert!(offset_of!(ItemData, HerosForgeModel) == 604);
const _: () = assert!(offset_of!(ItemData, SellRate) == 608);
const _: () = assert!(offset_of!(ItemData, CastTime) == 612);
const _: () = assert!(offset_of!(ItemData, EliteMaterial) == 616);
const _: () = assert!(offset_of!(ItemData, ProcRate) == 620);
const _: () = assert!(offset_of!(ItemData, CombatEffects) == 624);
const _: () = assert!(offset_of!(ItemData, Shielding) == 625);
const _: () = assert!(offset_of!(ItemData, StunResist) == 626);
const _: () = assert!(offset_of!(ItemData, StrikeThrough) == 627);
const _: () = assert!(offset_of!(ItemData, ExtraDmgSkill) == 628);
const _: () = assert!(offset_of!(ItemData, ExtraDmgAmt) == 632);
const _: () = assert!(offset_of!(ItemData, SpellShield) == 636);
const _: () = assert!(offset_of!(ItemData, Avoidance) == 637);
const _: () = assert!(offset_of!(ItemData, Accuracy) == 638);
const _: () = assert!(offset_of!(ItemData, CharmFileID) == 640);
const _: () = assert!(offset_of!(ItemData, FactionMod1) == 644);
const _: () = assert!(offset_of!(ItemData, FactionMod2) == 648);
const _: () = assert!(offset_of!(ItemData, FactionMod3) == 652);
const _: () = assert!(offset_of!(ItemData, FactionMod4) == 656);
const _: () = assert!(offset_of!(ItemData, FactionAmt1) == 660);
const _: () = assert!(offset_of!(ItemData, FactionAmt2) == 664);
const _: () = assert!(offset_of!(ItemData, FactionAmt3) == 668);
const _: () = assert!(offset_of!(ItemData, FactionAmt4) == 672);
const _: () = assert!(offset_of!(ItemData, CharmFile) == 676);
const _: () = assert!(offset_of!(ItemData, AugType) == 708);
const _: () = assert!(offset_of!(ItemData, AugSlotType) == 712);
const _: () = assert!(offset_of!(ItemData, AugSlotVisible) == 718);
const _: () = assert!(offset_of!(ItemData, AugSlotUnk2) == 724);
const _: () = assert!(offset_of!(ItemData, LDoNTheme) == 732);
const _: () = assert!(offset_of!(ItemData, LDoNPrice) == 736);
const _: () = assert!(offset_of!(ItemData, LDoNSold) == 740);
const _: () = assert!(offset_of!(ItemData, BaneDmgRaceAmt) == 744);
const _: () = assert!(offset_of!(ItemData, AugRestrict) == 748);
const _: () = assert!(offset_of!(ItemData, Endur) == 752);
const _: () = assert!(offset_of!(ItemData, DotShielding) == 756);
const _: () = assert!(offset_of!(ItemData, Attack) == 760);
const _: () = assert!(offset_of!(ItemData, Regen) == 764);
const _: () = assert!(offset_of!(ItemData, ManaRegen) == 768);
const _: () = assert!(offset_of!(ItemData, EnduranceRegen) == 772);
const _: () = assert!(offset_of!(ItemData, Haste) == 776);
const _: () = assert!(offset_of!(ItemData, DamageShield) == 780);
const _: () = assert!(offset_of!(ItemData, RecastDelay) == 784);
const _: () = assert!(offset_of!(ItemData, RecastType) == 788);
const _: () = assert!(offset_of!(ItemData, AugDistiller) == 792);
const _: () = assert!(offset_of!(ItemData, Attuneable) == 796);
const _: () = assert!(offset_of!(ItemData, NoPet) == 797);
const _: () = assert!(offset_of!(ItemData, PotionBelt) == 798);
const _: () = assert!(offset_of!(ItemData, Stackable) == 799);
const _: () = assert!(offset_of!(ItemData, NoTransfer) == 800);
const _: () = assert!(offset_of!(ItemData, QuestItemFlag) == 801);
const _: () = assert!(offset_of!(ItemData, StackSize) == 802);
const _: () = assert!(offset_of!(ItemData, PotionBeltSlots) == 804);
const _: () = assert!(offset_of!(ItemData, Click) == 808);
const _: () = assert!(offset_of!(ItemData, Proc) == 816);
const _: () = assert!(offset_of!(ItemData, Worn) == 824);
const _: () = assert!(offset_of!(ItemData, Focus) == 832);
const _: () = assert!(offset_of!(ItemData, Scroll) == 840);
const _: () = assert!(offset_of!(ItemData, Bard) == 848);
const _: () = assert!(offset_of!(ItemData, Book) == 856);
const _: () = assert!(offset_of!(ItemData, BookType) == 860);
const _: () = assert!(offset_of!(ItemData, Filename) == 864);
const _: () = assert!(offset_of!(ItemData, SVCorruption) == 900);
const _: () = assert!(offset_of!(ItemData, Purity) == 904);
const _: () = assert!(offset_of!(ItemData, EvolvingItem) == 908);
const _: () = assert!(offset_of!(ItemData, EvolvingID) == 912);
const _: () = assert!(offset_of!(ItemData, EvolvingLevel) == 916);
const _: () = assert!(offset_of!(ItemData, EvolvingMax) == 917);
const _: () = assert!(offset_of!(ItemData, BackstabDmg) == 920);
const _: () = assert!(offset_of!(ItemData, DSMitigation) == 924);
const _: () = assert!(offset_of!(ItemData, HeroicStr) == 928);
const _: () = assert!(offset_of!(ItemData, HeroicInt) == 932);
const _: () = assert!(offset_of!(ItemData, HeroicWis) == 936);
const _: () = assert!(offset_of!(ItemData, HeroicAgi) == 940);
const _: () = assert!(offset_of!(ItemData, HeroicDex) == 944);
const _: () = assert!(offset_of!(ItemData, HeroicSta) == 948);
const _: () = assert!(offset_of!(ItemData, HeroicCha) == 952);
const _: () = assert!(offset_of!(ItemData, HeroicMR) == 956);
const _: () = assert!(offset_of!(ItemData, HeroicFR) == 960);
const _: () = assert!(offset_of!(ItemData, HeroicCR) == 964);
const _: () = assert!(offset_of!(ItemData, HeroicDR) == 968);
const _: () = assert!(offset_of!(ItemData, HeroicPR) == 972);
const _: () = assert!(offset_of!(ItemData, HeroicSVCorrup) == 976);
const _: () = assert!(offset_of!(ItemData, HealAmt) == 980);
const _: () = assert!(offset_of!(ItemData, SpellDmg) == 984);
const _: () = assert!(offset_of!(ItemData, LDoNSellBackRate) == 988);
const _: () = assert!(offset_of!(ItemData, ScriptFileID) == 992);
const _: () = assert!(offset_of!(ItemData, ExpendableArrow) == 996);
const _: () = assert!(offset_of!(ItemData, Clairvoyance) == 1000);
const _: () = assert!(offset_of!(ItemData, ClickName) == 1004);
const _: () = assert!(offset_of!(ItemData, ProcName) == 1069);
const _: () = assert!(offset_of!(ItemData, WornName) == 1134);
const _: () = assert!(offset_of!(ItemData, FocusName) == 1199);
const _: () = assert!(offset_of!(ItemData, ScrollName) == 1264);

/// `SPDat_Spell_Struct`, 1088 bytes.
#[repr(C)]
pub struct SpellData {
    pub id: i32,
    pub name: [u8; 64],
    pub player_1: [u8; 32],
    pub teleport_zone: [u8; 64],
    pub you_cast: [u8; 64],
    pub other_casts: [u8; 64],
    pub cast_on_you: [u8; 64],
    pub cast_on_other: [u8; 64],
    pub spell_fades: [u8; 64],
    pub range: f32,
    pub aoe_range: f32,
    pub push_back: f32,
    pub push_up: f32,
    pub cast_time: u32,
    pub recovery_time: u32,
    pub recast_time: u32,
    pub buff_duration_formula: u32,
    pub buff_duration: u32,
    pub aoe_duration: u32,
    pub mana: i32,
    pub base_value: [i32; 12],
    pub limit_value: [i32; 12],
    pub max_value: [i32; 12],
    pub component: [i32; 4],
    pub component_count: [i32; 4],
    pub no_expend_reagent: [i32; 4],
    pub formula: [u32; 12],
    pub good_effect: i8,
    pub activated: i32,
    pub resist_type: i32,
    pub effect_id: [i32; 12],
    pub target_type: i32,
    pub base_difficulty: i32,
    pub skill: i32,
    pub zone_type: i8,
    pub environment_type: i8,
    pub time_of_day: i8,
    pub classes: [u8; 16],
    pub casting_animation: u8,
    pub spell_affect_index: u16,
    pub disallow_sit: i8,
    pub deity_agnostic: i8,
    pub deities: [i8; 16],
    pub new_icon: i16,
    pub uninterruptable: bool,
    pub resist_difficulty: i16,
    pub unstackable_dot: bool,
    pub recourse_link: u16,
    pub no_partial_resist: bool,
    pub short_buff_box: i8,
    pub description_id: i32,
    pub type_description_id: i32,
    pub effect_description_id: i32,
    pub npc_no_los: bool,
    pub feedbackable: bool,
    pub reflectable: bool,
    pub bonus_hate: i32,
    pub ldon_trap: bool,
    pub endurance_cost: i32,
    pub timer_id: i16,
    pub is_discipline: bool,
    pub hate_added: i32,
    pub endurance_upkeep: i32,
    pub hit_number_type: i32,
    pub hit_number: i32,
    pub pvp_resist_base: i32,
    pub pvp_resist_per_level: i32,
    pub pvp_resist_cap: i32,
    pub spell_category: i32,
    pub pvp_duration: i32,
    pub pvp_duration_cap: i32,
    pub pcnpc_only_flag: i32,
    pub cast_not_standing: bool,
    pub can_mgb: bool,
    pub dispel_flag: i32,
    pub min_resist: i32,
    pub max_resist: i32,
    pub viral_targets: u8,
    pub viral_timer: u8,
    pub nimbus_effect: i32,
    pub directional_start: f32,
    pub directional_end: f32,
    pub sneak: bool,
    pub not_focusable: bool,
    pub no_detrimental_spell_aggro: bool,
    pub suspendable: bool,
    pub viral_range: i32,
    pub song_cap: i32,
    pub no_block: bool,
    pub spell_group: i32,
    pub rank: i32,
    pub no_resist: i32,
    pub cast_restriction: i32,
    pub allow_rest: bool,
    pub can_cast_in_combat: bool,
    pub can_cast_out_of_combat: bool,
    pub override_crit_chance: i32,
    pub aoe_max_targets: i32,
    pub no_heal_damage_item_mod: i32,
    pub caster_requirement_id: i32,
    pub spell_class: i32,
    pub spell_subclass: i32,
    pub persist_death: bool,
    pub min_distance: f32,
    pub min_distance_mod: f32,
    pub max_distance: f32,
    pub max_distance_mod: f32,
    pub min_range: f32,
    pub no_remove: bool,
    pub damage_shield_type: u8,
}
const _: () = assert!(size_of::<SpellData>() == 1088);
const _: () = assert!(offset_of!(SpellData, id) == 0);
const _: () = assert!(offset_of!(SpellData, name) == 4);
const _: () = assert!(offset_of!(SpellData, player_1) == 68);
const _: () = assert!(offset_of!(SpellData, teleport_zone) == 100);
const _: () = assert!(offset_of!(SpellData, you_cast) == 164);
const _: () = assert!(offset_of!(SpellData, other_casts) == 228);
const _: () = assert!(offset_of!(SpellData, cast_on_you) == 292);
const _: () = assert!(offset_of!(SpellData, cast_on_other) == 356);
const _: () = assert!(offset_of!(SpellData, spell_fades) == 420);
const _: () = assert!(offset_of!(SpellData, range) == 484);
const _: () = assert!(offset_of!(SpellData, aoe_range) == 488);
const _: () = assert!(offset_of!(SpellData, push_back) == 492);
const _: () = assert!(offset_of!(SpellData, push_up) == 496);
const _: () = assert!(offset_of!(SpellData, cast_time) == 500);
const _: () = assert!(offset_of!(SpellData, recovery_time) == 504);
const _: () = assert!(offset_of!(SpellData, recast_time) == 508);
const _: () = assert!(offset_of!(SpellData, buff_duration_formula) == 512);
const _: () = assert!(offset_of!(SpellData, buff_duration) == 516);
const _: () = assert!(offset_of!(SpellData, aoe_duration) == 520);
const _: () = assert!(offset_of!(SpellData, mana) == 524);
const _: () = assert!(offset_of!(SpellData, base_value) == 528);
const _: () = assert!(offset_of!(SpellData, limit_value) == 576);
const _: () = assert!(offset_of!(SpellData, max_value) == 624);
const _: () = assert!(offset_of!(SpellData, component) == 672);
const _: () = assert!(offset_of!(SpellData, component_count) == 688);
const _: () = assert!(offset_of!(SpellData, no_expend_reagent) == 704);
const _: () = assert!(offset_of!(SpellData, formula) == 720);
const _: () = assert!(offset_of!(SpellData, good_effect) == 768);
const _: () = assert!(offset_of!(SpellData, activated) == 772);
const _: () = assert!(offset_of!(SpellData, resist_type) == 776);
const _: () = assert!(offset_of!(SpellData, effect_id) == 780);
const _: () = assert!(offset_of!(SpellData, target_type) == 828);
const _: () = assert!(offset_of!(SpellData, base_difficulty) == 832);
const _: () = assert!(offset_of!(SpellData, skill) == 836);
const _: () = assert!(offset_of!(SpellData, zone_type) == 840);
const _: () = assert!(offset_of!(SpellData, environment_type) == 841);
const _: () = assert!(offset_of!(SpellData, time_of_day) == 842);
const _: () = assert!(offset_of!(SpellData, classes) == 843);
const _: () = assert!(offset_of!(SpellData, casting_animation) == 859);
const _: () = assert!(offset_of!(SpellData, spell_affect_index) == 860);
const _: () = assert!(offset_of!(SpellData, disallow_sit) == 862);
const _: () = assert!(offset_of!(SpellData, deity_agnostic) == 863);
const _: () = assert!(offset_of!(SpellData, deities) == 864);
const _: () = assert!(offset_of!(SpellData, new_icon) == 880);
const _: () = assert!(offset_of!(SpellData, uninterruptable) == 882);
const _: () = assert!(offset_of!(SpellData, resist_difficulty) == 884);
const _: () = assert!(offset_of!(SpellData, unstackable_dot) == 886);
const _: () = assert!(offset_of!(SpellData, recourse_link) == 888);
const _: () = assert!(offset_of!(SpellData, no_partial_resist) == 890);
const _: () = assert!(offset_of!(SpellData, short_buff_box) == 891);
const _: () = assert!(offset_of!(SpellData, description_id) == 892);
const _: () = assert!(offset_of!(SpellData, type_description_id) == 896);
const _: () = assert!(offset_of!(SpellData, effect_description_id) == 900);
const _: () = assert!(offset_of!(SpellData, npc_no_los) == 904);
const _: () = assert!(offset_of!(SpellData, feedbackable) == 905);
const _: () = assert!(offset_of!(SpellData, reflectable) == 906);
const _: () = assert!(offset_of!(SpellData, bonus_hate) == 908);
const _: () = assert!(offset_of!(SpellData, ldon_trap) == 912);
const _: () = assert!(offset_of!(SpellData, endurance_cost) == 916);
const _: () = assert!(offset_of!(SpellData, timer_id) == 920);
const _: () = assert!(offset_of!(SpellData, is_discipline) == 922);
const _: () = assert!(offset_of!(SpellData, hate_added) == 924);
const _: () = assert!(offset_of!(SpellData, endurance_upkeep) == 928);
const _: () = assert!(offset_of!(SpellData, hit_number_type) == 932);
const _: () = assert!(offset_of!(SpellData, hit_number) == 936);
const _: () = assert!(offset_of!(SpellData, pvp_resist_base) == 940);
const _: () = assert!(offset_of!(SpellData, pvp_resist_per_level) == 944);
const _: () = assert!(offset_of!(SpellData, pvp_resist_cap) == 948);
const _: () = assert!(offset_of!(SpellData, spell_category) == 952);
const _: () = assert!(offset_of!(SpellData, pvp_duration) == 956);
const _: () = assert!(offset_of!(SpellData, pvp_duration_cap) == 960);
const _: () = assert!(offset_of!(SpellData, pcnpc_only_flag) == 964);
const _: () = assert!(offset_of!(SpellData, cast_not_standing) == 968);
const _: () = assert!(offset_of!(SpellData, can_mgb) == 969);
const _: () = assert!(offset_of!(SpellData, dispel_flag) == 972);
const _: () = assert!(offset_of!(SpellData, min_resist) == 976);
const _: () = assert!(offset_of!(SpellData, max_resist) == 980);
const _: () = assert!(offset_of!(SpellData, viral_targets) == 984);
const _: () = assert!(offset_of!(SpellData, viral_timer) == 985);
const _: () = assert!(offset_of!(SpellData, nimbus_effect) == 988);
const _: () = assert!(offset_of!(SpellData, directional_start) == 992);
const _: () = assert!(offset_of!(SpellData, directional_end) == 996);
const _: () = assert!(offset_of!(SpellData, sneak) == 1000);
const _: () = assert!(offset_of!(SpellData, not_focusable) == 1001);
const _: () = assert!(offset_of!(SpellData, no_detrimental_spell_aggro) == 1002);
const _: () = assert!(offset_of!(SpellData, suspendable) == 1003);
const _: () = assert!(offset_of!(SpellData, viral_range) == 1004);
const _: () = assert!(offset_of!(SpellData, song_cap) == 1008);
const _: () = assert!(offset_of!(SpellData, no_block) == 1012);
const _: () = assert!(offset_of!(SpellData, spell_group) == 1016);
const _: () = assert!(offset_of!(SpellData, rank) == 1020);
const _: () = assert!(offset_of!(SpellData, no_resist) == 1024);
const _: () = assert!(offset_of!(SpellData, cast_restriction) == 1028);
const _: () = assert!(offset_of!(SpellData, allow_rest) == 1032);
const _: () = assert!(offset_of!(SpellData, can_cast_in_combat) == 1033);
const _: () = assert!(offset_of!(SpellData, can_cast_out_of_combat) == 1034);
const _: () = assert!(offset_of!(SpellData, override_crit_chance) == 1036);
const _: () = assert!(offset_of!(SpellData, aoe_max_targets) == 1040);
const _: () = assert!(offset_of!(SpellData, no_heal_damage_item_mod) == 1044);
const _: () = assert!(offset_of!(SpellData, caster_requirement_id) == 1048);
const _: () = assert!(offset_of!(SpellData, spell_class) == 1052);
const _: () = assert!(offset_of!(SpellData, spell_subclass) == 1056);
const _: () = assert!(offset_of!(SpellData, persist_death) == 1060);
const _: () = assert!(offset_of!(SpellData, min_distance) == 1064);
const _: () = assert!(offset_of!(SpellData, min_distance_mod) == 1068);
const _: () = assert!(offset_of!(SpellData, max_distance) == 1072);
const _: () = assert!(offset_of!(SpellData, max_distance_mod) == 1076);
const _: () = assert!(offset_of!(SpellData, min_range) == 1080);
const _: () = assert!(offset_of!(SpellData, no_remove) == 1084);
const _: () = assert!(offset_of!(SpellData, damage_shield_type) == 1085);
