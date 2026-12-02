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
const SHORT_SLOTS: usize = 20;

#[derive(Clone)]
pub(crate) struct Buff {
    pub row: CharacterBuffs,
    pub caster: u16,
}

pub struct Buffs {
    pub(crate) slots: Vec<Option<Buff>>,
    pub(crate) stats: StatBonuses,
    /// the melee and hate bonuses `stats` has no field for (melee_bonuses.rs)
    pub(crate) melee: crate::melee_bonuses::MeleeBonuses,
    pub(crate) mana_regen: i64,
    pub(crate) rooted: bool,
    /// a buff mesmerises (`Mob::IsMezzed`)
    pub(crate) mezzed: bool,
    /// a buff frightens (`spellbonuses.IsFeared`)
    pub(crate) feared: bool,
    /// `spellbonuses.DivineAura`, `IsSilenced`, `IsAmnesiad` and `IsBlind` (spell_states.rs)
    pub(crate) divine_aura: bool,
    pub(crate) silenced: bool,
    pub(crate) amnesia: bool,
    pub(crate) blind: bool,
    /// `spellbonuses.AggroRange` / `AssistRange`: the smallest reach a lull or harmony leaves
    pub(crate) aggro_range: Option<f32>,
    pub(crate) assist_range: Option<f32>,
    /// `spellbonuses.invisibility`, `invisibility_verse_undead`, `invisibility_verse_animal` and
    /// `SeeInvis`: the highest level a buff gives (invisibility.rs)
    pub(crate) invisible: u8,
    pub(crate) invisible_undead: u8,
    pub(crate) invisible_animals: u8,
    pub(crate) see_invis: u8,
    pub(crate) speed: i32,
    pub(crate) tick: Timer,
    loaded: bool,
    dirty: bool,
}

impl Default for Buffs {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            stats: StatBonuses::default(),
            melee: Default::default(),
            mana_regen: 0,
            rooted: false,
            mezzed: false,
            feared: false,
            divine_aura: false,
            silenced: false,
            amnesia: false,
            blind: false,
            aggro_range: None,
            assist_range: None,
            invisible: 0,
            invisible_undead: 0,
            invisible_animals: 0,
            see_invis: 0,
            speed: 0,
            tick: Timer::new(6000),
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

pub(crate) fn compare(
    f: &eq_formulas::DynFormulas,
    old: (&SpellData, &Buff),
    new: (&SpellData, &Buff),
    npc: bool,
    mob: &Mob,
    rng: &mut impl EqRandom,
) -> Stack {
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

    let mut result = Stack::Coexist;
    for i in 0..a.effect_id.len() {
        if a.effect_id != b.effect_id {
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
        let offset = i64::from(effect == 11 || effect == 98) * 100;
        if y.saturating_sub(offset).unsigned_abs() < x.saturating_sub(offset).unsigned_abs() {
            return Stack::Reject;
        }
        result = Stack::Replace;
    }
    result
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
        let (start, end) = if npc {
            (
                0,
                self.rules.i("Spells:MaxBuffSlotsNPC").clamp(0, 255) as usize,
            )
        } else if spell.short_buff {
            (LONG_SLOTS, LONG_SLOTS + SHORT_SLOTS)
        } else {
            let current = 15 + usize::from(mob.level > 70) + usize::from(mob.level > 74);
            (0, current)
        };
        let buffs = self.entity.mob_mut(id).map(|m| &mut m.buffs)?;
        if buffs.slots.len() < end {
            buffs.slots.resize_with(end, || None);
        }
        let zone = self.zone.as_mut()?;
        let mut rng = crate::combat::FormulaRandom(zone.spawns.random.as_mut());
        let mut replace = Vec::new();
        for (i, old) in buffs.slots.iter().enumerate() {
            let Some(old) = old else { continue };
            let Some(entry) = self.spells.get(old.row.spell_id) else {
                continue;
            };
            match compare(
                self.rules.f(),
                (entry, old),
                (spell, &buff),
                npc,
                &mob,
                &mut rng,
            ) {
                Stack::Coexist => {}
                Stack::Reject => return None,
                Stack::Replace => replace.push(i),
            }
        }
        let slot = replace
            .iter()
            .copied()
            .find(|i| (start..end).contains(i))
            .or_else(|| (start..end).find(|&i| buffs.slots[i].is_none()));
        let slot = slot?;
        for i in replace {
            self.fade_spell_buff(id, i);
        }
        let mut buff = buff;
        buff.row.slot_id = slot as u8;
        let buffs = self.buffs_mut(id).unwrap();
        buffs.slots[slot] = Some(buff.clone());
        buffs.dirty = true;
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
        // BuffFadeBySlot -> SE_SummonHorse: the rider dismounts
        if self
            .spells
            .get(buff.row.spell_id)
            .is_some_and(|s| s.formula.effect_id.contains(&crate::horse::SE_SUMMON_HORSE))
        {
            self.set_horse_id(id, 0);
        }
        // BuffFadeBySlot -> SE_Charm: the pet is an NPC again
        if self
            .spells
            .get(buff.row.spell_id)
            .is_some_and(|s| crate::charm::is_charm_spell(s))
        {
            self.charm_faded(id);
        }
        // BuffFadeBySlot -> SE_Mez and SE_Fear: unfrozen, no longer running
        if let Some(s) = self.spells.get(buff.row.spell_id).cloned() {
            self.crowd_control_faded(id, &s);
            // BuffFadeBySlot -> SE_Levitate
            self.state_effects_faded(id, &s);
        }
        // Mob::BuffFadeBySlot ends with MakeBuffsPacket(false) for the client itself
        self.send_buffs_to_own_client(id);
    }

    pub(crate) fn send_buffs_to_own_client(&mut self, id: u16) {
        if self.entity.clients.contains_key(&id) {
            self.send_buffs_packet(id);
        }
    }

    /// Mob::BuffModifyDurationBySpellID: every buff of `spell` on `id` has `tics` left; its client
    /// is told (SendBuffDurationPacket).
    pub(crate) fn set_buff_duration(&mut self, id: u16, spell: u16, tics: i32) {
        let Some(buffs) = self.buffs_mut(id) else {
            return;
        };
        let mut changed = Vec::new();
        for (slot, b) in buffs.slots.iter_mut().enumerate() {
            if let Some(b) = b.as_mut().filter(|b| b.row.spell_id == spell) {
                b.row.ticsremaining = tics;
                changed.push((slot, b.clone()));
            }
        }
        for (slot, buff) in changed {
            self.queue_buff_packet(id, slot, &buff, false);
        }
    }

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
