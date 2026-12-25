//! Buff slots, stacking and character_buffs round trips.

const SPELL_FAILURE: u32 = 289;

use eq_db_repos::tables::character_buffs::CharacterBuffs;
use eq_formulas::{Mob, StatBonuses, rng::EqRandom, spells::se};
use eq_rof2::{ops::OP_Buff, pod, structs::emu::SpellBuffPacket_Struct};

use crate::Server;
use crate::db::{Db, R};
use crate::spell_data::{SpellData, Spells};
use crate::structs::emu::PlayerProfile_Struct;
use crate::timer::Timer;

pub(crate) const LONG_SLOTS: usize = 42;
/// Client::GetCurrentSongSlots: RoF2's short buff (song) slots
const SHORT_SLOTS: usize = 20;
/// RoF2 `DISC_BUFFS`: the one slot after the long and short ones (62) holds a discipline buff
pub(crate) const DISC_SLOT: usize = LONG_SLOTS + SHORT_SLOTS;
/// RoF2 `TOTAL_BUFFS`
pub(crate) const TOTAL_SLOTS: usize = DISC_SLOT + 1;

#[derive(Clone)]
pub(crate) struct Buff {
    pub row: CharacterBuffs,
    pub caster: u16,
}

pub struct Buffs {
    pub(crate) slots: Vec<Option<Buff>>,
    pub(crate) stats: StatBonuses,
    pub(crate) mana_regen: i64,
    pub(crate) rooted: bool,
    /// a buff of GlobalGroup::Lich (`Mob::IsAffectedByBuffByGlobalGroup(Lich)`)
    pub(crate) lich: bool,
    /// what the buffs make of the mob (`mezzed`, `Silence(true)`, `Amnesia(true)`, `DivineAura()`)
    pub(crate) mezzed: bool,
    pub(crate) silenced: bool,
    pub(crate) amnesiac: bool,
    pub(crate) divine_aura: bool,
    /// SE_Fear and SE_Blind buffs (`IsFeared`; a blind mob runs about like a feared one)
    pub(crate) feared: bool,
    pub(crate) blind: bool,
    pub(crate) speed: i32,
    /// `Buff::RootBreakChance` per (slot, spell): the caster's SE 244 when a root landed
    pub(crate) root_break: Vec<(usize, u16, i32)>,
    pub(crate) tick: Timer,
    /// `endupkeep_timer` (1 s) and `endur_upkeep`: a buff with an endurance upkeep is up
    pub(crate) endupkeep: Timer,
    pub(crate) endur_upkeep: bool,
    /// `gravity_timer` (1 s): the step of an SE_GravityEffect buff (`gravity.rs`)
    pub(crate) gravity: Timer,
    /// `virus_spread_time` per (slot, spell) of a virus buff (seconds to its next spread), and `viral_timer` (1 s)
    pub(crate) virus: Vec<(usize, u16, i32)>,
    pub(crate) viral: Timer,
    /// the slots whose duration the client is sent at the next buff pass (`Buffs_Struct::UpdateClient`)
    pub(crate) update_client: Vec<usize>,
    loaded: bool,
    dirty: bool,
}

impl Default for Buffs {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            stats: StatBonuses::default(),
            mana_regen: 0,
            rooted: false,
            lich: false,
            mezzed: false,
            silenced: false,
            amnesiac: false,
            divine_aura: false,
            feared: false,
            blind: false,
            speed: 0,
            root_break: Vec::new(),
            tick: Timer::new(6000),
            endupkeep: Timer::new(1000),
            endur_upkeep: false,
            gravity: Timer::new(1000),
            virus: Vec::new(),
            viral: Timer::new(1000),
            update_client: Vec::new(),
            loaded: false,
            dirty: false,
        }
    }
}

impl Buffs {
    pub(crate) async fn load(db: &Db, spells: &Spells, character_id: u32) -> Self {
        let mut buffs = Self::default();
        let result: R<Vec<_>> = async {
            let mut conn = db.conn().await?;
            db.repo::<CharacterBuffs>()
                .get_where(&mut conn, &format!("character_id = {character_id}"))
                .await
        }
        .await;
        match result {
            Ok(rows) => buffs = Self::from_rows(rows, spells),
            Err(error) if db.pool.is_some() => crate::log!(Error, "LoadBuffs: {error}"),
            Err(_) => {}
        }
        buffs
    }

    /// The buffs of the rows read: each in its slot, then the end of the C++ buff load (`drop_charm_or_illusion`).
    pub(crate) fn from_rows(rows: Vec<CharacterBuffs>, spells: &Spells) -> Self {
        let mut buffs = Self {
            loaded: true,
            ..Self::default()
        };
        // Client::InitializeBuffSlots: every long and short slot starts empty
        buffs.slots.resize_with(DISC_SLOT + 1, || None);
        for row in rows {
            let slot = usize::from(row.slot_id);
            // LoadBuffs reads the long slots only (`slot_id >= max_buff_slots` is skipped, zonedb.cpp:2958 and 2977): songs and
            // disciplines are not kept across a zone
            if slot < LONG_SLOTS && spells.is_valid(u32::from(row.spell_id)) {
                buffs.slots[slot] = Some(Buff { row, caster: 0 });
            }
        }
        buffs.drop_charm_or_illusion(spells);
        buffs
    }

    /// The end of the C++ buff load (zonedb.cpp:3020): of the long slots, only the first buff with a charm or
    /// an illusion is looked at. A charm is dropped and so is an illusion that is not persistent; the loop ends there either way.
    fn drop_charm_or_illusion(&mut self, spells: &Spells) {
        use crate::spell_illusion::SE_ILLUSION;
        for slot in self.slots.iter_mut().take(LONG_SLOTS) {
            let Some(b) = slot.as_ref() else { continue };
            let Some(sp) = spells.get(b.row.spell_id) else {
                continue;
            };
            let has = |e: i32| sp.formula.effect_id.contains(&e);
            if has(crate::pet_kinds::SE_CHARM) || (has(SE_ILLUSION) && b.row.persistent == 0) {
                *slot = None;
            }
            if has(crate::pet_kinds::SE_CHARM) || has(SE_ILLUSION) {
                break;
            }
        }
    }

    pub(crate) fn fill_profile(&self, pp: &mut PlayerProfile_Struct) {
        for (slot, dest) in pp.buffs.iter_mut().enumerate() {
            let mut buff: crate::structs::emu::SpellBuff_Struct = crate::pod::zeroed();
            buff.bard_modifier = 10;
            buff.spellid = u32::MAX;
            if let Some(src) = self.slots.get(slot).and_then(Option::as_ref) {
                let row = &src.row;
                buff.spellid = u32::from(row.spell_id);
                buff.duration = row.ticsremaining;
                buff.effect_type = 2;
                buff.level = row.caster_level;
                buff.player_id = u32::from(src.caster);
                buff.bard_modifier = row.instrument_mod as u8;
                buff.counters = row.counters;
                buff.num_hits = row.numhits;
                buff.x = row.caston_x as f32;
                buff.y = row.caston_y as f32;
                buff.z = row.caston_z as f32;
            }
            *dest = buff;
        }
    }

    /// The rows Buffs::SaveBuffs would write (None when there is nothing to save); marks them saved, the
    /// write-behind queue retries a failed write.
    pub(crate) fn take_save_rows(&mut self, character_id: u32) -> Option<Vec<CharacterBuffs>> {
        if !self.loaded || !self.dirty {
            return None;
        }
        self.dirty = false;
        Some(
            // SaveBuffs writes `GetMaxBuffSlots()` (LONG_BUFFS) slots (zonedb.cpp:2906, 2914 and 2924): not the songs or the discipline
            self.slots
                .iter()
                .take(LONG_SLOTS)
                .flatten()
                .map(|buff| {
                    let mut row = buff.row.clone();
                    row.character_id = character_id;
                    row
                })
                .collect(),
        )
    }

