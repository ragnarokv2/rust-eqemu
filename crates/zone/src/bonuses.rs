//! zone/bonuses.cpp: Mob::CalcItemBonuses / AddItemBonuses (the item stats; the worn and focus spell
//! effects are collected here for `refresh_worn_fx`) and Mob::CalcHeroicBonuses. Only what the
//! vitals (max HP/mana/endurance, regen) and the stats need is kept in [`ItemBonuses`]; the combat
//! snapshot takes the same numbers through [`ItemBonuses::to_stat_bonuses`].

use eq_formulas::StatBonuses;

use crate::client::Client;
use crate::item_data::ItemDataExt;
use crate::item_instance::ItemInstance;
use crate::rules::Rules;

/// The slots CalcItemBonuses walks: BONUS_BEGIN..BONUS_SKILL_END (charm .. ammo, RoF2 numbering).
const BONUS_END: i16 = 22;
const SLOT_AMMO: i16 = 22;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemBonuses {
    /// the worn effect spells of the equipment and their levels (`ApplySpellsBonuses` takes them in order)
    /// (spell, level, additive)
    pub worn_effects: Vec<(u16, u8, bool)>,
    /// `Focus.Effect` of `ItemEffectFocus` items: the non-focus effects of the spell apply as bonuses too
    pub focus_effects: Vec<(u16, u8)>,
    pub hp: i64,
    pub mana: i64,
    pub endurance: i64,
    pub ac: i32,
    pub atk: i32,
    /// STR STA DEX AGI INT WIS CHA (the item stats plus their heroic part)
    pub stat: [i32; 7],
    pub heroic: [i32; 7],
    pub stat_cap_mod: [i32; 7],
    /// singing, brass, stringed, percussion and wind instrument mods (item BardType / BardValue, tenths)
    pub bard: [i32; 5],
    /// MR FR CR PR DR Corrup
    pub resist: [i32; 6],
    /// the heroic part of MR FR CR PR DR Corrup (HeroicMR..) and the resist cap mods (item HeroicMR..)
    pub heroic_resist: [i32; 6],
    pub resist_cap_mod: [i32; 6],
    /// `SkillDamageAmount[skill]` of the item extra damage (ExtraDmgSkill / ExtraDmgAmt)
    pub skill_damage_amount: std::collections::BTreeMap<usize, i32>,
    /// `skillmod[SkillModType]`: the strongest item skill modifier per skill (read by `modded_skill`)
    pub skillmod: std::collections::BTreeMap<usize, i32>,
    /// `item_faction_bonuses`: the best raise or cut per faction id of the worn items (`AddItemFactionBonus`)
    pub faction: std::collections::BTreeMap<u32, i32>,
    pub hp_regen: i32,
    pub mana_regen: i32,
    pub end_regen: i32,
    pub damage_shield: i32,
    pub spell_shield: i32,
    pub melee_mitigation: i32,
    pub stun_resist: i32,
    pub strike_through: i32,
    pub avoid_melee_chance: i32,
    pub hit_chance: i32,
    pub proc_chance: i32,
    pub dot_shielding: i32,
    pub heal_amt: i32,
    pub spell_dmg: i32,
    pub clairvoyance: i32,
    pub ds_mitigation: i32,
    pub haste: i32,
    // CalcHeroicBonuses
    pub heroic_max_hp: i64,
    pub heroic_max_mana: i64,
    pub heroic_max_end: i64,
    pub heroic_hp_regen: i64,
    pub heroic_mana_regen: i64,
    pub heroic_end_regen: i64,
    pub heroic_str_shield_ac: i32,
    pub heroic_agi_avoidance: i32,
    pub heroic_str_melee_damage: i32,
    pub heroic_dex_ranged_damage: i32,
}

/// Mob::CalcRecommendedLevelBonus
/// `EQ::skills::GetExtraDamageSkills`: backstab, bash, dragon punch (tail rake), eagle strike, flying kick,
/// kick, round kick, tiger claw, frenzy
const EXTRA_DAMAGE_SKILLS: [usize; 9] = [8, 10, 21, 23, 26, 30, 38, 52, 74];

pub fn recommended_level_bonus(current_level: u8, recommended_level: i32, base_stat: i32) -> i32 {
    let current = i32::from(current_level);
    if recommended_level != 0 && current < recommended_level {
        let mut m = (current * 10000 / recommended_level).wrapping_mul(base_stat);
        m += if m < 0 { -5000 } else { 5000 };
        return m / 10000;
    }
    0
}

fn max_rec_level(inst: &ItemInstance) -> i32 {
    (0..6)
        .filter_map(|i| inst.augment(i))
        .map(|a| i32::from(a.item.RecLevel))
        .fold(i32::from(inst.item.RecLevel), i32::max)
}

fn max_req_level(inst: &ItemInstance) -> i32 {
    (0..6)
        .filter_map(|i| inst.augment(i))
        .map(|a| i32::from(a.item.ReqLevel))
        .fold(i32::from(inst.item.ReqLevel), i32::max)
}

/// The items `Client::CalcEdibleBonuses` counts: the first food and the first drink in the general slots,
/// then in the general bags.
fn edible_items(c: &Client) -> Vec<&ItemInstance> {
    let (mut food, mut drink) = (false, false);
    let mut out = vec![];
    for inst in c.items.inv.general_items() {
        if food && drink {
            break;
        }
        if !inst.item.is_class_common() {
            continue;
        }
        match inst.item.ItemType {
            14 if !food => food = true,
            15 if !drink => drink = true,
            _ => continue,
        }
        out.push(inst);
    }
    out
}

