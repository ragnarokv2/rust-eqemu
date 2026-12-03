//! Spells that cast other spells:
//!
//! * as they land (`Mob::SpellEffect`): ApplyEffect 374, SpellTrigger 340 and
//!   Chance_Best_in_Spell_Grp 469 (`Mob::TrySpellTrigger`), Trigger_Best_in_Spell_Grp 470,
//!   Trigger_Spell_Non_Item 475;
//! * as their buff fades (`Mob::BuffFadeBySlot`, `Mob::TryFadeEffect`, `Mob::CastOnNumHitFade`):
//!   CastOnFadeEffect 289, CastOnFadeEffectAlways 373 and CastOnFadeEffectNPC 377 when the buff runs
//!   out, CastOnFadeEffectAlways and CastOnRuneFadeEffect 333 when a rune is used up or the counted
//!   hits are, CastonNumHitFade 406 when the counted hits are;
//! * on a kill (`Mob::TrySpellOnKill`): ProcOnSpellKillShot 365 of the spell that killed, and
//!   ProcOnKillShot 360 of the killer's AA ranks, worn items and buffs.
//!
//! A fade found in the middle of a hit (a rune, a hit counter) is queued in `Server::fade_casts`
//! and cast when the hit's damage has been worked out, or with the next buff pass.
//!
//! Not ported: `TryTriggerOnCastRequirement` (TriggerOnReqTarget 442, TriggerOnReqCaster 443; it
//! needs `PassCastRestriction`). What a finished cast triggers is in spell_cast_procs.rs.

use std::sync::Arc;

use crate::Server;
use crate::spell_data::SpellData;

const SE_CAST_ON_FADE_EFFECT: i32 = 289;
const SE_CAST_ON_RUNE_FADE_EFFECT: i32 = 333;
const SE_SPELL_TRIGGER: i32 = 340;
pub(crate) const SE_PROC_ON_KILL_SHOT: i32 = 360;
const SE_PROC_ON_SPELL_KILL_SHOT: i32 = 365;
const SE_CAST_ON_FADE_EFFECT_ALWAYS: i32 = 373;
const SE_APPLY_EFFECT: i32 = 374;
const SE_CAST_ON_FADE_EFFECT_NPC: i32 = 377;
const SE_CAST_ON_NUM_HIT_FADE: i32 = 406;
const SE_CHANCE_BEST_IN_SPELL_GRP: i32 = 469;
const SE_TRIGGER_BEST_IN_SPELL_GRP: i32 = 470;
const SE_TRIGGER_SPELL_NON_ITEM: i32 = 475;

/// MAX_SPELL_TRIGGER: the spells on a kill of each source
const MAX_SPELL_TRIGGER: usize = 12;
/// A spell that triggers a spell that triggers ... : the upstream recursion has no end with such
/// data; here it stops this deep.
const MAX_TRIGGER_CHAIN: usize = 16;

pub(crate) fn is_trigger_effect(effect: i32) -> bool {
    matches!(
        effect,
        SE_SPELL_TRIGGER
            | SE_APPLY_EFFECT
            | SE_CHANCE_BEST_IN_SPELL_GRP
            | SE_TRIGGER_BEST_IN_SPELL_GRP
            | SE_TRIGGER_SPELL_NON_ITEM
    )
}

fn is_group_trigger(effect: i32) -> bool {
    matches!(effect, SE_SPELL_TRIGGER | SE_CHANCE_BEST_IN_SPELL_GRP)
}

/// `Mob::TrySpellTrigger`: when the chances of the spell's 340 and 469 effects add up to 100, one
/// roll picks one of them; else each effect rolls its own chance.
fn shares_one_roll(s: &SpellData) -> bool {
    let f = &s.formula;
    let total: i32 = f
        .effect_id
        .iter()
        .zip(&f.base_value)
        .filter(|&(&e, _)| is_group_trigger(e))
        .map(|(_, &chance)| chance)
        .sum();
    total == 100
}