    pub(crate) fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Mob::BuffDetachCaster: a caster that is gone no longer owns its buffs
    pub(crate) fn detach_caster(&mut self, id: u16) {
        for buff in self.slots.iter_mut().flatten() {
            if buff.caster == id {
                buff.caster = 0;
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stack {
    Coexist,
    Reject,
    /// A reject by the Screech check of `CheckStackConflict` (spells.cpp:3170), which tells the mob why.
    RejectScreech,
    /// A reject by the CompleteHealBuffBlocker check of `CheckStackConflict` (spells.cpp:3094-3096), which tells the mob why.
    RejectCompleteHeal,
    Replace,
}

/// What `CheckStackConflict` tells the mob it refused a buff for
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Told {
    Screech,
    CompleteHeal,
}

impl Stack {
    /// What the mob is told, when the refusal says why
    pub(crate) fn told(self) -> Option<Told> {
        match self {
            Self::RejectScreech => Some(Told::Screech),
            Self::RejectCompleteHeal => Some(Told::CompleteHeal),
            _ => None,
        }
    }
}

/// `RuleS(Spells, AlwaysStackSpells)`: the comma separated spell ids.
pub(crate) fn always_stack_spells(rules: &crate::rules::Rules) -> Vec<u16> {
    rules
        .s("Spells:AlwaysStackSpells")
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect()
}

#[cfg(test)]
pub(crate) fn compare(
    f: &eq_formulas::DynFormulas,
    old: (&SpellData, &Buff),
    new: (&SpellData, &Buff),
    npc: bool,
    mob: &Mob,
    always_stack: &[u16],
    rng: &mut impl EqRandom,
) -> Stack {
    compare_res(f, old, new, npc, mob, always_stack, None, rng)
}

impl Server {
    /// `IsResurrectionEffects(old)`: Some(`RuleI(Spells, ResurrectionEffectBlock)`) for the resurrection sickness, else
    /// None. (CheckStackConflict returns "stacks" for it before `GetSpellResurrectionSicknessCheck` could use the rule.)
    pub(crate) fn res_block_rule(&self, old: u16) -> Option<i32> {
        let is_res = [
            "Character:ResurrectionSicknessSpellID",
            "Character:OldResurrectionSicknessSpellID",
        ]
        .iter()
        .any(|r| self.rules.i(r) == i32::from(old));
        is_res.then(|| self.rules.i("Spells:ResurrectionEffectBlock"))
    }
}

/// `Mob::CheckStackConflict`; `res_rule` is Some when the old buff is the resurrection sickness, which every buff
/// stacks with (IsResurrectionEffects returns 0 first). The CompleteHealBuffBlocker and Eye of Zomm messages are the
/// caller's (`add_spell_buff`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn compare_res(
    f: &eq_formulas::DynFormulas,
    old: (&SpellData, &Buff),
    new: (&SpellData, &Buff),
    npc: bool,
    mob: &Mob,
    always_stack: &[u16],
    res_rule: Option<i32>,
    rng: &mut impl EqRandom,
) -> Stack {
    if res_rule.is_some() {
        return Stack::Coexist;
    }
    let (old, existing) = old;
    let (new, incoming) = new;
    let (a, b) = (&old.formula, &new.formula);
    // IsDetrimentalSpell is `!IsBeneficialSpell`, not the good_effect flag
    let (a_det, b_det) = (!old.is_beneficial(), !new.is_beneficial());
    // CalcSpellEffectValue(spell, slot, level) of CheckStackConflict: no tics remaining
    let at0 = |buff: &Buff| {
        let mut buff = buff.clone();
        buff.row.ticsremaining = 0;
        buff
    };
    let (existing0, incoming0) = (at0(existing), at0(incoming));
    // CompleteHealBuffBlocker: a complete heal buff blocks another
    if a.effect_id.contains(&se::COMPLETE_HEAL) && b.effect_id.contains(&se::COMPLETE_HEAL) {
        return Stack::RejectCompleteHeal;
    }
    let distinct_dot_casters = npc
        && existing.caster != 0
        && incoming.caster != 0
        && existing.caster != incoming.caster
        && a_det
        && b_det;
    if old.id == new.id {
        // only the original Eye of Zomm does not take hold again (SPELL_NO_HOLD)
        if old.id == SPELL_EYE_OF_ZOMM {
            return Stack::Reject;
        }
        let mana_burn = a.effect_id.contains(&se::MANA_BURN);
        if !is_stackable_dot(old) && !mana_burn {
            // the same spell: the higher or equal caster level overwrites, an Improved Taunt one always
            return if existing.row.caster_level > incoming.row.caster_level
                && !a.effect_id.contains(&se::IMPROVED_TAUNT)
            {
                Stack::Reject
            } else {
                Stack::Replace
            };
        }
        // a mana burn does not stack with itself
        if mana_burn {
            return Stack::Reject;
        }
    }

    // Spells:AlwaysStackSpells: a listed spell stacks with every other one
    if old.id != new.id && (always_stack.contains(&old.id) || always_stack.contains(&new.id)) {
        return Stack::Coexist;
    }
    // a bard song and a spell that is not, both beneficial, stack
    if crate::bard::is_bard_song(old) != crate::bard::is_bard_song(new) && !a_det && !b_det {
        return Stack::Coexist;
    }
    // identical effects in every slot (or the same spell): the same line, which skips the stacking commands; a
    // single target version does not overwrite the group one it equals
    let effect_match =
        old.id == new.id || (a.effect_id == b.effect_id && !a.effect_id.contains(&se::MANA_BURN));
    let mut values_equal = true;

    // the special checks of every slot come before any value comparison
    if !effect_match {
        for i in 0..a.effect_id.len() {
            // SE_Screech (123): with a Screech 1 buff, a Screech -1 spell is refused (and the mob is told)
            if mob.spellbonuses.more.screech == 1 && b.effect_id[i] == 123 && b.base_value[i] == -1
            {
                return Stack::RejectScreech;
            }
            if stacker_blocks(mob, old, existing, b.effect_id[i]) {
                return Stack::Reject;
            }
            // an overwrite command of the new spell, else (`else if`) a block command of the old one
            let overwrites = b.effect_id[i] == se::STACKING_COMMAND_OVERWRITE;
            for (s, o, buff, command, verdict) in [
                (
                    b,
                    a,
                    &existing0,
                    se::STACKING_COMMAND_OVERWRITE,
                    Stack::Replace,
                ),
                (a, b, &incoming0, se::STACKING_COMMAND_BLOCK, Stack::Reject),
            ] {
                if s.effect_id[i] != command
                    || (command == se::STACKING_COMMAND_BLOCK && (overwrites || b_det))
                {
                    continue;
                }
                let j = s.formula[i].wrapping_sub(201) as usize;
                if o.effect_id.get(j) == Some(&s.base_value[i])
                    && value(f, mob, o, j, buff, rng) < i64::from(s.max_value[i])
                {
                    return verdict;
                }
            }
        }
    }
    let mut result = Stack::Coexist;
    for i in 0..a.effect_id.len() {
        let effect = a.effect_id[i];
        if effect != b.effect_id[i]
            || f.is_blank_spell_effect(old.id, a, i)
            || f.is_blank_spell_effect(new.id, b, i)
        {
            continue;
        }
        // a bard only effect between two bard spells, and the effects the client ignores
        if (effect == se::BARD_AE_DOT
            && old.formula.classes[7] != 255
            && new.formula.classes[7] != 255)
            || is_effect_ignored_in_stacking(effect)
        {
            continue;
        }
        // negative AC (ArmorClass, ACv2) stacks
        if (effect == 1 || effect == se::AC_V2) && b.base_value[i] < 0 {
            continue;
        }
        // two casters' detrimental DoTs on an NPC, and two different detrimental DoTs, stack
        if effect == se::CURRENT_HP && a_det && b_det && (distinct_dot_casters || old.id != new.id)
        {
            continue;
        }
        // SE_CompleteHeal never stacks or overwrites
        if effect == se::COMPLETE_HEAL {
            return Stack::Reject;
        }
        let x = value(f, mob, a, i, &existing0, rng);
        let y = value(f, mob, b, i, &incoming0, rng);
        if effect == 3 {
            if x < 0 && y > 0 {
                return Stack::Reject;
            }
            if y < 0 && x > 0 {
                continue;
            }
        }
        // DoTs do not overwrite regeneration but block regeneration spells (both with a duration)
        if a.buff_duration > 0 && b.buff_duration > 0 && effect == se::CURRENT_HP {
            if !a_det && b_det {
                continue;
            }
            if a_det && !b_det {
                return Stack::Reject;
            }
        }
        let offset = i64::from(effect == 11 || effect == 98) * 100;
        let (x, y) = (
            x.saturating_sub(offset).unsigned_abs(),
            y.saturating_sub(offset).unsigned_abs(),
        );
        if y < x {
            return Stack::Reject;
        }
        values_equal &= y == x;
        result = Stack::Replace;
    }
    if result == Stack::Replace
        && values_equal
        && effect_match
        && !is_group_spell(new)
        && is_group_spell(old)
    {
        return Stack::Reject;
    }
    result
}

/// SPELL_EYE_OF_ZOMM (spdat.h)
const SPELL_EYE_OF_ZOMM: u16 = 323;

/// IsStackableDOT: a detrimental (not good effect) duration spell with CurrentHP or GravityEffect, not marked
/// unstackable (dot_stacking_exempt)
fn is_stackable_dot(s: &SpellData) -> bool {
    let f = &s.formula;
    !s.dot_exempt
        && f.good_effect == 0
        && f.buff_duration_formula != 0
        && (f.effect_id.contains(&se::CURRENT_HP) || f.effect_id.contains(&se::GRAVITY_EFFECT))
}

/// IsGroupSpell: AE bard, group or group teleport target
fn is_group_spell(s: &SpellData) -> bool {
    matches!(s.formula.target_type, 40 | 41 | 3)
}

/// IsEffectIgnoredInStacking (the RoF2 list)
fn is_effect_ignored_in_stacking(effect: i32) -> bool {
    matches!(
        effect,
        13 | 35 | 36 | 39 | 57 | 65 | 66 | 79 | 116 | 124..=144 | 148 | 149 | 167 | 220 | 235 | 254 | 286
            | 287 | 296 | 297 | 302 | 303 | 310 | 311 | 335 | 340 | 348 | 369 | 374 | 382 | 385 | 391..=396
            | 411..=413 | 415 | 418 | 420..=425 | 476 | 479 | 480 | 483..=486 | 490..=493 | 495 | 500 | 501
            | 511 | 512
    )
}

/// The buff stacking prevention effects (446 - 449): if B prevents A, C prevents B and D prevents C; the
/// same kind with a value (kept: the C++ compares the effect id, not the value, so only a stacker value of
/// 446 and up blocks its own kind). A line in its last tic or with a cast on fade effect does not block
/// the next one up, so a fade trigger can apply it.
fn stacker_blocks(mob: &Mob, old: &SpellData, existing: &Buff, new_effect: i32) -> bool {
    let sb = &mob.spellbonuses;
    let cast_on_fade = old
        .formula
        .effect_id
        .iter()
        .any(|&e| matches!(e, 289 | 377 | 373));
    let in_spell = |effect: i32| old.formula.effect_id.contains(&effect);
    let tail = |next: i32| !cast_on_fade && existing.row.ticsremaining != 1 && in_spell(next);
    (sb.a_stacker[0] != 0 && new_effect == 446 && new_effect <= sb.a_stacker[1])
        || (sb.b_stacker[0] != 0
            && ((new_effect == 447 && new_effect <= sb.b_stacker[1])
                || (new_effect == 446 && tail(447))))
        || (sb.c_stacker[0] != 0
            && ((new_effect == 448 && new_effect <= sb.c_stacker[1])
                || (new_effect == 447 && tail(448))))
        || (sb.d_stacker[0] != 0
            && ((new_effect == 449 && new_effect <= sb.d_stacker[1])
                || (new_effect == 448 && tail(449))))
}

impl Buff {
    /// The row's instrument mod, in tenths; a row that never got one (0) counts as 10, no mod.
    pub(crate) fn instrument_mod(&self) -> u32 {
        u32::try_from(self.row.instrument_mod)
            .ok()
            .filter(|&m| m != 0)
            .unwrap_or(10)
    }
}

impl Server {
    /// `ZoneDatabase::LoadBuffs`: a loaded buff's caster is the client of its caster name, if in the zone.
    pub(crate) fn find_buff_casters(&self, buffs: &mut Buffs) {
        for b in buffs.slots.iter_mut().flatten() {
            b.caster = self.client_by_name_ci(&b.row.caster_name).unwrap_or(0);
        }
    }

    /// `entity_list.GetMob(caster_id)` for the buffs of `id` with a mod above 10, the only ones
    /// `CalcSpellEffectValue` asks about; read before the zone is borrowed for its rolls.
    pub(crate) fn buff_casters(&self, id: u16) -> Vec<(u16, Box<Mob>)> {
        let mut out: Vec<(u16, Box<Mob>)> = Vec::new();
        let Some(m) = self.entity.mob_ref(id) else {
            return out;
        };
        for b in m.buffs.slots.iter().flatten() {
            if b.caster != 0
                && b.instrument_mod() > 10
                && !out.iter().any(|(c, _)| *c == b.caster)
                && let Some(mob) = self.buff_caster_mob(b.caster)
            {
                out.push((b.caster, Box::new(mob)));
            }
        }
        out
    }
}

/// `Mob::CalcSpellEffectValue` of a buff's effect, as its bonuses and runes read it: the formula's value with the
/// buff's instrument mod. `caster` is given when the effect is applied (`SpellEffect`: the runes, base effects
/// focus), `casters` by the bonus pass (`Server::buff_casters`: a non-bard's base effects mod).
#[allow(clippy::too_many_arguments)]
pub(crate) fn bonus_value(
    f: &eq_formulas::DynFormulas,
    r: &eq_formulas::Rules,
    target: &Mob,
    spell_id: u16,
    spell: &eq_formulas::spells::Spell,
    slot: usize,
    buff: &Buff,
    caster: Option<&Mob>,
    casters: &[(u16, Box<Mob>)],
    rng: &mut impl EqRandom,
) -> i64 {
    f.calc_spell_effect_value(
        target,
        r,
        spell_id,
        spell,
        slot as i32,
        eq_formulas::spells::EffectArgs {
            caster_level: i32::from(buff.row.caster_level),
            instrument_mod: buff.instrument_mod(),
            caster,
            buff_caster: casters
                .iter()
                .find(|(id, _)| *id == buff.caster)
                .map(|(_, m)| &**m),
            ticsremaining: buff.row.ticsremaining,
        },
        rng,
    )
}

/// The formula's value alone, no instrument mod: what the stacking check and `FindType` compare.
pub(crate) fn value(
    f: &eq_formulas::DynFormulas,
    target: &Mob,
    spell: &eq_formulas::spells::Spell,
    slot: usize,
    buff: &Buff,
    rng: &mut impl EqRandom,
) -> i64 {
    f.calc_spell_effect_value_formula(
        target,
        spell.formula[slot],
        i64::from(spell.base_value[slot]),
        i64::from(spell.max_value[slot]),
        i32::from(buff.row.caster_level),
        spell,
        buff.row.ticsremaining,
        rng,
    )
    .value
}

/// The buff slot counts of an NPC (`NPC::GetMaxBuffSlots` .. `GetMaxTotalSlots`, npc.h): the rules, as is. C++ puts an
/// NPC's buffs, songs and discs alike in slots `0..buff` (`Mob::GetFirstBuffSlot` / `GetLastBuffSlot`); the array has
/// `total` slots, so the buff slots are held to it (C++ writes past the array when `MaxBuffSlotsNPC` is above
/// `MaxTotalSlotsNPC`: Fixed vs C++).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NpcSlots {
    pub buff: usize,
    pub song: usize,
    pub disc: usize,
    pub total: usize,
}

impl NpcSlots {
    pub(crate) fn of(rules: &crate::rules::Rules) -> Self {
        let n = |name: &str| rules.i(name).clamp(0, 255) as usize;
        let total = n("Spells:MaxTotalSlotsNPC");
        Self {
            buff: n("Spells:MaxBuffSlotsNPC").min(total),
            song: n("Spells:MaxSongSlotsNPC"),
            disc: n("Spells:MaxDiscSlotsNPC"),
            total,
        }
    }
}

/// `Client::GetCurrentBuffSlots`: SE_MysticalAttune (327, AA only) adds slots, up to the client's long buffs.
pub(crate) fn current_buff_slots(mob: &Mob) -> usize {
    let more = i32::from(mob.aabonuses.more.buff_slot_increase)
        + i32::from(mob.spellbonuses.more.buff_slot_increase)
        + i32::from(mob.itembonuses.more.buff_slot_increase);
    let current = 15 + more + i32::from(mob.level > 70) + i32::from(mob.level > 74);
    (current.max(0) as usize).min(LONG_SLOTS)
}

impl Server {
    pub(crate) fn buffs_mut(&mut self, id: u16) -> Option<&mut Buffs> {
        self.entity.mob_mut(id).map(|m| &mut m.buffs)
    }

    /// The buff slot the spell landed in (None: no room, or a stacking failure).
    pub(crate) fn add_spell_buff(
        &mut self,
        id: u16,
        spell: &SpellData,
        buff: Buff,
    ) -> Option<usize> {
        self.add_spell_buff_aimed(id, id, spell, buff)
    }

    /// `add_spell_buff` of a spell aimed at `aimed` whose buff goes on `id` (BindSight: the caster's)
    pub(crate) fn add_spell_buff_aimed(
        &mut self,
        id: u16,
        aimed: u16,
        spell: &SpellData,
        buff: Buff,
    ) -> Option<usize> {
        let mob = self.spell_mob(id)?;
        let npc = mob.is_npc;
        // Client::GetFirstBuffSlot / Client::GetLastBuffSlot / Mob::GetLastBuffSlot: a song in the short slots, another buff in the long ones, an NPC's in 0..MaxBuffSlotsNPC
        // IsDisciplineBuff: a discipline on oneself
        let disc = !npc && spell.extra.ints.is_discipline != 0 && spell.formula.target_type == 6;
        let (start, end) = if npc {
            (0, NpcSlots::of(&self.rules).buff)
        } else if mob.is_bot {
            // Mob::GetFirstBuffSlot / GetLastBuffSlot: a bot has no song or discipline slot, and NPC::GetCurrentBuffSlots
            (0, NpcSlots::of(&self.rules).buff.min(TOTAL_SLOTS))
        } else if spell.short_buff {
            // Client::GetFirstBuffSlot asks for the song window first: a short-window discipline goes there
            (LONG_SLOTS, LONG_SLOTS + SHORT_SLOTS)
        } else if disc {
            (DISC_SLOT, DISC_SLOT + 1)
        } else {
            (0, current_buff_slots(&mob))
        };
        let always_stack = always_stack_spells(&self.rules);
        let res_rules: Vec<Option<i32>> = self
            .entity
            .mob_ref(id)?
            .buffs
            .slots
            .iter()
            .map(|b| b.as_ref().and_then(|b| self.res_block_rule(b.row.spell_id)))
            .collect();
        let buffs = self.entity.mob_mut(id).map(|m| &mut m.buffs)?;
        if buffs.slots.len() < end {
            // NPC::InitializeBuffSlots: the slots are made empty, lazily on the first buff
            buffs.slots.resize_with(end, || None);
        }
        let zone = self.zone.as_mut()?;
        let mut rng = crate::combat::FormulaRandom(zone.spawns.random.as_mut());
        let mut replace = Vec::new();
        let mut blocked = None;
        for (i, old) in buffs.slots.iter().enumerate() {
            let Some(old) = old else { continue };
            let Some(entry) = self.spells.get(old.row.spell_id) else {
                continue;
            };
            match compare_res(
                self.rules.f(),
                (entry, old),
                (spell, &buff),
                npc,
                &mob,
                &always_stack,
                res_rules.get(i).copied().flatten(),
                &mut rng,
            ) {
                Stack::Coexist => {}
                v @ (Stack::Reject | Stack::RejectScreech | Stack::RejectCompleteHeal) => {
                    blocked = Some((old.row.spell_id, v.told()));
                    break;
                }
                // AddBuff: only the first buff it would overwrite is queued (`ret == 1 && !will_overwrite`); the
                // others stay
                Stack::Replace if replace.is_empty() => replace.push(i),
                Stack::Replace => {}
            }
        }
        if let Some((blocking, told)) = blocked {
            // CheckStackConflict's own message to the mob: Eye of Zomm (SPELL_NO_HOLD); the others are told by `tell_stack_block`
            if blocking == spell.id
                && spell.id == SPELL_EYE_OF_ZOMM
                && let Some(c) = self.entity.clients.get_mut(&id)
            {
                c.message_string(13, 263);
            }
            if let Some(told) = told {
                self.tell_stack_block(id, spell, told);
            }
            // Client:UseLiveBlockedMessage: the caster (not a bard) is told what blocked the buff
            if self.rules.b("Client:UseLiveBlockedMessage") {
                let blocker = self.spells.get(blocking).map(|b| b.name.clone());
                let target_name = self.entity.mob_ref(id).map(|m| {
                    String::from_utf8_lossy(&m.name)
                        .trim_end_matches('\0')
                        .to_string()
                });
                if let (Some(blocker), Some(target_name), Some(c)) = (
                    blocker,
                    target_name,
                    self.entity.clients.get_mut(&buff.caster),
                ) && c.class_ != 8
                {
                    c.message(
                        13,
                        &format!(
                            "Your {} did not take hold on {}. (Blocked by {}.)",
                            spell.name, target_name, blocker
                        ),
                    );
                }
            }
            // Bots:BotsUseLiveBlockedMessage (spells.cpp:3604): a bot's owner is told, except for a bard
            if self.rules.b("Bots:BotsUseLiveBlockedMessage")
                && let Some(bot) = self
                    .entity
                    .npcs
                    .get(&buff.caster)
                    .filter(|n| n.bot.is_some() && n.class_ != 8)
                && let Some(owner) = bot.bot.as_deref().and_then(|b| b.owner)
                && let Some(blocker) = self.spells.get(blocking).map(|b| b.name.clone())
                && let Some(target_name) = self.entity.mob_ref(id).map(|m| {
                    String::from_utf8_lossy(&m.name)
                        .trim_end_matches('\0')
                        .to_string()
                })
            {
                let text = format!(
                    "{}'s {} did not take hold on {}. (Blocked by {}.)",
                    self.bot_name_of(buff.caster),
                    spell.name,
                    target_name,
                    blocker
                );
                if let Some(c) = self.entity.clients.get_mut(&owner) {
                    c.message(SPELL_FAILURE, &text);
                }
            }
            self.quest_spell_blocked(id, buff.caster, blocking, spell.id);
            return None;
        }
        // the slot of the buff it overwrites (whatever window it is in), else the first free one of the window
        // (a discipline buff takes its own slot first: spells.cpp:3644 skips the overwritten slot for it)
        let free = (start..end).find(|&i| buffs.slots[i].is_none());
        let slot = if disc {
            free.or(replace.first().copied())
        } else {
            replace.first().copied().or(free)
        };
        let slot = match slot {
            Some(s) => s,
            // Mob::AddBuff: no room and nothing to overwrite: a detrimental buff takes the slot of the first
            // beneficial buff (any slot, as upstream), which fades
            None if spell.formula.detrimental && replace.is_empty() => {
                let first = buffs.slots.iter().position(|b| {
                    b.as_ref()
                        .and_then(|b| self.spells.get(b.row.spell_id))
                        .is_some_and(|e| e.is_beneficial())
                })?;
                self.fade_spell_buff(id, first);
                first
            }
            None => return None,
        };
        // AddBuff (spells.cpp:3694, 3702): "do not fade buff if from bard pulse, live does not give a fades message": a
        // song's own pulse (the caster's `bardsong` is this spell) takes the slot of the buff it refreshes without
        // stripping it
        let from_bard_song_pulse = self.entity.clients.get(&buff.caster).is_some_and(|c| {
            c.casting
                .song
                .as_ref()
                .is_some_and(|s| s.spell.id == spell.id)
        });
        if !from_bard_song_pulse {
            for i in replace {
                self.fade_spell_buff(id, i);
            }
        }
        // Mob::AddBuff: an Aegolism line buff takes off the symbol and AC buffs it replaces
        if spell.is_aegolism() {
            let strip: Vec<usize> = self.entity.mob_ref(id).map_or(vec![], |m| {
                m.buffs
                    .slots
                    .iter()
                    .enumerate()
                    // GetMaxBuffSlots: the long buffs only
                    .take(if npc {
                        NpcSlots::of(&self.rules).buff
                    } else {
                        LONG_SLOTS
                    })
                    .filter(|(_, b)| {
                        b.as_ref()
                            .and_then(|b| self.spells.get(b.row.spell_id))
                            .is_some_and(|e| e.is_aegolism_symbol() || e.is_aegolism_armor_class())
                    })
                    .map(|(i, _)| i)
                    .collect()
            });
            for i in strip {
                self.fade_spell_buff(id, i);
            }
        }
        let mut buff = buff;
        // SE_DeathSave: the caster's Unfailing Divinity (SE 277) becomes the buff's extra chance
        if spell.formula.effect_id.contains(&150) {
            buff.row.ExtraDIChance = self.bonus_sum_limit(buff.caster, 277, None);
        }
        buff.row.slot_id = slot as u8;
        let buffs = self.buffs_mut(id).unwrap();
        buffs.slots[slot] = Some(buff.clone());
        buffs.dirty = true;
        // Mob::SpellEffect: SetEndurUpkeep(true)
        if spell.formula.endurance_upkeep > 0 {
            buffs.endur_upkeep = true;
        }
        // (no OP_Buff duration packet here: DoBuffTic sends SendBuffDurationPacket only where `UpdateClient` is set,
        // for clients before SoF; this zone serves RoF2 only, spell_effects.cpp:3869-3880)
        // Mob::AddBuff: UpdateClient for a buff with hit numbers or a duration longer than the spell's own formula gives
        // (a focus lengthened it): the next buff pass sends the client the duration. shortcut: not for a level override
        let base = self.rules.f().calc_buff_duration_formula(
            i32::from(buff.row.caster_level),
            spell.formula.buff_duration_formula as i32,
            spell.formula.buff_duration as i32,
        );
        if !npc
            && (buff.row.numhits > 0 || buff.row.ticsremaining > 1 + base)
            && let Some(b) = self.buffs_mut(id)
            // `UpdateClient` is a flag of the slot: two landings before the pass are one refresh
            && !b.update_client.contains(&slot)
        {
            b.update_client.push(slot);
        }
        self.recalculate_buffs(id);
        // Mob::SpellEffect (UF and later): the whole buff list goes to the client, which is what
        // puts the icon in the buff or song window (OP_Buff only updates a known buff)
        if id == aimed {
            self.send_buffs_to_own_client(id);
        } else {
            // Mob::SpellEffect sends the list of `this`, the spell's target (spell_effects.cpp:150-156); the holder
            // gets its own only from AddBuff, while it targets itself (spells.cpp:3756-3770)
            self.queue_buffs_to_targeters(id);
            if self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| c.combat.target == Some(id))
            {
                self.send_buffs_packet(id);
            }
            self.send_buffs_packet(aimed);
        }
        Some(slot)
    }

    pub(crate) fn fade_spell_buff(&mut self, id: u16, slot: usize) {
        self.fade_spell_buff_recalc(id, slot, true);
    }

    /// `Mob::BuffFadeBySlot(slot, iRecalcBonuses)`: without the recalculation the bonuses of the faded buff stay until the
    /// next one
    pub(crate) fn fade_spell_buff_recalc(&mut self, id: u16, slot: usize, recalc: bool) {
        // Mob::BuffFadeBySlot: EVENT_SPELL_FADE right after the client's fade packet; a non-zero
        // return ends the fade there, so the buff stays in its slot (kept from the C++)
        let mut packet_sent = false;
        if let Some(buff) = self
            .entity
            .mob_ref(id)
            .and_then(|m| m.buffs.slots.get(slot).cloned().flatten())
            && self.quest_spell_has_sub(buff.row.spell_id, crate::quest::Event::SpellFade)
        {
            self.queue_buff_packet(id, slot, &buff, true);
            packet_sent = true;
            let data = format!(
                "{} {} {} {slot}",
                buff.caster, buff.row.ticsremaining, buff.row.caster_level
            );
            let event = crate::quest::Event::SpellFade;
            if self.quest_event_spell(event, id, buff.row.spell_id, &data) != 0 {
                return;
            }
        }
        let Some(buffs) = self.buffs_mut(id) else {
            return;
        };
        let Some(buff) = buffs.slots.get_mut(slot).and_then(Option::take) else {
            return;
        };
        buffs.dirty = true;
        if !packet_sent {
            self.queue_buff_packet(id, slot, &buff, true);
        }
        if recalc {
            self.recalculate_buffs(id);
        }
        // BuffFadeBySlot -> SE_Charm: the NPC is nobody's pet any more
        if self
            .spells
            .get(buff.row.spell_id)
            .is_some_and(|s| Self::is_charm_spell(s))
        {
            self.charm_faded(id);
        }
        // BuffFadeBySlot -> SE_Illusion / SE_IllusionCopy: the base look comes back
        if self
            .spells
            .get(buff.row.spell_id)
            .is_some_and(|s| s.formula.effect_id.iter().any(|&e| matches!(e, 58 | 156)))
        {
            self.illusion_faded(id);
        }
        // BuffFadeBySlot -> SE_Levitate: the float ends unless another buff keeps it up
        if self
            .spells
            .get(buff.row.spell_id)
            .is_some_and(|s| s.formula.effect_id.contains(&57))
        {
            self.levitate_faded(id);
        }
        // BuffFadeBySlot -> SE_Fear / SE_Blind: the NPC stops running about unless the other keeps it up
        if let Some(fear) = self.spells.get(buff.row.spell_id).and_then(|s| {
            let e = &s.formula.effect_id;
            (e.contains(&20) || e.contains(&23)).then(|| e.contains(&23))
        }) {
            self.fear_faded(id, fear);
        }
        // BuffFadeBySlot -> SE_SetBodyType
        if let Some(sp) = self.spells.get(buff.row.spell_id).cloned() {
            self.rest_effects_faded(id, &sp);
        }
        // BuffFadeBySlot -> SE_Weapon_Stance: the buff it cast fades with it
        if self
            .spells
            .get(buff.row.spell_id)
            .is_some_and(|s| s.formula.effect_id.contains(&476))
        {
            self.weapon_stance_buff_faded(id);
        }
        // BuffFadeBySlot -> SE_AlterNPCLevel: the NPC is its own level again
        if self
            .spells
            .get(buff.row.spell_id)
            .is_some_and(|s| s.formula.effect_id.contains(&107))
            && let Some(n) = self.entity.npcs.get_mut(&id)
        {
            n.level = n.npc_type.level;
        }
        // BuffFadeBySlot: the spell's nimbus goes (Mob::RemoveNimbusEffect)
        if let Some(e) = self
            .spells
            .get(buff.row.spell_id)
            .map(|s| s.extra.ints.nimbus_effect)
            .filter(|&e| e > 0)
        {
            if let Some(m) = self.entity.mob_mut(id) {
                m.combat.clear_nimbus_effect(e as u32);
            }
            self.send_nimbus(id, e as u32, false);
        }
        // BuffFadeBySlot -> SE_SummonHorse: the rider dismounts
        if self
            .spells
            .get(buff.row.spell_id)
            .is_some_and(|s| s.formula.effect_id.contains(&crate::horse::SE_SUMMON_HORSE))
        {
            self.set_horse_id(id, 0);
        }
        // notify caster (or their master) of buff that it's worn off
        if buff.caster != id
            && let Some(sp) = self.spells.get(buff.row.spell_id).cloned()
            && !crate::bard::is_bard_song(&sp)
            && self.entity.mob_ref(buff.caster).is_some()
        {
            let notify = self
                .entity
                .npcs
                .get(&buff.caster)
                .and_then(|n| n.pet.as_ref())
                .map_or(buff.caster, |p| p.owner);
            let name = self.clean_name(id);
            if let Some(c) = self.entity.clients.get_mut(&notify) {
                // Chat::SpellWornOff, SPELL_WORN_OFF_OF
                c.message_string_args(284, 436, &[sp.name.as_bytes(), &name]);
            }
        }
        // Mob::BuffFadeBySlot ends with MakeBuffsPacket(false) for the client itself
        self.send_buffs_to_own_client(id);
    }

    pub(crate) fn send_buffs_to_own_client(&mut self, id: u16) {
        // QueueClientsByTarget: whoever targets the mob sees the change in the target window
        self.queue_buffs_to_targeters(id);
        // AddBuff / BuffFadeBySlot: a client's pet shows its buffs in the owner's pet buff window
        if self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.pet.as_ref())
            .is_some_and(|p| self.entity.clients.contains_key(&p.owner))
        {
            self.send_pet_buffs(id);
        }
        if self.entity.clients.contains_key(&id) {
            self.send_buffs_packet(id);
        }
    }