/// `Mob::GetItemFactionBonus(faction_id)` of a client: what `Client::CalcItemBonuses` leaves in
/// `item_faction_bonuses` for the faction. The items are those whose bonuses count (worn and able to be
/// worn, the required level met, their augments, the tribute items, the food and drink); of the four
/// `FactionMod` / `FactionAmt` pairs of an item the one for the faction counts, and among the items the
/// largest raise, or the largest cut (`Mob::AddItemFactionBonus`).
pub fn item_faction_bonus(c: &Client, faction_id: i32) -> i32 {
    fn add(
        c: &Client,
        inst: &ItemInstance,
        is_augment: bool,
        is_tribute: bool,
        f: i32,
        cur: &mut i32,
    ) {
        let item = &inst.item;
        if !item.is_class_common() || (item.AugType == 0 && is_augment) {
            return;
        }
        if !is_tribute
            && !item.is_equipable_mask(c.pp.race as u16, u16::from(c.class_), c.class_mask)
            && item.ItemType != 14
            && item.ItemType != 15
        {
            return;
        }
        if i32::from(c.level) < max_req_level(inst) {
            return;
        }
        for (m, amt) in [
            (item.FactionMod1, item.FactionAmt1),
            (item.FactionMod2, item.FactionAmt2),
            (item.FactionMod3, item.FactionAmt3),
            (item.FactionMod4, item.FactionAmt4),
        ] {
            if m != 0 && m == f && ((amt > 0 && amt > *cur) || (amt < 0 && amt < *cur)) {
                *cur = amt;
            }
        }
        if !is_augment {
            for i in 0..6 {
                if let Some(aug) = inst.augment(i) {
                    add(c, aug, true, false, f, cur);
                }
            }
        }
    }
    use crate::inventory_profile::invslot;
    let mut cur = 0;
    for slot in 0..=BONUS_END {
        if slot == SLOT_AMMO {
            continue;
        }
        if let Some(inst) = c.items.inv.get(slot) {
            add(c, inst, false, false, faction_id, &mut cur);
        }
    }
    for (slot, inst) in &c.bonus_items {
        if c.items.inv.get(*slot).is_none() {
            add(c, inst, false, false, faction_id, &mut cur);
        }
    }
    let tribute = if c.pp.tribute_active != 0 {
        invslot::TRIBUTE_BEGIN..=invslot::TRIBUTE_END
    } else {
        #[allow(clippy::reversed_empty_ranges)]
        {
            1..=0
        }
    };
    for slot in (invslot::GUILD_TRIBUTE_BEGIN..=invslot::GUILD_TRIBUTE_END).chain(tribute) {
        if let Some(inst) = c.items.inv.get(slot) {
            add(c, inst, false, true, faction_id, &mut cur);
        }
    }
    for inst in edible_items(c) {
        add(c, inst, false, false, faction_id, &mut cur);
    }
    cur
}

struct Ctx<'a> {
    level: u8,
    race: u16,
    class: u8,
    class_mask: u32,
    rules: &'a Rules,
    /// itembonuses.ItemATKCap + the spell and AA parts
    atk_cap_extra: i32,
    /// a client (the equip and level checks and the caps of `CalcCappedItemBonus` apply) or an NPC
    is_client: bool,
    /// `Items:NPCUseRecommendedLevels`
    npc_recommended: bool,
    /// `Spells:NPC_UseFocusFromItems`
    npc_focus: bool,
    /// a merc: `IsOfClientBotMerc()` (the caps of `CalcCappedItemBonus`, the focus items), no equip or level checks
    is_merc: bool,
}