/// The effect slot a shared roll of 1 to 100 picks: the chances are stacked in slot order.
fn shared_roll_slot(s: &SpellData, rolled: i32) -> Option<usize> {
    let f = &s.formula;
    let mut cumulative = 0;
    for e in (0..f.effect_id.len()).filter(|&e| is_group_trigger(f.effect_id[e])) {
        cumulative += f.base_value[e];
        // "chance_array[i] != 0": an effect that leaves the sum at 0 is never picked
        if cumulative != 0 && rolled <= cumulative {
            return Some(e);
        }
    }
    None
}

/// The spells a buff of `s` casts when it runs out: CastOnFadeEffect, -Always and -NPC.
fn expiry_spells(s: &SpellData) -> Vec<i32> {
    let f = &s.formula;
    f.effect_id
        .iter()
        .zip(&f.base_value)
        .filter(|&(&e, _)| {
            matches!(
                e,
                SE_CAST_ON_FADE_EFFECT | SE_CAST_ON_FADE_EFFECT_ALWAYS | SE_CAST_ON_FADE_EFFECT_NPC
            )
        })
        .map(|(_, &spell)| spell)
        .collect()
}

/// The spells a buff of `s` casts when a rune or its counted hits (`numhits`) are used up:
/// `CastOnNumHitFade`'s for the hits, then `TryFadeEffect`'s first one.
fn depletion_spells(s: &SpellData, numhits: bool) -> Vec<i32> {
    let f = &s.formula;
    let effects = || f.effect_id.iter().zip(&f.base_value);
    let mut out: Vec<i32> = vec![];
    if numhits {
        out.extend(
            effects()
                .filter(|&(&e, _)| e == SE_CAST_ON_NUM_HIT_FADE)
                .map(|(_, &spell)| spell),
        );
    }
    // TryFadeEffect: the first of them ends the look, whether its spell is one or not
    out.extend(
        effects()
            .find(|&(&e, _)| {
                matches!(
                    e,
                    SE_CAST_ON_FADE_EFFECT_ALWAYS | SE_CAST_ON_RUNE_FADE_EFFECT
                )
            })
            .map(|(_, &spell)| spell),
    );
    out
}

/// `aabonuses.SpellOnKill` from the ranks' ProcOnKillShot effects (chance = base, spell = limit):
/// a spell seen again keeps its best chance; the level the kill must have is the killer's less 15.
fn aa_spells_on_kill(effects: &[(i32, i32)], level: u8) -> Vec<(i32, i32, i32)> {
    let min_level = if level > 15 { i32::from(level) - 15 } else { 0 };
    let mut out: Vec<(i32, i32, i32)> = vec![];
    for &(chance, spell) in effects {
        if spell == 0 {
            continue;
        }
        // the slot of the same spell with a smaller chance, or the first free one
        if let Some(o) = out.iter_mut().find(|o| o.0 == spell && o.1 < chance) {
            o.1 = chance;
        } else if out.len() < MAX_SPELL_TRIGGER {
            out.push((spell, chance, min_level));
        }
    }
    out
}

impl Server {
    pub(crate) fn spell_entry(&self, spell: i32) -> Option<Arc<SpellData>> {
        u16::try_from(spell)
            .ok()
            .filter(|&s| s != 0)
            .and_then(|s| self.spells.get(s).cloned())
    }