    /// Client::MakeBuffFadePacket (fade) and Client::SendBuffDurationPacket (not fade) as OP_Buff
    pub(crate) fn queue_buff_packet(&mut self, id: u16, slot: usize, buff: &Buff, fade: bool) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let mut packet: SpellBuffPacket_Struct = pod::zeroed();
        packet.entityid = u32::from(id);
        packet.slotid = slot as u32;
        packet.bufffade = u32::from(fade);
        packet.buff.effect_type = 2;
        packet.buff.spellid = u32::from(buff.row.spell_id);
        if !fade {
            // Client::SendBuffDurationPacket
            packet.buff.duration = buff.row.ticsremaining;
            packet.buff.level = if buff.row.caster_level > 0 {
                buff.row.caster_level
            } else {
                c.level
            };
            packet.buff.bard_modifier = buff.row.instrument_mod as u8;
            packet.buff.counters = [
                buff.row.dot_rune as u32,
                buff.row.magic_rune,
                buff.row.melee_rune,
                buff.row.counters,
            ]
            .into_iter()
            .find(|&v| v != 0)
            .unwrap_or(0);
            packet.buff.player_id = u32::from(buff.caster);
            packet.buff.num_hits = buff.row.numhits;
            packet.buff.y = buff.row.caston_y as f32;
            packet.buff.x = buff.row.caston_x as f32;
            packet.buff.z = buff.row.caston_z as f32;
        }
        c.queue(OP_Buff, pod::bytes(&packet).to_vec());
        if fade {
            packet.buff.spellid = u32::MAX;
            c.queue(OP_Buff, pod::bytes(&packet).to_vec());
            // MakeBuffFadePacket(send_message): the spell's fade text, Chat::Spells (sent even when empty)
            let text = self
                .spells
                .get(buff.row.spell_id)
                .map_or_else(Vec::new, |sp| {
                    eq_db_repos::latin1_encode(&sp.extra.spell_fades)
                });
            if let Some(c) = self.entity.clients.get_mut(&id) {
                let mut body = 264u32.to_le_bytes().to_vec();
                body.extend(text);
                body.push(0);
                c.queue(eq_rof2::ops::OP_ColoredText, body);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;

    struct NoRoll;
    impl EqRandom for NoRoll {
        fn int_range(&mut self, _: i32, _: i32) -> i32 {
            panic!("unexpected integer roll")
        }

        fn real_range(&mut self, _: f64, _: f64) -> f64 {
            panic!("unexpected real roll")
        }
    }

    fn spell(id: u16, effect: i32, strength: i32) -> SpellData {
        let mut result = SpellData::from_row(SpellsNew::default(), id);
        // the row default short_buff_box (-1) is a short buff since Mob::GetFirstBuffSlot takes it as a bool
        result.short_buff = false;
        result.formula.effect_id = [254; 12];
        result.formula.effect_id[0] = effect;
        result.formula.base_value[0] = strength;
        result.formula.formula[0] = 100;
        result.formula.good_effect = 1;
        result
    }

    fn buff(caster: u16, level: u8) -> Buff {
        Buff {
            row: CharacterBuffs {
                caster_level: level,
                ..Default::default()
            },
            caster,
        }
    }

    #[test]
    fn stacking_rejects_weaker_buffs_and_refreshes_equal_ones() {
        let caster = buff(1, 10);
        let mob = Mob::default();
        let old = spell(100, 4, 15);
        let mut incoming = spell(101, 4, 14);
        let decide = |incoming: &SpellData, new_caster: &Buff| {
            compare(
                &eq_formulas::Vanilla,
                (&old, &caster),
                (incoming, new_caster),
                false,
                &mob,
                &[],
                &mut NoRoll,
            )
        };
        assert_eq!(decide(&incoming, &caster), Stack::Reject);
        incoming.formula.base_value[0] = 15;
        assert_eq!(decide(&incoming, &caster), Stack::Replace);
        incoming.formula.effect_id.swap(0, 1);
        assert_eq!(decide(&incoming, &caster), Stack::Coexist);
        assert_eq!(decide(&old, &buff(2, 9)), Stack::Reject);
    }

    /// Mob::CheckStackConflict's rules: a beneficial bard song and a beneficial spell that is not stack; an effect
    /// the client ignores in stacking does not conflict; a single target spell does not overwrite the equal group
    /// version; complete heals never stack; Eye of Zomm does not take hold again; the same Improved Taunt spell
    /// overwrites from a lower level; the same mana burn never stacks; the same stackable DoT is compared by value.
    /// Before, each of these was decided by the effect values or the caster level alone.
    #[test]
    fn check_stack_conflict_rules() {
        let mob = Mob::default();
        let decide = |old: &SpellData, ol: u8, new: &SpellData, nl: u8| {
            compare(
                &eq_formulas::Vanilla,
                (old, &buff(1, ol)),
                (new, &buff(1, nl)),
                false,
                &mob,
                &[],
                &mut NoRoll,
            )
        };
        // a bard song and a spell no bard has
        let mut song = spell(100, 4, 15);
        song.formula.classes = [255; 16];
        song.formula.classes[7] = 1;
        let mut plain = spell(101, 4, 14);
        plain.formula.classes = [255; 16];
        for s in [&mut song, &mut plain] {
            s.formula.detrimental = false;
            s.formula.good_effect = 1;
        }
        assert_eq!(decide(&song, 10, &plain, 10), Stack::Coexist);
        // levitate is ignored in stacking
        assert_eq!(
            decide(&spell(102, 57, 5), 10, &spell(103, 57, 1), 10),
            Stack::Coexist
        );
        // the single target version of an equal group spell
        let mut group = spell(104, 4, 15);
        group.formula.target_type = 41;
        let mut single = spell(105, 4, 15);
        single.formula.target_type = 5;
        assert_eq!(decide(&group, 10, &single, 10), Stack::Reject);
        assert_eq!(decide(&single, 10, &group, 10), Stack::Replace);
        // complete heal
        assert_eq!(
            decide(&spell(106, 101, 1), 10, &spell(107, 101, 1), 10),
            Stack::RejectCompleteHeal
        );
        // the same spell
        assert_eq!(
            decide(&spell(323, 4, 1), 1, &spell(323, 4, 1), 60),
            Stack::Reject,
            "Eye of Zomm"
        );
        assert_eq!(
            decide(&spell(108, 444, 1), 10, &spell(108, 444, 1), 9),
            Stack::Replace
        );
        assert_eq!(
            decide(&spell(108, 4, 1), 10, &spell(108, 4, 1), 9),
            Stack::Reject
        );
        assert_eq!(
            decide(&spell(109, 350, 1), 1, &spell(109, 350, 1), 60),
            Stack::Reject,
            "mana burn"
        );
        let mut dot = spell(110, 0, -10);
        dot.formula.detrimental = true;
        dot.formula.good_effect = 0;
        dot.formula.buff_duration_formula = 3;
        assert_eq!(
            decide(&dot, 10, &dot, 9),
            Stack::Replace,
            "a DoT of the same value refreshes"
        );
    }

    /// `Spells:AlwaysStackSpells`: a listed spell stacks with a different one that would reject it.
    #[test]
    fn always_stack_spells_rule_skips_the_conflict() {
        let caster = buff(1, 10);
        let mob = Mob::default();
        let old = spell(100, 4, 15);
        let incoming = spell(101, 4, 14);
        let decide = |always: &[u16]| {
            compare(
                &eq_formulas::Vanilla,
                (&old, &caster),
                (&incoming, &caster),
                false,
                &mob,
                always,
                &mut NoRoll,
            )
        };
        assert_eq!(decide(&[]), Stack::Reject);
        assert_eq!(decide(&[101]), Stack::Coexist);
        assert_eq!(decide(&[100]), Stack::Coexist);
        let mut rules = crate::rules::Rules::default();
        rules.set("Spells:AlwaysStackSpells", "5, 101,x");
        assert_eq!(always_stack_spells(&rules), vec![5, 101]);
    }

    #[test]
    fn separate_npc_dot_casters_stack_unless_spell_is_exempt() {
        let mut dot = spell(100, se::CURRENT_HP, -15);
        dot.formula.detrimental = true;
        dot.formula.good_effect = 0;
        let decide = |dot: &SpellData, caster: u16, npc| {
            compare(
                &eq_formulas::Vanilla,
                (dot, &buff(1, 10)),
                (dot, &buff(caster, 10)),
                npc,
                &Mob::default(),
                &[],
                &mut NoRoll,
            )
        };
        assert_eq!(decide(&dot, 2, true), Stack::Coexist);
        assert_eq!(decide(&dot, 1, true), Stack::Replace);
        assert_eq!(decide(&dot, 2, false), Stack::Replace);
        dot.dot_exempt = true;
        assert_eq!(decide(&dot, 2, true), Stack::Replace);
    }

    #[test]
    fn a_screech_buff_refuses_a_screech_minus_one_spell() {
        let old = spell(100, 4, 15);
        let mut screech = spell(101, 123, -1);
        screech.formula.detrimental = false;
        let mut mob = Mob::default();
        let decide = |mob: &Mob| {
            compare(
                &eq_formulas::Vanilla,
                (&old, &buff(1, 10)),
                (&screech, &buff(1, 10)),
                false,
                mob,
                &[],
                &mut NoRoll,
            )
        };
        assert_eq!(decide(&mob), Stack::Coexist);
        mob.spellbonuses.more.screech = 1;
        assert_eq!(decide(&mob), Stack::RejectScreech);
    }

    /// CheckStackConflict runs the stacking commands of every slot before it compares any value (spells.cpp:3150-3270,
    /// then 3300): an overwrite command in slot 1 wins over a weaker value in slot 0.
    #[test]
    fn stacking_commands_come_before_the_value_comparison() {
        let old = spell(100, 4, 15);
        let mut new = spell(101, 4, 10);
        new.formula.effect_id[1] = se::STACKING_COMMAND_OVERWRITE;
        new.formula.base_value[1] = 4;
        new.formula.formula[1] = 201;
        new.formula.max_value[1] = 16;
        let got = compare(
            &eq_formulas::Vanilla,
            (&old, &buff(1, 10)),
            (&new, &buff(1, 10)),
            false,
            &Mob::default(),
            &[],
            &mut NoRoll,
        );
        assert_eq!(got, Stack::Replace);
    }

    #[test]
    fn stacking_commands_match_effect_and_threshold() {
        let old = spell(100, 4, 15);
        let mut command = spell(101, se::STACKING_COMMAND_OVERWRITE, 4);
        command.formula.formula[0] = 201;
        command.formula.max_value[0] = 16;
        command.formula.detrimental = false;
        let decide = |first: &SpellData, second: &SpellData| {
            compare(
                &eq_formulas::Vanilla,
                (first, &buff(1, 10)),
                (second, &buff(1, 10)),
                false,
                &Mob::default(),
                &[],
                &mut NoRoll,
            )
        };
        assert_eq!(decide(&old, &command), Stack::Replace);
        command.formula.max_value[0] = 15;
        assert_eq!(decide(&old, &command), Stack::Coexist);
        command.formula.effect_id[0] = se::STACKING_COMMAND_BLOCK;
        command.formula.max_value[0] = 16;
        let mut new = old.clone();
        new.formula.detrimental = false;
        assert_eq!(decide(&command, &new), Stack::Reject);
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;

    #[test]
    fn mystical_attune_adds_long_buff_slots() {
        let mut m = Mob {
            level: 60,
            ..Default::default()
        };
        assert_eq!(current_buff_slots(&m), 15);
        m.level = 75;
        m.aabonuses.more.buff_slot_increase = 5;
        assert_eq!(current_buff_slots(&m), 22);
        m.aabonuses.more.buff_slot_increase = 100;
        assert_eq!(current_buff_slots(&m), LONG_SLOTS);
    }
    /// Mob::AddBuff with every buff slot taken and nothing to overwrite: a detrimental buff takes the slot of the
    /// first beneficial buff, which fades; a beneficial one is refused. Before, the detrimental buff was refused too.
    #[tokio::test]
    async fn a_detrimental_buff_on_a_full_bar_takes_the_first_beneficial_slot() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        let (mut s, c, _) = zone_fixture();
        let slots = current_buff_slots(&s.spell_mob(c).unwrap());
        for i in 0..slots {
            let id = 600 + i as u16;
            let mut good = spell(id, 1 + i as i32, 5, 100, false);
            good.formula.good_effect = 1;
            s.spells.insert_for_test(good);
            let b = s.buffs_mut(c).unwrap();
            b.slots.resize_with(slots.max(b.slots.len()), || None);
            b.slots[i] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: id,
                    caster_level: 10,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
        }
        let row = |spell_id| Buff {
            row: CharacterBuffs {
                spell_id,
                caster_level: 10,
                ticsremaining: 10,
                ..Default::default()
            },
            caster: 0,
        };
        let mut more = spell(700, 200, 5, 100, false);
        more.formula.good_effect = 1;
        s.spells.insert_for_test(more.clone());
        assert_eq!(
            s.add_spell_buff(c, &more, row(700)),
            None,
            "no room for a beneficial buff"
        );
        let dot = spell(701, 0, -5, 100, true);
        s.spells.insert_for_test(dot.clone());
        assert_eq!(s.add_spell_buff(c, &dot, row(701)), Some(0));
        let b = s.buffs_mut(c).unwrap();
        assert_eq!(b.slots[0].as_ref().map(|b| b.row.spell_id), Some(701));
    }

    /// AddBuff: a spell that would overwrite two buffs fades only the first (`ret == 1 && !will_overwrite`,
    /// spells.cpp:3633) and takes its slot, whatever the window (spells.cpp:3644).
    #[tokio::test]
    async fn only_the_first_overwritable_buff_is_replaced_in_its_own_slot() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        let (mut s, c, _) = zone_fixture();
        for (slot, id, eff) in [(3usize, 800u16, 1), (7, 801, 4)] {
            let mut old = spell(id, eff, 5, 100, false);
            old.formula.good_effect = 1;
            s.spells.insert_for_test(old);
            let b = s.buffs_mut(c).unwrap();
            b.slots.resize_with(slot + 1, || None);
            b.slots[slot] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: id,
                    caster_level: 10,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
        }
        let mut new = spell(802, 1, 100, 100, false);
        new.formula.effect_id[1] = 4;
        new.formula.formula[1] = 100;
        new.formula.base_value[1] = 100;
        new.formula.good_effect = 1;
        s.spells.insert_for_test(new.clone());
        let row = Buff {
            row: CharacterBuffs {
                spell_id: 802,
                caster_level: 10,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        };
        assert_eq!(s.add_spell_buff(c, &new, row), Some(3));
        let b = s.buffs_mut(c).unwrap();
        assert_eq!(b.slots[3].as_ref().map(|b| b.row.spell_id), Some(802));
        assert_eq!(b.slots[7].as_ref().map(|b| b.row.spell_id), Some(801));
    }

    /// AddBuff (spells.cpp:3694, 3702): "do not fade buff if from bard pulse, live does not give a fades message": the
    /// pulse of the caster's own song lands the spell again in the slot of the buff it overwrites and does not strip
    /// it (no fade packet, no "fades" line); any other landing of the same spell does. Before, every pulse faded the
    /// song's buff.
    #[tokio::test]
    async fn a_songs_own_pulse_refreshes_its_buff_without_a_fade() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        let (mut s, c, _) = zone_fixture();
        let mut song = spell(701, 11, 5, 110, false);
        song.formula.good_effect = 1;
        let song = std::sync::Arc::new(song);
        s.spells.insert_for_test((*song).clone());
        let row = |tics| Buff {
            row: CharacterBuffs {
                spell_id: 701,
                caster_level: 10,
                ticsremaining: tics,
                ..Default::default()
            },
            caster: c,
        };
        assert_eq!(s.add_spell_buff(c, &song, row(3)), Some(0));
        let fades = |s: &mut Server| {
            let cl = s.cl(c).unwrap();
            let n = cl
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_ColoredText)
                .count();
            cl.outbox.clear();
            n
        };
        fades(&mut s);
        // not the caster's song: the old buff is stripped, and the client reads that it faded
        assert_eq!(s.add_spell_buff(c, &song, row(3)), Some(0));
        assert_eq!(
            fades(&mut s),
            1,
            "a plain refresh fades the buff it replaces"
        );
        // the caster's song is this spell: the pulse takes the slot with no fade
        s.cl(c).unwrap().casting.song = Some(crate::bard::Song {
            spell: song.clone(),
            slot: 0,
            target: c,
            timer: crate::timer::Timer::new(6000),
        });
        assert_eq!(s.add_spell_buff(c, &song, row(3)), Some(0));
        assert_eq!(fades(&mut s), 0, "its own pulse does not");
    }