/// Mob::AddItemBonuses for a client. `recommended_override` is the parent's level for augments.
fn add_item(
    cx: &Ctx,
    b: &mut ItemBonuses,
    inst: &ItemInstance,
    is_augment: bool,
    recommended_override: i32,
    is_tribute: bool,
) {
    let item = &inst.item;
    if !item.is_class_common() || (item.AugType == 0 && is_augment) {
        return;
    }
    // IsClient && !IsEquipable(base race, class): food and drink still count
    if cx.is_client
        && !is_tribute
        && !item.is_equipable_mask(cx.race, u16::from(cx.class), cx.class_mask)
        && item.ItemType != 14 /* food */
        && item.ItemType != 15
    /* drink */
    {
        return;
    }
    let level = i32::from(cx.level);
    if cx.is_client && level < max_req_level(inst) {
        return;
    }
    let recommended = if is_augment {
        recommended_override
    } else {
        max_rec_level(inst)
    };
    let meets = (!cx.is_client && !cx.npc_recommended) || level >= recommended;
    let bonus = |v: i32| -> i32 {
        if meets {
            v
        } else {
            recommended_level_bonus(cx.level, recommended, v)
        }
    };
    // CalcCappedItemBonus: only a client, bot or merc is capped
    let capped = |cur: i32, v: i32, cap: i32| -> i32 {
        if cx.is_client || cx.is_merc {
            cap.min(cur + bonus(v))
        } else {
            cur + bonus(v)
        }
    };

    b.hp += i64::from(bonus(item.HP));
    b.mana += i64::from(bonus(item.Mana));
    b.endurance += i64::from(bonus(item.Endur));
    b.ac += bonus(item.AC);
    let (a, h) = (
        [
            item.AStr as i32,
            item.ASta as i32,
            item.ADex as i32,
            item.AAgi as i32,
            item.AInt as i32,
            item.AWis as i32,
            item.ACha as i32,
        ],
        [
            item.HeroicStr,
            item.HeroicSta,
            item.HeroicDex,
            item.HeroicAgi,
            item.HeroicInt,
            item.HeroicWis,
            item.HeroicCha,
        ],
    );
    for i in 0..7 {
        b.stat[i] += bonus(a[i] + h[i]);
        b.heroic[i] += bonus(h[i]);
        b.stat_cap_mod[i] += h[i];
    }
    let r = [
        (item.MR as i32, item.HeroicMR),
        (item.FR as i32, item.HeroicFR),
        (item.CR as i32, item.HeroicCR),
        (item.PR as i32, item.HeroicPR),
        (item.DR as i32, item.HeroicDR),
        (item.SVCorruption, item.HeroicSVCorrup),
    ];
    for (i, (v, hv)) in r.into_iter().enumerate() {
        b.resist[i] += bonus(v + hv);
    }
    for (i, (_, hv)) in r.into_iter().enumerate() {
        b.heroic_resist[i] += bonus(hv);
        b.resist_cap_mod[i] += hv;
    }
    // ExtraDmgAmt / ExtraDmgSkill: flat damage for one skill, or ALL_SKILLS (-1) for every skill of
    // `EQ::skills::GetExtraDamageSkills`
    if item.ExtraDmgAmt != 0 && item.ExtraDmgSkill <= eq_formulas::mob::HIGHEST_SKILL as i32 {
        let skills: &[usize] = if item.ExtraDmgSkill == -1 {
            &EXTRA_DAMAGE_SKILLS
        } else if item.ExtraDmgSkill >= 0 {
            &[item.ExtraDmgSkill as usize]
        } else {
            &[]
        };
        for &skill in skills {
            let cur = b.skill_damage_amount.entry(skill).or_insert(0);
            *cur = capped(
                *cur,
                item.ExtraDmgAmt,
                cx.rules.i("Character:ItemExtraDmgCap"),
            );
        }
    }
    // SkillModValue / SkillModType: the largest raise or the largest cut per skill
    if item.SkillModValue != 0 && (item.SkillModType as usize) <= eq_formulas::mob::HIGHEST_SKILL {
        let cur = b.skillmod.entry(item.SkillModType as usize).or_insert(0);
        if (item.SkillModValue > 0 && *cur < item.SkillModValue)
            || (item.SkillModValue < 0 && *cur > item.SkillModValue)
        {
            *cur = item.SkillModValue;
        }
    }
    // FactionMod1..4 / FactionAmt1..4: `AddItemFactionBonus` keeps the largest raise and the largest cut per faction
    for (m, a) in [
        (item.FactionMod1, item.FactionAmt1),
        (item.FactionMod2, item.FactionAmt2),
        (item.FactionMod3, item.FactionAmt3),
        (item.FactionMod4, item.FactionAmt4),
    ] {
        if m == 0 {
            continue;
        }
        let cur = b.faction.get(&(m as u32)).copied().unwrap_or(0);
        if (a > 0 && a > cur) || (a < 0 && a < cur) {
            b.faction.insert(m as u32, a);
        }
    }
    // the worn effect (`ItemEffectWorn`) is a spell whose effects join the item bonuses
    // Spells:AdditiveBonusWornType: that worn type (2 = every worn effect) stacks its effects
    let additive_type = cx.rules.i("Spells:AdditiveBonusWornType");
    // Mob::AdditiveWornBonuses: an additive worn effect adds up instead of keeping the best
    let additive = additive_type != 0 && i32::from(item.Worn.Type) == additive_type;
    if item.Worn.Effect > 0 && (item.Worn.Type == 2 || additive) {
        b.worn_effects
            .push((item.Worn.Effect as u16, item.Worn.Level, additive));
    }
    // a focus effect item (`ItemEffectFocus`, 6): its spell goes through ApplySpellsBonuses with no worn type
    if item.Focus.Effect > 0 && item.Focus.Type == 6 && (cx.is_client || cx.is_merc || cx.npc_focus)
    {
        b.focus_effects
            .push((item.Focus.Effect as u16, item.Focus.Level));
    }
    b.hp_regen += bonus(item.Regen);
    b.mana_regen += bonus(item.ManaRegen);
    b.end_regen += bonus(item.EnduranceRegen);

    let ru = |n: &str| cx.rules.i(n);
    b.atk = capped(
        b.atk,
        item.Attack,
        ru("Character:ItemATKCap") + cx.atk_cap_extra,
    );
    // BardType: the instrument (or all instruments) the item improves
    let bard_types: &[usize] = match item.BardType {
        51 => &[0, 1, 2, 3, 4],
        50 => &[0],
        25 => &[1],
        24 => &[2],
        26 => &[3],
        23 => &[4],
        _ => &[],
    };
    for &i in bard_types {
        if item.BardValue > b.bard[i] {
            b.bard[i] = item.BardValue;
        }
    }
    b.damage_shield = capped(
        b.damage_shield,
        item.DamageShield,
        ru("Character:ItemDamageShieldCap"),
    );
    b.spell_shield = capped(
        b.spell_shield,
        item.SpellShield as i32,
        ru("Character:ItemSpellShieldingCap"),
    );
    b.melee_mitigation = capped(
        b.melee_mitigation,
        item.Shielding as i32,
        ru("Character:ItemShieldingCap"),
    );
    b.stun_resist = capped(
        b.stun_resist,
        item.StunResist as i32,
        ru("Character:ItemStunResistCap"),
    );
    b.strike_through = capped(
        b.strike_through,
        item.StrikeThrough as i32,
        ru("Character:ItemStrikethroughCap"),
    );
    b.avoid_melee_chance = capped(
        b.avoid_melee_chance,
        item.Avoidance as i32,
        ru("Character:ItemAvoidanceCap"),
    );
    b.hit_chance = capped(
        b.hit_chance,
        item.Accuracy as i32,
        ru("Character:ItemAccuracyCap"),
    );
    b.proc_chance = capped(
        b.proc_chance,
        item.CombatEffects as i32,
        ru("Character:ItemCombatEffectsCap"),
    );
    b.dot_shielding = capped(
        b.dot_shielding,
        item.DotShielding,
        ru("Character:ItemDoTShieldingCap"),
    );
    b.heal_amt = capped(b.heal_amt, item.HealAmt, ru("Character:ItemHealAmtCap"));
    b.spell_dmg = capped(b.spell_dmg, item.SpellDmg, ru("Character:ItemSpellDmgCap"));
    b.clairvoyance = capped(
        b.clairvoyance,
        item.Clairvoyance as i32,
        ru("Character:ItemClairvoyanceCap"),
    );
    b.ds_mitigation = capped(
        b.ds_mitigation,
        item.DSMitigation as i32,
        ru("Character:ItemDSMitigationCap"),
    );
    if b.haste < item.Haste {
        b.haste = item.Haste;
    }
    // the item faction bonuses are `item_faction_bonus`, asked per faction
    if !is_augment {
        for i in 0..6 {
            if let Some(aug) = inst.augment(i) {
                add_item(cx, b, aug, true, recommended, false);
            }
        }
    }
}