    /// `SpellFinished(spell, target, CastingSlot::Item, 0, -1, resist_difficulty)` of a triggered
    /// spell. A spell triggered while another triggered spell is landing waits for that one to be
    /// done (upstream casts it in the middle), so a chain of triggers does not grow the stack; a
    /// chain ends after `MAX_TRIGGER_CHAIN` spells.
    pub(crate) async fn cast_triggered(&mut self, caster: u16, target: u16, spell: i32) {
        if self.spell_entry(spell).is_none() {
            return;
        }
        if self.triggering {
            self.trigger_queue.push((caster, target, spell));
            return;
        }
        self.triggering = true;
        let mut next = Some((caster, target, spell));
        let mut casts = 0;
        while let Some((caster, target, spell)) = next {
            if let Some(entry) = self.spell_entry(spell) {
                Box::pin(self.spell_finished(caster, target, &entry)).await;
            }
            casts += 1;
            if casts >= MAX_TRIGGER_CHAIN {
                self.trigger_queue.clear();
            }
            next = (!self.trigger_queue.is_empty()).then(|| self.trigger_queue.remove(0));
        }
        self.triggering = false;
    }

    /// `Client::GetHighestScribedSpellinSpellGroup`: the scribed spell of the group with the
    /// highest rank.
    fn highest_scribed_in_spell_group(&self, id: u16, group: i32) -> Option<i32> {
        let c = self.entity.clients.get(&id)?;
        let book = c.pp.spell_book;
        let mut best: Option<(i32, i32)> = None;
        for spell in book {
            let Some(s) = u16::try_from(spell).ok().and_then(|s| self.spells.get(s)) else {
                continue;
            };
            if s.spell_group == group && best.map_or(0, |b| b.0) < s.rank {
                best = Some((s.rank, i32::from(s.id)));
            }
        }
        best.map(|b| b.1)
    }