    /// Client::GetFirstBuffSlot(disc): a discipline buff on oneself lives in the slot after the long and short
    /// ones (62, RoF2 DISC_BUFFS), not in a long slot (spells.cpp:3564, 3504).
    #[tokio::test]
    async fn a_discipline_buff_takes_the_discipline_slot() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        let (mut s, c, _) = zone_fixture();
        let mut disc = spell(900, 1, 5, 100, false);
        disc.formula.good_effect = 1;
        disc.formula.target_type = 6;
        disc.extra.ints.is_discipline = 1;
        s.spells.insert_for_test(disc.clone());
        let row = Buff {
            row: CharacterBuffs {
                spell_id: 900,
                caster_level: 10,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        };
        assert_eq!(s.add_spell_buff(c, &disc, row), Some(DISC_SLOT));
        assert_eq!(DISC_SLOT, 62);
    }

    /// Client::GetFirstBuffSlot(disc, song) looks at `song` first: a discipline with a short_buff_box takes a song
    /// slot and leaves the discipline slot free. Before, it took the discipline slot.
    #[tokio::test]
    async fn a_short_window_discipline_goes_to_the_song_window() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        let (mut s, c, _) = zone_fixture();
        let mut disc = spell(900, 1, 5, 100, false);
        disc.formula.good_effect = 1;
        disc.formula.target_type = 6;
        disc.extra.ints.is_discipline = 1;
        disc.short_buff = true;
        s.spells.insert_for_test(disc.clone());
        let row = Buff {
            row: CharacterBuffs {
                spell_id: 900,
                caster_level: 10,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        };
        assert_eq!(s.add_spell_buff(c, &disc, row), Some(LONG_SLOTS));
    }

