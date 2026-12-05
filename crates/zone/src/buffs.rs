//! Buff slots, stacking and character_buffs round trips.

use eq_db_repos::tables::character_buffs::CharacterBuffs;
use eq_formulas::{Mob, StatBonuses, rng::EqRandom, spells::se};
use eq_rof2::{ops::OP_Buff, pod, structs::emu::SpellBuffPacket_Struct};

use crate::Server;
use crate::db::{Db, R};
use crate::spell_data::{SpellData, Spells};
use crate::structs::emu::PlayerProfile_Struct;
use crate::timer::Timer;

const LONG_SLOTS: usize = 42;
/// Client::GetCurrentSongSlots: RoF2's short buff (song) slots
const SHORT_SLOTS: usize = 20;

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
            Ok(rows) => {
                buffs.loaded = true;
                // Client::InitializeBuffSlots: every long and short slot starts empty
                buffs.slots.resize_with(LONG_SLOTS + SHORT_SLOTS, || None);
                for row in rows {
                    let slot = usize::from(row.slot_id);
                    if slot < buffs.slots.len() && spells.is_valid(u32::from(row.spell_id)) {
                        buffs.slots[slot] = Some(Buff { row, caster: 0 });
                    }
                }
            }
            Err(error) if db.pool.is_some() => crate::log!(Error, "LoadBuffs: {error}"),
            Err(_) => {}
        }
        buffs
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
            self.slots
                .iter()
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
    Replace,
}

/// `RuleS(Spells, AlwaysStackSpells)`: the comma separated spell ids.
pub(crate) fn always_stack_spells(rules: &crate::rules::Rules) -> Vec<u16> {
    rules
        .s("Spells:AlwaysStackSpells")
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect()
}

pub(crate) fn compare(
    f: &eq_formulas::DynFormulas,
    old: (&SpellData, &Buff),
    new: (&SpellData, &Buff),
    npc: bool,
    mob: &Mob,
    always_stack: &[u16],
    rng: &mut impl EqRandom,
) -> Stack {
    compare_res(f, old, new, npc, mob, always_stack, 0, rng)
}

impl Server {
    /// `IsResurrectionEffects(old)` -> `RuleI(Spells, ResurrectionEffectBlock)`, else 0: what
    /// `GetSpellResurrectionSicknessCheck` decides for a buff on the target that is the resurrection sickness.
    pub(crate) fn res_block_rule(&self, old: u16) -> i32 {
        let is_res = [
            "Character:ResurrectionSicknessSpellID",
            "Character:OldResurrectionSicknessSpellID",
        ]
        .iter()
        .any(|r| self.rules.i(r) == i32::from(old));
        if is_res {
            self.rules.i("Spells:ResurrectionEffectBlock")
        } else {
            0
        }
    }
}