/// SE 341 (`ItemATKCap`) from the AAs, the buffs and the worn effects: what the item ATK cap rule
/// is raised by
fn atk_cap_extra(c: &Client) -> i32 {
    c.aa.bonuses.more.item_atk_cap
        + c.buffs.stats.more.item_atk_cap
        + c.vitals
            .worn_fx
            .iter()
            .filter(|f| f.id == 341)
            .map(|f| f.value)
            .sum::<i32>()
}

impl Client {
    /// Client::CalcItemATKCap: `Character:ItemATKCap` and the SE 341 bonuses
    pub fn item_atk_cap(&self, rules: &Rules) -> i32 {
        rules.i("Character:ItemATKCap") + atk_cap_extra(self)
    }

    /// `Client::GetSkill` for a caller outside combat: the trained value raised by the item skill modifier
    pub fn skill_value(&self, skill: usize, rules: &Rules) -> u32 {
        ItemBonuses::calc(self, rules).modded_skill(skill, self.pp.skills[skill])
    }
}

/// A worn item that raises `skill` by `pct` percent, for tests.
#[cfg(test)]
pub(crate) fn wear_skill_mod(s: &mut crate::Server, id: u16, skill: usize, pct: i32) {
    let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    d.ID = 9000;
    d.SkillModType = skill as u32;
    d.SkillModValue = pct;
    d.Slots = 0xffff_ffff;
    d.Races = 0xffff;
    d.Classes = 0xffff;
    let inst = crate::item_instance::ItemInstance::create_base(
        std::sync::Arc::new(d),
        1,
        &mut s.items.serials,
    );
    let inv = &mut s.entity.clients.get_mut(&id).unwrap().items.inv;
    inv.pop_item(13);
    inv.put_item(13, inst);
    let c = s.entity.clients.get_mut(&id).unwrap();
    // an item of "all races and classes" still needs the wearer to have one of each
    c.pp.race = c.pp.race.max(1);
    c.class_ = c.class_.max(1);
    c.calc_bonuses(&s.combat_data, &s.rules);
    // the class may be new: its caps, as `Client::HasSkill` wants them
    crate::player_skills::cap_every_skill(s, id);
}

impl ItemBonuses {
    /// `Client::GetSkill`: the skill raised by the percent of the item skill modifier. A modifier below zero
    /// changes nothing, and there is no cap (upstream reads `skillmodmax` and never sets it).
    pub fn modded_skill(&self, skill: usize, raw: u32) -> u32 {
        match self.skillmod.get(&skill) {
            Some(&pct) if pct > 0 => raw.saturating_mul(100 + pct as u32) / 100,
            _ => raw,
        }
    }

    /// `Mob::CalcItemBonuses` for an NPC (`NPC::CalcBonuses`: a pet, or any NPC with
    /// `NPC:UseItemBonusesForNonPets`): the stats and effects of what it wears, without the equip, level
    /// and cap checks of a client. The worn effects are collected in `worn_effects`, a focus item's
    /// effect in `focus_effects` only with `Spells:NPC_UseFocusFromItems`.
    pub fn calc_npc(
        level: u8,
        equipment: &[Option<std::sync::Arc<crate::item_data::ItemData>>],
        rules: &Rules,
    ) -> ItemBonuses {
        Self::calc_npc_of(level, equipment, rules, false)
    }

    /// [`Self::calc_npc`] for a merc: it is capped like a client (`CalcCappedItemBonus`, `ProcessItemCaps`) and its
    /// focus items count whatever `Spells:NPC_UseFocusFromItems` says (`AddItemBonuses`: `IsOfClientBotMerc()`).
    pub fn calc_merc(
        level: u8,
        equipment: &[Option<std::sync::Arc<crate::item_data::ItemData>>],
        rules: &Rules,
    ) -> ItemBonuses {
        Self::calc_npc_of(level, equipment, rules, true)
    }