    /// SCREECH_BUFF_BLOCK is sent by the Screech check of CheckStackConflict only (spells.cpp:3170-3175). A Screech -1 spell
    /// that a same-line buff of a higher level refuses (the line before that check is reached) tells the mob nothing. Before,
    /// every refusal of a Screech -1 spell under a Screech 1 buff sent it.
    #[tokio::test]
    async fn the_screech_block_message_is_sent_by_the_screech_check_only() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        for (same_line_first, told) in [(false, true), (true, false)] {
            let (mut s, c, _) = zone_fixture();
            let mut keeper = spell(31100, 123, 1, 100, false);
            // (not the same effects as the Screech -1 spell: that would be the same line)
            keeper.formula.effect_id[1] = 4;
            keeper.formula.detrimental = false;
            let mut bad = spell(31101, 123, -1, 100, false);
            bad.formula.detrimental = false;
            s.spells.insert_for_test(keeper.clone());
            s.spells.insert_for_test(bad.clone());
            let row = |id: u16, level: u8| Buff {
                row: CharacterBuffs {
                    spell_id: id,
                    caster_level: level,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: c,
            };
            let b = s.buffs_mut(c).unwrap();
            b.slots.resize_with(DISC_SLOT + 1, || None);
            if same_line_first {
                // the same spell, at a higher level, comes first: it refuses before the Screech check
                b.slots[0] = Some(row(31101, 30));
                b.slots[1] = Some(row(31100, 10));
            } else {
                b.slots[0] = Some(row(31100, 10));
            }
            // (the bonuses of the Screech 1 buff)
            b.stats.more.screech = 1;
            s.cl(c).unwrap().outbox.clear();
            assert_eq!(s.add_spell_buff(c, &bad, row(31101, 10)), None);
            // (string id, colour) of the formatted messages: SCREECH_BUFF_BLOCK (12448) on channel 289
            let sent: Vec<(u32, u32)> = s
                .cl(c)
                .unwrap()
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_FormattedMessage)
                .map(|(_, d)| {
                    (
                        u32::from_le_bytes(d[4..8].try_into().unwrap()),
                        u32::from_le_bytes(d[8..12].try_into().unwrap()),
                    )
                })
                .collect();
            let want: &[(u32, u32)] = if told { &[(12448, 289)] } else { &[] };
            assert_eq!(sent, want, "same line first {same_line_first}");

            // the buff-stack question of the AI asks CheckStackConflict the same way: the client is told there too
            if !same_line_first {
                s.cl(c).unwrap().outbox.clear();
                assert!(!s.can_buff_stack(c, &bad, 10, true));
                let n = s
                    .cl(c)
                    .unwrap()
                    .outbox
                    .iter()
                    .filter(|(op, _)| *op == eq_rof2::ops::OP_FormattedMessage)
                    .count();
                assert_eq!(n, 1, "CanBuffStack tells the client too");
            }
        }
    }

    /// CheckStackConflict's Eye of Zomm: cast again while it is on, it does not take hold, and the mob is told
    /// SPELL_NO_HOLD (263). Before, it overwrote itself silently.
    #[tokio::test]
    async fn eye_of_zomm_does_not_take_hold_twice() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        let (mut s, c, _) = zone_fixture();
        let zomm = spell(323, 4, 5, 100, false);
        s.spells.insert_for_test(zomm.clone());
        let row = || Buff {
            row: CharacterBuffs {
                spell_id: 323,
                caster_level: 10,
                ticsremaining: 10,
                ..Default::default()
            },
            caster: c,
        };
        assert!(s.add_spell_buff(c, &zomm, row()).is_some());
        s.cl(c).unwrap().outbox.clear();
        assert_eq!(s.add_spell_buff(c, &zomm, row()), None);
        assert!(!s.cl(c).unwrap().outbox.is_empty(), "SPELL_NO_HOLD is sent");
    }

    /// SaveBuffs and LoadBuffs cover the long slots only (`GetMaxBuffSlots()` is LONG_BUFFS, zonedb.cpp:2906, 2914, 2924, 2958 and 2977): a
    /// song or a discipline is not kept across a camp or a zone. Before, a live one was written and read back (found by the
    /// diff fuzz: a bard song and Focused Will left rows in slots 44 and 62 that C++ does not have).
    #[test]
    fn songs_and_disciplines_are_neither_saved_nor_loaded() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        let (mut s, _, _) = zone_fixture();
        s.spells.insert_for_test(spell(31020, 1, 1, 100, false));
        let row = |slot: usize| CharacterBuffs {
            slot_id: slot as _,
            spell_id: 31020,
            ticsremaining: 9,
            ..Default::default()
        };
        let slots = [3, LONG_SLOTS - 1, LONG_SLOTS, LONG_SLOTS + 2, DISC_SLOT];
        // loaded: the long slots only
        let mut b = Buffs::from_rows(slots.iter().map(|&i| row(i)).collect(), &s.spells);
        let got: Vec<usize> = (0..b.slots.len())
            .filter(|&i| b.slots[i].is_some())
            .collect();
        assert_eq!(got, vec![3, LONG_SLOTS - 1]);
        // saved: the long slots only (the song and discipline slots hold live buffs)
        for i in slots {
            b.slots[i] = Some(Buff {
                row: row(i),
                caster: 0,
            });
        }
        b.mark_dirty();
        let saved: Vec<u8> = b
            .take_save_rows(7)
            .unwrap()
            .iter()
            .map(|r| r.slot_id)
            .collect();
        assert_eq!(saved, vec![3, LONG_SLOTS as u8 - 1]);
    }

    /// The C++ buff load ends by looking at the first long-slot buff with a charm or an illusion only (zonedb.cpp:3020):
    /// a charm and an illusion that is not persistent are dropped, a persistent illusion stays, and the loop stops there.
    /// Before, every buff row was kept.
    #[test]
    fn loading_buffs_drops_the_first_charm_or_non_persistent_illusion() {
        let (mut s, _, _) = crate::spell_effects::tests::zone_fixture();
        for (id, effect) in [(31010, 1), (31913, 22), (34400, 58)] {
            s.spells.insert_for_test(crate::spell_effects::tests::spell(
                id, effect, 1, 100, false,
            ));
        }
        let load = |s: &crate::Server, spells: &[(u16, u8)], at: &[usize]| {
            let rows = at
                .iter()
                .zip(spells)
                .map(|(&slot, &(spell_id, persistent))| CharacterBuffs {
                    slot_id: slot as _,
                    spell_id,
                    persistent,
                    ticsremaining: 9,
                    ..Default::default()
                })
                .collect();
            let b = Buffs::from_rows(rows, &s.spells);
            assert!(b.loaded);
            b.slots
                .iter()
                .map(|x| x.as_ref().map(|b| b.row.spell_id))
                .collect::<Vec<_>>()
        };
        // a charm goes and ends the pass: the illusion after it stays
        let v = load(&s, &[(31010, 0), (31913, 0), (34400, 0)], &[0, 1, 2]);
        assert_eq!((v[0], v[1], v[2]), (Some(31010), None, Some(34400)));
        // an illusion that is not persistent goes and ends the pass: the charm after it stays
        let v = load(&s, &[(34400, 0), (31913, 0)], &[0, 1]);
        assert_eq!((v[0], v[1]), (None, Some(31913)));
        // a persistent illusion stays and ends the pass too
        let v = load(&s, &[(34400, 1), (31913, 0)], &[0, 1]);
        assert_eq!((v[0], v[1]), (Some(34400), Some(31913)));
    }

    /// `LoadBuffs` finds the caster by name. Before, a loaded buff had no caster until it was recast.
    #[tokio::test]
    async fn a_loaded_buff_finds_its_caster_by_name() {
        use crate::spell_effects::tests::zone_fixture;
        let (mut s, caster, _npc) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().name = b"Aster".to_vec();
        let mut buffs = Buffs {
            slots: vec![None; 2],
            ..Default::default()
        };
        for (slot, name) in ["aster", "gone"].into_iter().enumerate() {
            buffs.slots[slot] = Some(Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    caster_name: name.into(),
                    ..Default::default()
                },
                caster: 0,
            });
        }
        s.find_buff_casters(&mut buffs);
        let casters: Vec<u16> = buffs.slots.iter().flatten().map(|b| b.caster).collect();
        assert_eq!(casters, [caster, 0]);
    }
}