/// `Mob::CheckStackConflict` with `res_rule` = `Spells:ResurrectionEffectBlock` when the old buff is the
/// resurrection sickness (0 otherwise): rule 1 refuses the new buff when a stacking value or an overwrite
/// would decide, rule 2 lets it take a slot of its own (`GetSpellResurrectionSicknessCheck`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn compare_res(
    f: &eq_formulas::DynFormulas,
    old: (&SpellData, &Buff),
    new: (&SpellData, &Buff),
    npc: bool,
    mob: &Mob,
    always_stack: &[u16],
    res_rule: i32,
    rng: &mut impl EqRandom,
) -> Stack {
    let res_verdict = || match res_rule {
        1 => Some(Stack::Reject),
        2 => Some(Stack::Coexist),
        _ => None,
    };
    let (old, existing) = old;
    let (new, incoming) = new;
    let (a, b) = (&old.formula, &new.formula);
    let distinct_dot_casters = npc
        && existing.caster != 0
        && incoming.caster != 0
        && existing.caster != incoming.caster
        && a.detrimental
        && b.detrimental;
    if old.id == new.id
        && !(distinct_dot_casters && !old.dot_exempt && a.effect_id.contains(&se::CURRENT_HP))
    {
        return if incoming.row.caster_level >= existing.row.caster_level {
            Stack::Replace
        } else {
            Stack::Reject
        };
    }

    // Spells:AlwaysStackSpells: a listed spell stacks with every other one
    if old.id != new.id && (always_stack.contains(&old.id) || always_stack.contains(&new.id)) {
        return Stack::Coexist;
    }

    let mut result = Stack::Coexist;
    for i in 0..a.effect_id.len() {
        if a.effect_id != b.effect_id {
            // SE_Screech (123): with a Screech 1 buff, a Screech -1 spell is refused (the message is not sent)
            if mob.spellbonuses.more.screech == 1 && b.effect_id[i] == 123 && b.base_value[i] == -1
            {
                return Stack::Reject;
            }
            if stacker_blocks(mob, old, existing, b.effect_id[i]) {
                return Stack::Reject;
            }
            for (s, o, buff, command, verdict) in [
                (
                    b,
                    a,
                    existing,
                    se::STACKING_COMMAND_OVERWRITE,
                    Stack::Replace,
                ),
                (a, b, incoming, se::STACKING_COMMAND_BLOCK, Stack::Reject),
            ] {
                if s.effect_id[i] != command
                    || (command == se::STACKING_COMMAND_BLOCK && b.detrimental)
                {
                    continue;
                }
                let j = s.formula[i].wrapping_sub(201) as usize;
                if o.effect_id.get(j) == Some(&s.base_value[i])
                    && value(f, mob, o, j, buff, rng) < i64::from(s.max_value[i])
                {
                    if command == se::STACKING_COMMAND_OVERWRITE
                        && let Some(v) = res_verdict()
                    {
                        return v;
                    }
                    return verdict;
                }
            }
        }
        let effect = a.effect_id[i];
        if effect != b.effect_id[i]
            || f.is_blank_spell_effect(old.id, a, i)
            || f.is_blank_spell_effect(new.id, b, i)
        {
            continue;
        }
        if effect == 1 && b.base_value[i] < 0 {
            continue;
        }
        if effect == se::CURRENT_HP {
            if a.detrimental && !b.detrimental {
                return Stack::Reject;
            }
            if b.detrimental && (!a.detrimental || old.id != new.id || distinct_dot_casters) {
                continue;
            }
        }
        let x = value(f, mob, a, i, existing, rng);
        let y = value(f, mob, b, i, incoming, rng);
        if effect == 3 {
            if x < 0 && y > 0 {
                return Stack::Reject;
            }
            if y < 0 && x > 0 {
                continue;
            }
        }
        if let Some(v) = res_verdict() {
            return v;
        }
        let offset = i64::from(effect == 11 || effect == 98) * 100;
        if y.saturating_sub(offset).unsigned_abs() < x.saturating_sub(offset).unsigned_abs() {
            return Stack::Reject;
        }
        result = Stack::Replace;
    }
    result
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
        let mob = self.spell_mob(id)?;
        let npc = mob.is_npc;
        // Client::GetFirstBuffSlot / Client::GetLastBuffSlot / Mob::GetLastBuffSlot: a song in the short slots, another buff in the long ones, an NPC's in 0..MaxBuffSlotsNPC
        let (start, end) = if npc {
            (0, NpcSlots::of(&self.rules).buff)
        } else if spell.short_buff {
            (LONG_SLOTS, LONG_SLOTS + SHORT_SLOTS)
        } else {
            (0, current_buff_slots(&mob))
        };
        let always_stack = always_stack_spells(&self.rules);
        let res_rules: Vec<i32> = self
            .entity
            .mob_ref(id)?
            .buffs
            .slots
            .iter()
            .map(|b| {
                b.as_ref()
                    .map_or(0, |b| self.res_block_rule(b.row.spell_id))
            })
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
                res_rules.get(i).copied().unwrap_or(0),
                &mut rng,
            ) {
                Stack::Coexist => {}
                Stack::Reject => {
                    blocked = Some(old.row.spell_id);
                    break;
                }
                Stack::Replace => replace.push(i),
            }
        }
        if let Some(blocking) = blocked {
            // SCREECH_BUFF_BLOCK: the Screech 1 buff of the target says it protected it
            if mob.spellbonuses.more.screech == 1
                && spell
                    .formula
                    .effect_id
                    .iter()
                    .zip(&spell.formula.base_value)
                    .any(|(&e, &b)| e == 123 && b == -1)
                && let Some(c) = self.entity.clients.get_mut(&id)
            {
                c.message_string_args(289, 12448, &[spell.name.as_bytes()]);
            }
            // Client:UseLiveBlockedMessage: the caster (not a bard) is told what blocked the buff
            if self.rules.b("Client:UseLiveBlockedMessage") {
                let blocker = self.spells.get(blocking).map(|b| b.name.clone());
                let target_name = self.entity.mob_ref(id).map(|m| {
                    String::from_utf8_lossy(&m.name)
                        .trim_end_matches(' ')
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
            self.quest_spell_blocked(id, buff.caster, blocking, spell.id);
            return None;
        }
        let slot = replace
            .iter()
            .copied()
            .find(|i| (start..end).contains(i))
            .or_else(|| (start..end).find(|&i| buffs.slots[i].is_none()));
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
        for i in replace {
            self.fade_spell_buff(id, i);
        }
        // Mob::AddBuff: an Aegolism line buff takes off the symbol and AC buffs it replaces
        if spell.is_aegolism() {
            let strip: Vec<usize> = self.entity.mob_ref(id).map_or(vec![], |m| {
                m.buffs
                    .slots
                    .iter()
                    .enumerate()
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
        self.queue_buff_packet(id, slot, &buff, false);
        self.recalculate_buffs(id);
        // Mob::SpellEffect (UF and later): the whole buff list goes to the client, which is what
        // puts the icon in the buff or song window (OP_Buff only updates a known buff)
        self.send_buffs_to_own_client(id);
        Some(slot)
    }

    pub(crate) fn fade_spell_buff(&mut self, id: u16, slot: usize) {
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
        self.recalculate_buffs(id);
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
        if self
            .spells
            .get(buff.row.spell_id)
            .is_some_and(|s| s.formula.effect_id.iter().any(|&e| matches!(e, 20 | 23)))
        {
            self.fear_faded(id);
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
    fn queue_buff_packet(&mut self, id: u16, slot: usize, buff: &Buff, fade: bool) {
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
            packet.buff.duration = buff.row.ticsremaining;
            packet.buff.level = buff.row.caster_level;
            packet.buff.bard_modifier = buff.row.instrument_mod as u8;
            packet.buff.counters = buff.row.counters;
            packet.buff.player_id = u32::from(buff.caster);
        }
        c.queue(OP_Buff, pod::bytes(&packet).to_vec());
        if fade {
            packet.buff.spellid = u32::MAX;
            c.queue(OP_Buff, pod::bytes(&packet).to_vec());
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
        result.formula.effect_id = [254; 12];
        result.formula.effect_id[0] = effect;
        result.formula.base_value[0] = strength;
        result.formula.formula[0] = 100;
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
        assert_eq!(decide(&mob), Stack::Reject);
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
}