    fn calc_npc_of(
        level: u8,
        equipment: &[Option<std::sync::Arc<crate::item_data::ItemData>>],
        rules: &Rules,
        merc: bool,
    ) -> ItemBonuses {
        let cx = Ctx {
            level,
            race: 0,
            class: 0,
            class_mask: 0,
            rules,
            atk_cap_extra: 0,
            is_client: false,
            npc_recommended: rules.b("Items:NPCUseRecommendedLevels"),
            npc_focus: rules.b("Spells:NPC_UseFocusFromItems"),
            is_merc: merc,
        };
        let mut b = ItemBonuses::default();
        let mut serials = crate::item_instance::Serials::default();
        for (slot, item) in equipment.iter().enumerate() {
            if slot as i16 == SLOT_AMMO {
                continue;
            }
            if let Some(item) = item {
                let inst = ItemInstance::new(item.clone(), 0, &mut serials);
                add_item(&cx, &mut b, &inst, false, 0, false);
            }
        }
        b
    }

    /// Client::CalcItemBonuses + CalcHeroicBonuses + CalcEdibleBonuses, with the tribute items.
    pub fn calc(c: &Client, rules: &Rules) -> ItemBonuses {
        let cx = Ctx {
            level: c.level,
            race: c.pp.race as u16,
            class: c.class_,
            class_mask: c.class_mask,
            rules,
            atk_cap_extra: atk_cap_extra(c),
            is_client: true,
            npc_recommended: false,
            npc_focus: false,
            is_merc: false,
        };
        let mut b = ItemBonuses::default();
        for slot in 0..=BONUS_END {
            if slot == SLOT_AMMO {
                continue; // is_ammo_item: no bonuses
            }
            if let Some(inst) = c.items.inv.get(slot) {
                add_item(&cx, &mut b, inst, false, 0, false);
            }
        }
        // a fork's virtual items, while the slot they stand in for is empty
        for (slot, inst) in &c.bonus_items {
            if c.items.inv.get(*slot).is_none() {
                add_item(&cx, &mut b, inst, false, 0, false);
            }
        }
        // the guild tribute items (IsOfClientBot: the slots 450 and 451)
        for slot in crate::inventory_profile::invslot::GUILD_TRIBUTE_BEGIN
            ..=crate::inventory_profile::invslot::GUILD_TRIBUTE_END
        {
            if let Some(inst) = c.items.inv.get(slot) {
                add_item(&cx, &mut b, inst, false, 0, true);
            }
        }
        // the active tribute's items (Client tribute_active: AddItemBonuses(is_tribute))
        if c.pp.tribute_active != 0 {
            for slot in crate::inventory_profile::invslot::TRIBUTE_BEGIN
                ..=crate::inventory_profile::invslot::TRIBUTE_END
            {
                if let Some(inst) = c.items.inv.get(slot) {
                    add_item(&cx, &mut b, inst, false, 0, true);
                }
            }
        }
        b.calc_heroic(c.class_, rules, &c.heroic_buckets);
        // CalcEdibleBonuses runs after CalcHeroicBonuses: the heroic scaling does not see them
        b.calc_edible(&cx, c);
        b
    }

    /// Client::CalcEdibleBonuses: the first food and the first drink in the general slots, then
    /// in the general bags, count like worn items.
    fn calc_edible(&mut self, cx: &Ctx, c: &Client) {
        for inst in edible_items(c) {
            add_item(cx, self, inst, false, 0, false);
        }
    }