    /// One of the landing effects above, for effect `i` of a spell landing on `target`.
    /// `complete` is SpellEffect's `spell_trigger_cast_complete`: one of the spell's 340 / 469
    /// effects has cast already.
    pub(crate) async fn trigger_effect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
        i: usize,
        complete: &mut bool,
    ) {
        if self.entity.mob_ref(caster).is_none() {
            return;
        }
        let f = &entry.formula;
        let (base, limit) = (f.base_value[i], entry.limit_value[i]);
        match f.effect_id[i] {
            SE_APPLY_EFFECT => {
                if self.spell_entry(limit).is_some() && self.roll(base) {
                    self.cast_triggered(caster, target, limit).await;
                }
            }
            SE_SPELL_TRIGGER | SE_CHANCE_BEST_IN_SPELL_GRP => {
                if *complete {
                    return;
                }
                let slot = if shares_one_roll(entry) {
                    let rolled = self
                        .zone
                        .as_mut()
                        .map_or(1, |z| z.spawns.random.int(1, 100));
                    shared_roll_slot(entry, rolled)
                } else {
                    self.roll(base).then_some(i)
                };
                let Some(slot) = slot else {
                    return;
                };
                let picked = entry.limit_value[slot];
                if f.effect_id[slot] == SE_SPELL_TRIGGER {
                    if self.spell_entry(picked).is_some() {
                        self.cast_triggered(caster, target, picked).await;
                        *complete = true;
                    }
                } else if self.entity.clients.contains_key(&caster) {
                    // "Do nothing if you don't have the any spell in spell group scribed."
                    if let Some(best) = self.highest_scribed_in_spell_group(caster, picked) {
                        self.cast_triggered(caster, target, best).await;
                    }
                    *complete = true;
                }
            }
            SE_TRIGGER_BEST_IN_SPELL_GRP => {
                if self.entity.clients.contains_key(&caster)
                    && self.roll(base)
                    && let Some(best) = self.highest_scribed_in_spell_group(caster, limit)
                {
                    self.cast_triggered(caster, target, best).await;
                }
            }
            SE_TRIGGER_SPELL_NON_ITEM => {
                // "Only trigger if not from item"
                if self.casting_from_item(caster) {
                    return;
                }
                if self.roll(base) && self.spell_entry(limit).is_some() {
                    self.cast_triggered(caster, target, limit).await;
                }
            }
            _ => {}
        }
    }

    /// `BuffFadeBySlot` of a buff that ran out: the buff fades and its spells for that are cast on
    /// the mob.
    pub(crate) async fn expire_spell_buff(&mut self, id: u16, slot: usize) {
        let spells = self
            .entity
            .mob_ref(id)
            .and_then(|m| m.buffs.slots.get(slot)?.as_ref())
            .and_then(|b| self.spells.get(b.row.spell_id))
            .map_or(vec![], |s| expiry_spells(s));
        self.fade_spell_buff(id, slot);
        for spell in spells {
            self.cast_triggered(id, id, spell).await;
        }
    }

    /// A buff whose rune or counted hits (`numhits`) are used up fades; the spells it casts for
    /// that wait in `fade_casts`.
    pub(crate) fn fade_depleted_buff(&mut self, id: u16, slot: usize, numhits: bool) {
        let spells = self
            .entity
            .mob_ref(id)
            .and_then(|m| m.buffs.slots.get(slot)?.as_ref())
            .and_then(|b| self.spells.get(b.row.spell_id))
            .map_or(vec![], |s| depletion_spells(s, numhits));
        self.fade_spell_buff(id, slot);
        self.fade_casts.extend(spells.into_iter().map(|s| (id, s)));
    }

    /// The spells of the buffs that faded in the middle of something are cast on their mobs.
    pub(crate) async fn run_fade_casts(&mut self) {
        while !self.fade_casts.is_empty() {
            let (id, spell) = self.fade_casts.remove(0);
            self.cast_triggered(id, id, spell).await;
        }
    }

    /// `NPC::Death` at the experience award: the killer casts its kill shot spells when it (or its
    /// owner) shares the award: in the raid or group of the credited client `winner`, or that client
    /// itself on a kill that is not gray to it.
    pub(crate) async fn try_spell_on_kill_at_award(
        &mut self,
        killer: u16,
        winner: u16,
        level: u8,
        spell: Option<u16>,
    ) {
        let owner = self.ultimate_owner(killer);
        let name = |id: u16| {
            self.entity
                .clients
                .get(&id)
                .map(|c| String::from_utf8_lossy(&c.name).into_owned())
        };
        let Some(winner_name) = name(winner) else {
            return;
        };
        let winner_level = self.entity.clients[&winner].level;
        let shares = if self.raids.by_member(&winner_name).is_some() {
            [killer, owner]
                .into_iter()
                .filter_map(name)
                .any(|n| self.same_raid(&winner_name, &n))
        } else if self.groups.get_group_by_client_name(&winner_name).is_some() {
            self.in_same_group(winner, killer) || self.in_same_group(winner, owner)
        } else {
            (killer == winner || owner == winner)
                && self
                    .rules
                    .f()
                    .level_con(&self.rules.formula, winner_level, level)
                    != eq_formulas::exp::con::GRAY
        };
        if shares {
            self.try_spell_on_kill(killer, level, spell).await;
        }
    }

    /// `Mob::TrySpellOnKill` of `killer`, for a kill of `level` by `spell`: the kill shot procs of
    /// that spell, then those of the killer's AA ranks, worn items and buffs (chance, spell, and the
    /// least level of the kill).
    pub(crate) async fn try_spell_on_kill(&mut self, killer: u16, level: u8, spell: Option<u16>) {
        if self.spell_mob(killer).is_none() {
            return;
        }
        if let Some(entry) = spell.and_then(|s| self.spells.get(s).cloned()) {
            let f = &entry.formula;
            for (i, &effect) in f.effect_id.iter().enumerate() {
                if effect == SE_PROC_ON_SPELL_KILL_SHOT
                    && self.spell_entry(entry.limit_value[i]).is_some()
                    && f.max_value[i] <= i32::from(level)
                    && self.roll(f.base_value[i])
                {
                    self.cast_triggered(killer, killer, entry.limit_value[i])
                        .await;
                }
            }
        }
        let killer_level = self.entity.mob_ref(killer).map_or(0, |m| m.level);
        let aa = aa_spells_on_kill(
            &self.aa_save_effects(killer, SE_PROC_ON_KILL_SHOT),
            killer_level,
        );
        // ApplySpellsBonuses: limit = spell, value = chance, max = the least level of the kill
        let of = |effects: Vec<crate::spell_saves::SaveEffect>| -> Vec<(i32, i32, i32)> {
            effects
                .iter()
                .filter(|e| e.limit != 0)
                .map(|e| (e.limit, e.value, e.max))
                .take(MAX_SPELL_TRIGGER)
                .collect()
        };
        let item = of(self.worn_save_effects(killer, SE_PROC_ON_KILL_SHOT));
        let buff = of(self.buff_save_effects(killer, SE_PROC_ON_KILL_SHOT));
        if aa.is_empty() && item.is_empty() && buff.is_empty() {
            return;
        }
        for i in 0..MAX_SPELL_TRIGGER {
            for &(spell, chance, min_level) in
                [aa.get(i), item.get(i), buff.get(i)].into_iter().flatten()
            {
                if self.spell_entry(spell).is_some()
                    && i32::from(level) >= min_level
                    && self.roll(chance)
                {
                    self.cast_triggered(killer, killer, spell).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use eq_db_repos::tables::spells_new::SpellsNew;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    /// a made-up spell with no resist check: (effect, base value, limit value, max) of each effect;
    /// a buff of `duration` tics, or instant at 0
    fn spell(
        id: u16,
        effects: &[(i32, i32, i32, i32)],
        detrimental: bool,
        duration: u32,
    ) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.name = format!("Spell {id}");
        s.formula.effect_id = [254; 12];
        for (i, &(effect, value, limit, max)) in effects.iter().enumerate() {
            s.formula.effect_id[i] = effect;
            s.formula.formula[i] = 100;
            s.formula.base_value[i] = value;
            s.formula.max_value[i] = max;
            s.limit_value[i] = limit;
        }
        s.formula.buff_duration_formula = if duration > 0 { 3 } else { 0 };
        s.formula.buff_duration = duration;
        s.formula.detrimental = detrimental;
        s.formula.resist_type = 0;
        s.formula.target_type = 5;
        s.range = 100.0;
        s
    }

    /// a druid of 1000 hit points and an NPC of 3000 next to it; the draws of the zone are `script`
    fn fixture(script: &[f64]) -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut zone = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        zone.can_combat = true;
        zone.spawns.random = Box::new(crate::random::Scripted::new(script));
        s.zone = Some(zone);
        s.rules.set("Spells:BaseCritChance", "0");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 6;
        c.level = 50;
        c.name = b"Aaa".to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.pp.STA = 255;
        c.current_hp = 1000;
        c.max_hp = 1000;
        let me = s.entity.add_client(c);
        let foe = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 30,
                max_hp: 3000,
                current_hp: 3000,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        // the spells the tests trigger: nukes of 10, 20 and 40, and a self heal of 5
        for (id, damage) in [(701, -10), (702, -20), (703, -40)] {
            s.spells
                .insert_for_test(spell(id, &[(0, damage, 0, 0)], true, 0));
        }
        s.spells
            .insert_for_test(spell(704, &[(0, 5, 0, 0)], false, 0));
        (s, me, foe)
    }

    fn script(s: &mut Server, draws: &[f64]) {
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(draws));
    }

    async fn land(s: &mut Server, caster: u16, target: u16, spell: SpellData) {
        let id = spell.id;
        s.spells.insert_for_test(spell);
        let spell = s.spells.get(id).unwrap().clone();
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, &spell).await;
    }

    fn hp(s: &Server, id: u16) -> i64 {
        s.mob_hp(id).unwrap().0
    }

    #[test]
    fn one_roll_picks_among_chances_that_add_up_to_100() {
        let group = spell(
            1,
            &[
                (340, 30, 701, 0),
                (0, -1, 0, 0),
                (469, 20, 9, 0),
                (340, 50, 703, 0),
            ],
            true,
            0,
        );
        assert!(shares_one_roll(&group));
        let pick = |rolled: i32| shared_roll_slot(&group, rolled);
        assert_eq!(pick(1), Some(0));
        assert_eq!(pick(30), Some(0));
        assert_eq!(pick(31), Some(2));
        assert_eq!(pick(50), Some(2));
        assert_eq!(pick(51), Some(3));
        assert_eq!(pick(100), Some(3));
        // chances that do not: each effect rolls its own
        let lone = spell(2, &[(340, 30, 701, 0), (340, 50, 703, 0)], true, 0);
        assert!(!shares_one_roll(&lone));
        // the spells of a fade
        let buff = spell(
            3,
            &[
                (289, 701, 0, 0),
                (333, 702, 0, 0),
                (373, 703, 0, 0),
                (406, 704, 0, 0),
                (377, 705, 0, 0),
            ],
            false,
            10,
        );
        assert_eq!(expiry_spells(&buff), [701, 703, 705]);
        assert_eq!(depletion_spells(&buff, false), [702]);
        assert_eq!(depletion_spells(&buff, true), [704, 702]);
        // an AA's kill shot spells: the best chance of each, from 15 levels under the killer
        assert_eq!(
            aa_spells_on_kill(&[(10, 701), (25, 701), (5, 702), (50, 0)], 50),
            [(701, 25, 35), (702, 5, 35)]
        );
        assert_eq!(aa_spells_on_kill(&[(10, 701)], 10), [(701, 10, 0)]);
    }

    #[tokio::test]
    async fn a_landing_spell_casts_its_triggers() {
        let (mut s, me, foe) = fixture(&[]);
        // ApplyEffect: 100 percent for 701, and a 50 percent one that fails on a roll of 99
        script(&mut s, &[0.0, 99.0]);
        land(
            &mut s,
            me,
            foe,
            spell(710, &[(374, 100, 701, 0), (374, 50, 702, 0)], true, 0),
        )
        .await;
        assert_eq!(hp(&s, foe), 2990);
        // SpellTrigger adding up to 100: a roll of 40 picks the second, and only one is cast
        script(&mut s, &[40.0]);
        land(
            &mut s,
            me,
            foe,
            spell(711, &[(340, 30, 701, 0), (340, 70, 702, 0)], true, 0),
        )
        .await;
        assert_eq!(hp(&s, foe), 2970);
        // not adding up: each rolls (hit, then miss)
        script(&mut s, &[1.0, 0.0, 1.0, 99.0]);
        land(
            &mut s,
            me,
            foe,
            spell(712, &[(340, 30, 701, 0), (340, 30, 703, 0)], true, 0),
        )
        .await;
        assert_eq!(hp(&s, foe), 2960);
        // the best scribed spell of a group: 703 (rank 5) over 702 (rank 1)
        for (id, rank) in [(702u16, 1), (703, 5)] {
            let mut ranked = (**s.spells.get(id).unwrap()).clone();
            ranked.spell_group = 77;
            ranked.rank = rank;
            s.spells.insert_for_test(ranked);
        }
        let c = s.entity.clients.get_mut(&me).unwrap();
        c.pp.spell_book[0] = 702;
        c.pp.spell_book[1] = 703;
        script(&mut s, &[]);
        land(&mut s, me, foe, spell(713, &[(470, 100, 77, 0)], true, 0)).await;
        assert_eq!(hp(&s, foe), 2920);
        land(&mut s, me, foe, spell(714, &[(469, 100, 77, 0)], true, 0)).await;
        assert_eq!(hp(&s, foe), 2880);
        // a group nobody scribed casts nothing
        land(&mut s, me, foe, spell(715, &[(470, 100, 78, 0)], true, 0)).await;
        assert_eq!(hp(&s, foe), 2880);
        // a spell that triggers itself stops
        land(
            &mut s,
            me,
            foe,
            spell(716, &[(374, 100, 716, 0), (0, -1, 0, 0)], true, 0),
        )
        .await;
        assert_eq!(hp(&s, foe), 2880 - 1 - MAX_TRIGGER_CHAIN as i64);
    }

    #[tokio::test]
    async fn a_fading_buff_casts_its_spells() {
        let (mut s, me, foe) = fixture(&[]);
        // a buff on the NPC that hurts it by 10 when it runs out, and by 40 when a rune is used up
        let buff = spell(
            720,
            &[(289, 701, 0, 0), (333, 703, 0, 0), (406, 702, 0, 0)],
            false,
            5,
        );
        land(&mut s, foe, foe, buff.clone()).await;
        let slot = |s: &Server| {
            s.entity.npcs[&foe]
                .buffs
                .slots
                .iter()
                .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 720))
        };
        // dispelled: nothing
        let at = slot(&s).unwrap();
        s.fade_spell_buff(foe, at);
        assert_eq!(hp(&s, foe), 3000);
        // run out: 701
        land(&mut s, foe, foe, buff.clone()).await;
        let at = slot(&s).unwrap();
        s.expire_spell_buff(foe, at).await;
        assert_eq!((hp(&s, foe), slot(&s)), (2990, None));
        // a rune used up: 703, once the queue runs
        land(&mut s, foe, foe, buff.clone()).await;
        let at = slot(&s).unwrap();
        s.fade_depleted_buff(foe, at, false);
        assert_eq!((hp(&s, foe), slot(&s)), (2990, None));
        s.run_fade_casts().await;
        assert_eq!(hp(&s, foe), 2950);
        // the counted hits used up: 702 and 703
        land(&mut s, foe, foe, buff).await;
        let at = slot(&s).unwrap();
        s.fade_depleted_buff(foe, at, true);
        s.run_fade_casts().await;
        assert_eq!(hp(&s, foe), 2890);
        let _ = me;
    }

    #[tokio::test]
    async fn a_kill_casts_the_kill_shot_spells() {
        let (mut s, me, foe) = fixture(&[]);
        s.entity.clients.get_mut(&me).unwrap().current_hp = 500;
        // a buff: on a kill of level 40 or more, the self heal 704; then one that asks for level 20
        land(
            &mut s,
            me,
            me,
            spell(731, &[(360, 100, 704, 40)], false, 100),
        )
        .await;
        s.try_spell_on_kill(me, 30, None).await;
        assert_eq!(hp(&s, me), 500);
        s.fade_buffs_with_effect(me, SE_PROC_ON_KILL_SHOT);
        land(
            &mut s,
            me,
            me,
            spell(730, &[(360, 100, 704, 20)], false, 100),
        )
        .await;
        s.try_spell_on_kill(me, 30, None).await;
        assert_eq!(hp(&s, me), 505);
        // the spell that killed carries one as well
        s.spells
            .insert_for_test(spell(732, &[(0, -1, 0, 0), (365, 100, 704, 0)], true, 0));
        s.try_spell_on_kill(me, 45, Some(732)).await;
        assert_eq!(hp(&s, me), 515);
        // through a real kill: the NPC dies of the spell
        s.fade_buffs_with_effect(me, SE_PROC_ON_KILL_SHOT);
        // (twice: where the experience is given, the kill not being gray, and at the end)
        let c = s.entity.clients.get_mut(&me).unwrap();
        c.level = 30;
        c.current_hp = 100;
        s.entity
            .npcs
            .get_mut(&foe)
            .unwrap()
            .combat
            .hate
            .add(me, 10, 10);
        s.apply_spell_damage(me, foe, 5000, 732, false).await;
        assert!(!s.entity.npcs.contains_key(&foe));
        assert_eq!(hp(&s, me), 110);
    }
}