    /// Mob::CalcHeroicBonuses. `buckets` holds the character's data buckets of the heroic scaling
    /// (`Character:HeroicStatsUseDataBucketsToScale`, `CheckHeroicBonusesDataBuckets`): the bucket's value, 0 when it has none.
    pub(crate) fn calc_heroic(
        &mut self,
        class: u8,
        rules: &Rules,
        buckets: &std::collections::HashMap<String, f32>,
    ) {
        let [h_str, h_sta, _h_dex, _h_agi, h_int, h_wis, _] = self.heroic;
        let [_, _, h_dex, h_agi, ..] = self.heroic;
        let f = |v: i32| v as f32;
        let scale = rules.b("Character:HeroicStatsUseDataBucketsToScale");
        let bucket = |name: &str| {
            if scale {
                buckets.get(name).copied().unwrap_or(0.0)
            } else {
                0.0
            }
        };
        // the bucket part of every stat is added after the rule's part, as in the C++
        let (wis_buckets, int_buckets) = (
            [
                bucket("HWIS-MaxMana"),
                bucket("HWIS-ManaRegen"),
                bucket("HWIS-HealAmt"),
            ],
            [
                bucket("HINT-MaxMana"),
                bucket("HINT-ManaRegen"),
                bucket("HINT-SpellDmg"),
            ],
        );
        if h_wis != 0 {
            // Mob::SetHeroicWisBonuses
            let m = rules.r("Character:HeroicWisdomMultiplier");
            let caster = matches!(class, 2 | 3 | 4 | 6 | 10 | 15);
            if caster {
                self.heroic_max_mana += (f(h_wis) * m * 10.0) as i64;
                self.heroic_mana_regen += (f(h_wis) * m / 25.0) as i64;
            }
            self.heal_amt +=
                (f(h_wis) * rules.r("Character:HeroicWisdomIncreaseHealAmtMultiplier")) as i32;
            if scale {
                if caster {
                    self.heroic_max_mana += (f(h_wis) * wis_buckets[0] * 10.0) as i64;
                    self.heroic_mana_regen += (f(h_wis) * wis_buckets[1] / 25.0) as i64;
                }
                self.heal_amt += (f(h_wis) * wis_buckets[2]) as i32;
            }
        }
        if h_int != 0 {
            // Mob::SetHeroicIntBonuses
            let m = rules.r("Character:HeroicIntelligenceMultiplier");
            if matches!(class, 5 | 11 | 12 | 13 | 14) {
                self.heroic_max_mana += (f(h_int) * m * 10.0) as i64;
                self.heroic_mana_regen += (f(h_int) * m / 25.0) as i64;
            }
            self.spell_dmg += (f(h_int)
                * rules.r("Character:HeroicIntelligenceIncreaseSpellDmgMultiplier"))
                as i32;
            if scale {
                if matches!(class, 5 | 11 | 12 | 13 | 14) {
                    self.heroic_max_mana += (f(h_int) * int_buckets[0] * 10.0) as i64;
                    self.heroic_mana_regen += (f(h_int) * int_buckets[1] / 25.0) as i64;
                }
                self.spell_dmg += (f(h_int) * int_buckets[2]) as i32;
            }
        }
        if h_dex != 0 {
            // Mob::SetHeroicDexBonuses
            let m = rules.r("Character:HeroicDexterityMultiplier");
            self.heroic_dex_ranged_damage += (f(h_dex) * m / 10.0) as i32;
            self.heroic_max_end += (f(h_dex) * m / 4.0 * 10.0) as i64;
            self.heroic_end_regen += (f(h_dex) * m / 4.0 / 50.0) as i64;
            self.heroic_dex_ranged_damage += (f(h_dex) * bucket("HDEX-RangedDamage") / 10.0) as i32;
            self.heroic_max_end += (f(h_dex) * bucket("HDEX-MaxEndurance") / 4.0 * 10.0) as i64;
            self.heroic_end_regen += (f(h_dex) * bucket("HDEX-EnduranceRegen") / 4.0 / 50.0) as i64;
        }
        if h_agi != 0 {
            // Mob::SetHeroicAgiBonuses
            let m = rules.r("Character:HeroicAgilityMultiplier");
            self.heroic_agi_avoidance += (f(h_agi) * m / 10.0) as i32;
            self.heroic_max_end += (f(h_agi) * m / 4.0 * 10.0) as i64;
            self.heroic_end_regen += (f(h_agi) * m / 4.0 / 50.0) as i64;
            self.heroic_agi_avoidance += (f(h_agi) * bucket("HAGI-Avoidance") / 10.0) as i32;
            self.heroic_max_end += (f(h_agi) * bucket("HAGI-MaxEndurance") / 4.0 * 10.0) as i64;
            self.heroic_end_regen += (f(h_agi) * bucket("HAGI-EnduranceRegen") / 4.0 / 50.0) as i64;
        }
        if h_sta != 0 {
            // Mob::SetHeroicStaBonuses
            let m = rules.r("Character:HeroicStaminaMultiplier");
            self.heroic_max_hp += (f(h_sta) * m * 10.0) as i64;
            self.heroic_hp_regen += (f(h_sta) * m / 20.0) as i64;
            self.heroic_max_end += (f(h_sta) * m / 4.0 * 10.0) as i64;
            self.heroic_end_regen += (f(h_sta) * m / 4.0 / 50.0) as i64;
            self.heroic_max_hp += (f(h_sta) * bucket("HSTA-MaxHP") * 10.0) as i64;
            self.heroic_hp_regen += (f(h_sta) * bucket("HSTA-HPRegen") / 20.0) as i64;
            self.heroic_max_end += (f(h_sta) * bucket("HSTA-MaxEndurance") / 4.0 * 10.0) as i64;
            self.heroic_end_regen += (f(h_sta) * bucket("HSTA-EnduranceRegen") / 4.0 / 50.0) as i64;
        }
        if h_str != 0 {
            // Mob::SetHeroicStrBonuses
            let m = rules.r("Character:HeroicStrengthMultiplier");
            self.heroic_str_shield_ac += (f(h_str) * m / 10.0) as i32;
            self.heroic_str_melee_damage += (f(h_str) * m / 10.0) as i32;
            self.heroic_max_end += (f(h_str) * m / 4.0 * 10.0) as i64;
            self.heroic_end_regen += (f(h_str) * m / 4.0 / 50.0) as i64;
            self.heroic_str_shield_ac += (f(h_str) * bucket("HSTR-ShieldAC") / 10.0) as i32;
            self.heroic_str_melee_damage += (f(h_str) * bucket("HSTR-MeleeDamage") / 10.0) as i32;
            self.heroic_max_end += (f(h_str) * bucket("HSTR-MaxEndurance") / 4.0 * 10.0) as i64;
            self.heroic_end_regen += (f(h_str) * bucket("HSTR-EnduranceRegen") / 4.0 / 50.0) as i64;
        }
    }

    /// The inverse of [`Self::to_stat_bonuses`] for what the stats window shows of a bot's `itembonuses`.
    pub fn from_stat_bonuses(b: &StatBonuses) -> Self {
        let more = &b.more;
        Self {
            heroic: [
                more.heroic_str,
                more.heroic_sta,
                b.heroic_dex,
                b.heroic_agi,
                more.heroic_int,
                more.heroic_wis,
                b.heroic_cha,
            ],
            heroic_resist: [
                more.heroic_mr,
                more.heroic_fr,
                more.heroic_cr,
                more.heroic_pr,
                more.heroic_dr,
                more.heroic_corrup,
            ],
            bard: [
                b.singing_mod,
                b.brass_mod,
                b.stringed_mod,
                b.percussion_mod,
                b.wind_mod,
            ],
            skill_damage_amount: b
                .skill_damage_amount
                .iter()
                .enumerate()
                .filter(|(_, v)| **v != 0)
                .map(|(i, v)| (i, *v))
                .collect(),
            skillmod: more
                .skillmod
                .iter()
                .enumerate()
                .filter(|(_, v)| **v != 0)
                .map(|(i, v)| (i, *v))
                .collect(),
            atk: b.atk,
            hp_regen: b.hp_regen as i32,
            mana_regen: more.mana_regen as i32,
            end_regen: b.endurance_regen as i32,
            damage_shield: more.damage_shield,
            spell_shield: more.spell_shield,
            melee_mitigation: more.melee_mitigation,
            stun_resist: more.stun_resist,
            strike_through: b.strike_through,
            avoid_melee_chance: b.avoid_melee_chance,
            hit_chance: b.hit_chance,
            proc_chance: more.proc_chance,
            dot_shielding: more.do_t_shielding,
            heal_amt: more.heal_amt,
            spell_dmg: more.spell_dmg,
            clairvoyance: b.clairvoyance,
            ds_mitigation: more.ds_mitigation,
            haste: b.haste,
            heroic_hp_regen: b.heroic_hp_regen,
            heroic_mana_regen: b.heroic_mana_regen,
            ..Self::default()
        }
    }

    /// The numbers the formulas crate reads.
    pub fn to_stat_bonuses(&self) -> StatBonuses {
        StatBonuses {
            hp: self.hp,
            mana: self.mana,
            endurance: self.endurance,
            ac: self.ac,
            atk: self.atk,
            str: self.stat[0],
            sta: self.stat[1],
            dex: self.stat[2],
            agi: self.stat[3],
            int: self.stat[4],
            wis: self.stat[5],
            cha: self.stat[6],
            mr: self.resist[0],
            fr: self.resist[1],
            cr: self.resist[2],
            pr: self.resist[3],
            dr: self.resist[4],
            corrup: self.resist[5],
            str_cap_mod: self.stat_cap_mod[0],
            sta_cap_mod: self.stat_cap_mod[1],
            dex_cap_mod: self.stat_cap_mod[2],
            agi_cap_mod: self.stat_cap_mod[3],
            int_cap_mod: self.stat_cap_mod[4],
            wis_cap_mod: self.stat_cap_mod[5],
            cha_cap_mod: self.stat_cap_mod[6],
            singing_mod: self.bard[0],
            brass_mod: self.bard[1],
            stringed_mod: self.bard[2],
            percussion_mod: self.bard[3],
            wind_mod: self.bard[4],
            heroic_dex: self.heroic[2],
            heroic_agi: self.heroic[3],
            heroic_cha: self.heroic[6],
            heroic_max_hp: self.heroic_max_hp,
            heroic_max_mana: self.heroic_max_mana,
            heroic_max_end: self.heroic_max_end,
            heroic_hp_regen: self.heroic_hp_regen,
            heroic_mana_regen: self.heroic_mana_regen,
            heroic_str_shield_ac: self.heroic_str_shield_ac,
            heroic_agi_avoidance: self.heroic_agi_avoidance,
            heroic_str_melee_damage: self.heroic_str_melee_damage,
            heroic_dex_ranged_damage: self.heroic_dex_ranged_damage,
            haste: self.haste,
            hit_chance: self.hit_chance,
            avoid_melee_chance: self.avoid_melee_chance,
            strike_through: self.strike_through,
            clairvoyance: self.clairvoyance,
            hp_regen: i64::from(self.hp_regen),
            endurance_regen: i64::from(self.end_regen),
            mr_cap_mod: self.resist_cap_mod[0],
            fr_cap_mod: self.resist_cap_mod[1],
            cr_cap_mod: self.resist_cap_mod[2],
            pr_cap_mod: self.resist_cap_mod[3],
            dr_cap_mod: self.resist_cap_mod[4],
            corrup_cap_mod: self.resist_cap_mod[5],
            skill_damage_amount: {
                let mut a = [0; eq_formulas::mob::HIGHEST_SKILL + 2];
                for (&s, &v) in &self.skill_damage_amount {
                    a[s] = v;
                }
                a
            },
            more: Box::new(eq_formulas::mob::StatBonusesMore {
                skillmod: {
                    let mut a = [0; eq_formulas::mob::HIGHEST_SKILL + 1];
                    for (&s, &v) in &self.skillmod {
                        a[s] = v;
                    }
                    a
                },
                stun_resist: self.stun_resist,
                damage_shield: self.damage_shield,
                spell_shield: self.spell_shield,
                melee_mitigation: self.melee_mitigation,
                do_t_shielding: self.dot_shielding,
                heal_amt: self.heal_amt,
                spell_dmg: self.spell_dmg,
                ds_mitigation: self.ds_mitigation,
                proc_chance: self.proc_chance,
                mana_regen: i64::from(self.mana_regen),
                heroic_str: self.heroic[0],
                heroic_sta: self.heroic[1],
                heroic_int: self.heroic[4],
                heroic_wis: self.heroic[5],
                heroic_mr: self.heroic_resist[0],
                heroic_fr: self.heroic_resist[1],
                heroic_cr: self.heroic_resist[2],
                heroic_pr: self.heroic_resist[3],
                heroic_dr: self.heroic_resist[4],
                heroic_corrup: self.heroic_resist[5],
                ..Default::default()
            }),
            ..StatBonuses::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommended_level_scaling_rounds_like_the_cpp() {
        // level 10 wearing a level 20 item: half the stat, rounded half away from zero
        assert_eq!(recommended_level_bonus(10, 20, 11), 6);
        assert_eq!(recommended_level_bonus(10, 20, -11), -6);
        assert_eq!(recommended_level_bonus(20, 20, 11), 0);
        assert_eq!(recommended_level_bonus(10, 0, 11), 0);
    }

    /// An item's extra damage for ALL_SKILLS (-1) goes to each of the nine special attack skills; a skill id
    /// gives it to that skill only.
    #[test]
    fn extra_damage_for_all_skills_reaches_the_special_attacks() {
        let rules = Rules::default();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &rules);
        c.level = 50;
        c.class_ = 7;
        c.pp.race = 1;
        let mut serials = crate::item_instance::Serials::default();
        let mut wear = |c: &mut Client, slot: i16, skill: i32, amt: i32| {
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            d.ID = 6000 + slot as u32;
            d.Slots = 0xffff_ffff;
            d.Races = 0xffff;
            d.Classes = 0xffff;
            d.ExtraDmgSkill = skill;
            d.ExtraDmgAmt = amt;
            let inst = ItemInstance::create_base(std::sync::Arc::new(d), 1, &mut serials);
            c.items.inv.put_item(slot, inst);
        };
        wear(&mut c, 1, -1, 5);
        wear(&mut c, 2, 0, 3);
        let b = ItemBonuses::calc(&c, &rules);
        for skill in EXTRA_DAMAGE_SKILLS {
            assert_eq!(b.skill_damage_amount.get(&skill), Some(&5), "skill {skill}");
        }
        assert_eq!(b.skill_damage_amount.get(&0), Some(&3));
        assert_eq!(b.skill_damage_amount.get(&1), None);
    }

    /// A worn item's resists (and its heroic resists) add to the client's resists the spell resist check
    /// reads (`AddItemBonuses`: `b->MR += CalcItemBonus(item->MR + item->HeroicMR)`; `CalcMR` sums
    /// `itembonuses.MR`). Before, `to_stat_bonuses` left the item `MR` .. `Corrup` at 0, so a client in
    /// full resist gear held only its racial base and an NPC's spell landed on it almost every time.
    #[test]
    fn a_worn_items_resists_reach_the_clients_resist_values() {
        let rules = Rules::default();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &rules);
        c.level = 65;
        c.class_ = 3;
        c.pp.race = 1;
        let mut serials = crate::item_instance::Serials::default();
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 7000;
        d.Slots = 0xffff_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        (d.MR, d.FR, d.CR, d.PR, d.DR, d.SVCorruption) = (100, 90, 80, 70, 60, 50);
        d.HeroicMR = 5;
        let inst = ItemInstance::create_base(std::sync::Arc::new(d), 1, &mut serials);
        c.items.inv.put_item(1, inst);
        c.calc_bonuses(&crate::combat_data::CombatData::default(), &rules);
        let m = crate::combat::client_mob(&c, &crate::combat_data::CombatData::default(), &rules);
        // human paladin level 65: racial MR 25, FR 25, CR 25, PR 15, DR 15 + 8 + 16, Corrup 15
        assert_eq!(
            [m.mr, m.fr, m.cr, m.pr, m.dr, m.corrup],
            [130, 115, 105, 85, 99, 65]
        );
    }

    /// `Mob::ProcessItemCaps`: the Avatar proc of the Sleeper's Tomb (2434) moves 100 ATK from the spell bonus to the
    /// item bonus, and the item ATK, a worn effect's included, is held to `Character:ItemATKCap`. Before, neither
    /// happened.
    #[test]
    fn the_item_atk_is_capped_and_the_avatar_proc_counts_as_item_atk() {
        let rules = Rules::default();
        let db = crate::combat_data::CombatData::default();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &rules);
        c.level = 65;
        c.class_ = 1;
        c.pp.race = 1;
        let cap = c.item_atk_cap(&rules);
        c.vitals.worn_fx = vec![crate::spell_bonuses::Fx {
            id: 2,
            value: cap + 50,
            ..Default::default()
        }];
        let m = crate::combat::client_mob(&c, &db, &rules);
        assert_eq!(m.itembonuses.atk, cap);
        c.vitals.worn_fx.clear();
        c.buffs.slots.resize_with(4, || None);
        c.buffs.slots[0] = Some(crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 2434,
                ..Default::default()
            },
            caster: 0,
        });
        let m = crate::combat::client_mob(&c, &db, &rules);
        assert_eq!((m.itembonuses.atk, m.spellbonuses.atk), (100, -100));
    }

    /// The faction modifier of a worn item counts for its faction: the largest raise among the items, not
    /// an item the class cannot wear, and the faction check reads it (`Mob::GetItemFactionBonus`).
    #[test]
    fn a_worn_item_raises_the_standing_with_its_faction() {
        let rules = Rules::default();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &rules);
        c.level = 20;
        c.class_ = 1;
        c.pp.race = 1;
        let mut serials = crate::item_instance::Serials::default();
        let mut wear = |c: &mut Client, slot: i16, classes: u32, pairs: [(i32, i32); 2]| {
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            d.ID = 5000 + slot as u32;
            d.Slots = 0xffff_ffff;
            d.Races = 0xffff;
            d.Classes = classes;
            (d.FactionMod1, d.FactionAmt1) = pairs[0];
            (d.FactionMod2, d.FactionAmt2) = pairs[1];
            let inst = ItemInstance::create_base(std::sync::Arc::new(d), 1, &mut serials);
            c.items.inv.put_item(slot, inst);
        };
        assert_eq!(item_faction_bonus(&c, 291), 0);
        wear(&mut c, 1, 0xffff, [(291, 50), (300, -20)]);
        wear(&mut c, 2, 0xffff, [(291, 30), (0, 0)]);
        // class 2 only: a warrior gets nothing from it
        wear(&mut c, 3, 0b10, [(291, 500), (0, 0)]);
        assert_eq!(item_faction_bonus(&c, 291), 50);
        assert_eq!(item_faction_bonus(&c, 300), -20);
        assert_eq!(item_faction_bonus(&c, 301), 0);
        let m = crate::faction::client_faction_mob(&c, 291, false);
        assert_eq!(m.item_faction_bonus, 50);
    }
}
