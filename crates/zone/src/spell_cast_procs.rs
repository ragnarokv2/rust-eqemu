//! What a finished cast sets off (`Mob::CastedSpellFinished`, once `SpellFinished` is done): the
//! sympathetic procs of focus effects (SympatheticProc 383, `TrySympatheticProc`), a second cast
//! (FcTwincast 399, `TryTwincast`) and the spells of the trigger-on-cast focus (TriggerOnCast 339,
//! `TryTriggerOnCastFocusEffect`). All of them are cast as an item's click is: no mana, no cast
//! time.
//!
//! As upstream, the mob these land on is the caster's current target, not the target the cast was
//! begun on.
//!
//! Not ported: a sympathetic proc from an AA rank (upstream reads the proc spell where it wants
//! the focus, so it never fires; no live AA has one), bots and mercs. The hits a focus buff counts
//! (`CheckNumHitsRemaining(NumHit::MatchingSpells)`) are counted for these three and not for the
//! other kinds of focus (damage, heal, haste ...).

use crate::Server;
use crate::spell_data::SpellData;
use crate::spell_mods::{FocusKind, spell_effs};

pub(crate) const SE_SYMPATHETIC_PROC: i32 = 383;
const SE_FC_TWINCAST: i32 = 399;
/// "Number of sympathetic procs a client can have (This is arbitrary)"
const MAX_SYMPATHETIC_PROCS: usize = 10;
/// `NumHit::MatchingSpells`
const NUMHIT_MATCHING_SPELLS: i32 = 7;
const CHAT_SPELLS: u32 = 264;

/// `Mob::GetSympatheticProcChances`: the chance (0 to 1) that a focus of proc rate `rate` (and an
/// item of proc rate `item_proc_rate`) procs on a cast of `spell`; longer casts proc more often.
fn sympathetic_proc_chance(
    spell: &SpellData,
    rate: i32,
    item_proc_rate: i32,
    per_minute: f32,
) -> f32 {
    let f = &spell.formula;
    let total = if f.recast_time >= f.recovery_time {
        f.recast_time.wrapping_add(f.cast_time)
    } else {
        f.recovery_time.wrapping_add(f.cast_time)
    } as i32;
    let cast_time_mod = if total > 0 && total <= 2500 {
        0.25
    } else if total > 2500 && total < 7000 {
        0.167 * ((total as f32 - 1000.0) / 1000.0)
    } else {
        total as f32 / 7000.0
    };
    // "int16 ProcRateMod"
    let rate = f32::from((rate as i16).wrapping_sub(100));
    (per_minute / 100.0)
        * ((100.0 + rate) / 10.0)
        * cast_time_mod
        * ((100.0 + item_proc_rate as f32) / 100.0)
}

/// `GetSympatheticSpellProcRate` and `GetSympatheticSpellProcID`: the base and the limit of the
/// focus spell's first SympatheticProc effect (0 without one).
fn sympathetic_effect(focus: &SpellData) -> (i32, i32) {
    let f = &focus.formula;
    f.effect_id
        .iter()
        .position(|&e| e == SE_SYMPATHETIC_PROC)
        .map_or((0, 0), |i| (f.base_value[i], focus.limit_value[i]))
}

/// `IsTargetRequiredForSpell`: not the spells around the caster, on the caster, on a ring or in a
/// beam.
fn target_required(s: &SpellData) -> bool {
    !matches!(s.formula.target_type, 2 | 4 | 6 | 44 | 45)
}

impl Server {
    /// The caster's current target, when it is still there.
    fn proc_target(&self, caster: u16) -> Option<u16> {
        self.mob_target(caster)
            .filter(|&t| self.entity.mob_ref(t).is_some())
    }

    /// `Mob::CastedSpellFinished` after the spell has landed: the sympathetic proc (clients), the
    /// twincast and the spells that the cast triggers.
    pub(crate) async fn cast_finished_procs(&mut self, caster: u16, spell: &SpellData) {
        if self.entity.clients.contains_key(&caster) {
            self.try_sympathetic_proc(caster, spell).await;
        }
        self.try_twincast(caster, spell).await;
        self.try_trigger_on_cast(caster, spell).await;
    }

    /// `Mob::GetSympatheticFocusEffect`: every focus of the worn items and the buffs that allows
    /// the spell rolls its chance; one of those that passed is picked.
    fn sympathetic_focus(&mut self, caster: u16, spell: &SpellData) -> Option<u16> {
        if crate::bard::is_bard_song(spell) {
            return None;
        }
        let src = self.focus_sources(caster, spell)?;
        let per_minute = self.rules.r("Spells:AvgSpellProcsPerMinute");
        // (focus spell, the item's proc rate; None = a buff)
        let foci = src
            .items
            .iter()
            .map(|&(focus, _, rate)| (focus, Some(rate)))
            .chain(src.buffs.iter().map(|&(_, focus)| (focus, None)));
        let mut passed: Vec<u16> = vec![];
        for (focus, item_rate) in foci {
            if passed.len() > MAX_SYMPATHETIC_PROCS {
                break;
            }
            let Some(fs) = self.spells.get(focus).cloned() else {
                continue;
            };
            let kind = FocusKind::SympatheticProc;
            if self.calc_focus(kind, &spell_effs(&fs), spell, &src.who, false, false) == 0 {
                continue;
            }
            let chance = match item_rate {
                // an item: the base of the focus spell's first effect, and the item's proc rate
                Some(rate) => {
                    sympathetic_proc_chance(spell, fs.formula.base_value[0], rate, per_minute)
                }
                None => sympathetic_proc_chance(spell, sympathetic_effect(&fs).0, 0, per_minute),
            };
            // `zone->random.Roll(double)`
            if self.roll_real(0.0, 1.0) <= f64::from(chance) {
                passed.push(focus);
            }
        }
        if passed.is_empty() {
            return None;
        }
        let last = passed.len() as i32 - 1;
        let pick = self
            .zone
            .as_mut()
            .map_or(0, |z| z.spawns.random.int(0, last));
        passed.get(pick.clamp(0, last) as usize).copied()
    }

    /// `Mob::TrySympatheticProc`: a beneficial proc of a beneficial spell and a detrimental proc of
    /// a detrimental one land on the target, the others on the caster (a cursed item).
    async fn try_sympathetic_proc(&mut self, caster: u16, spell: &SpellData) {
        let Some(target) = self.proc_target(caster) else {
            return;
        };
        let Some(focus) = self.sympathetic_focus(caster, spell) else {
            return;
        };
        let Some(fs) = self.spells.get(focus).cloned() else {
            return;
        };
        let proc = sympathetic_effect(&fs).1;
        let Some(ps) = self.spell_entry(proc) else {
            return;
        };
        let on = if spell.is_beneficial() == ps.is_beneficial() {
            target
        } else {
            caster
        };
        self.cast_triggered(caster, on, proc).await;
        self.check_numhits_spell(caster, NUMHIT_MATCHING_SPELLS, focus);
    }

    /// `Mob::TryTwincast`: a client's twincast focus (items, buffs and AA ranks) is the chance of a
    /// second cast; for an NPC each of its twincast buffs rolls.
    async fn try_twincast(&mut self, caster: u16, spell: &SpellData) {
        // SpellFinished(spell, target): without a target, only a spell that needs none
        let target = match self.proc_target(caster) {
            Some(t) => t,
            None if !target_required(spell) => caster,
            None => return,
        };
        if self.entity.clients.contains_key(&caster) {
            let focus = self.focus_effect(caster, FocusKind::Twincast, spell);
            if focus > 0 && self.roll(focus) {
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message(CHAT_SPELLS, &format!("You twincast {}!", spell.name));
                }
                self.cast_triggered(caster, target, i32::from(spell.id))
                    .await;
            }
            return;
        }
        let Some(src) = self.focus_sources(caster, spell) else {
            return;
        };
        for &(_, focus) in &src.buffs {
            let Some(fs) = self.spells.get(focus).cloned() else {
                continue;
            };
            if !fs.formula.effect_id.contains(&SE_FC_TWINCAST) {
                continue;
            }
            let kind = FocusKind::Twincast;
            let chance = self.calc_focus(kind, &spell_effs(&fs), spell, &src.who, false, false);
            if chance > 0 && self.roll(chance) {
                self.cast_triggered(caster, target, i32::from(spell.id))
                    .await;
            }
        }
    }

    /// `Mob::TryTriggerOnCastFocusEffect`: every trigger-on-cast focus of the worn items, the buffs
    /// and the AA ranks that allows the spell rolls its chance and casts its spell.
    async fn try_trigger_on_cast(&mut self, caster: u16, spell: &SpellData) {
        if crate::bard::is_bard_song(spell) {
            return;
        }
        let Some(src) = self.focus_sources(caster, spell) else {
            return;
        };
        let kind = FocusKind::TriggerOnCast;
        for &(focus, _, _) in &src.items {
            let Some(fs) = self.spells.get(focus).cloned() else {
                continue;
            };
            let proc = self.calc_focus(kind, &spell_effs(&fs), spell, &src.who, false, false);
            if proc != 0 {
                self.trigger_on_cast_proc(caster, i32::from(focus), spell, proc)
                    .await;
            }
        }
        for &(slot, focus) in &src.buffs {
            let Some(fs) = self.spells.get(focus).cloned() else {
                continue;
            };
            let proc = self.calc_focus(kind, &spell_effs(&fs), spell, &src.who, false, false);
            if proc != 0 {
                self.trigger_on_cast_proc(caster, i32::from(focus), spell, proc)
                    .await;
                // the buff counts a hit, if the cast left it where it was
                let still = self
                    .entity
                    .mob_ref(caster)
                    .and_then(|m| m.buffs.slots.get(slot)?.as_ref())
                    .is_some_and(|b| b.row.spell_id == focus);
                if still {
                    self.focus_buff_hit(caster, slot);
                }
            }
        }
        // "Only use one of this focus per AA effect."
        for effs in &src.aa {
            let proc = self.calc_focus(kind, effs, spell, &src.who, false, true);
            if proc != 0 {
                self.trigger_on_cast_proc(caster, 0, spell, proc).await;
            }
        }
    }

    /// `Mob::TryTriggerOnCastProc`: the spell `proc` on the caster's target, or on the caster when
    /// it needs no target ("allows proc to still occur even if target potentially dead"); never
    /// for a cast of the focus or of the proc itself.
    async fn trigger_on_cast_proc(
        &mut self,
        caster: u16,
        focus: i32,
        spell: &SpellData,
        proc: i32,
    ) {
        let Some(ps) = self.spell_entry(proc) else {
            return;
        };
        if i32::from(spell.id) == focus || i32::from(spell.id) == proc {
            return;
        }
        if let Some(target) = self.proc_target(caster) {
            self.cast_triggered(caster, target, proc).await;
        } else if !target_required(&ps) {
            self.cast_triggered(caster, caster, proc).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::{ItemInstance, Serials};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    /// a made-up spell with no resist check: (effect, base value, limit value) of each effect; a
    /// buff of `duration` tics, or instant at 0
    fn spell(id: u16, effects: &[(i32, i32, i32)], detrimental: bool, duration: u32) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.name = format!("Spell {id}");
        s.formula.effect_id = [254; 12];
        for (i, &(effect, value, limit)) in effects.iter().enumerate() {
            s.formula.effect_id[i] = effect;
            s.formula.formula[i] = 100;
            s.formula.base_value[i] = value;
            s.limit_value[i] = limit;
        }
        s.formula.buff_duration_formula = if duration > 0 { 3 } else { 0 };
        s.formula.buff_duration = duration;
        s.formula.detrimental = detrimental;
        s.formula.good_effect = if detrimental { 0 } else { 1 };
        s.formula.resist_type = 0;
        s.formula.target_type = 5;
        s.formula.cast_time = 2000;
        s.formula.recast_time = 0;
        s.formula.recovery_time = 0;
        // every class but the bard at level 10
        s.formula.classes = [10; 16];
        s.formula.classes[7] = 255;
        s.range = 200.0;
        s
    }

    /// a druid of 1000 hit points that targets an NPC of 3000 next to it
    fn fixture() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut zone = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        zone.can_combat = true;
        zone.spawns.random = Box::new(crate::random::Scripted::new(&[]));
        s.zone = Some(zone);
        s.rules.set("Spells:BaseCritChance", "0");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 6;
        c.level = 50;
        c.pp.race = 1;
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
        s.entity.clients.get_mut(&me).unwrap().combat.target = Some(foe);
        // nukes of 10, 20 and 40, a heal of 5, and a nuke of 20 around the caster
        for (id, damage) in [(701, -10), (702, -20), (703, -40)] {
            s.spells
                .insert_for_test(spell(id, &[(0, damage, 0)], true, 0));
        }
        s.spells.insert_for_test(spell(704, &[(0, 5, 0)], false, 0));
        let mut around = spell(705, &[(0, -20, 0)], true, 0);
        around.formula.target_type = 4;
        around.aoe_range = 50.0;
        s.spells.insert_for_test(around);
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

    /// the procs of a finished cast of `spell` by `caster`
    async fn finish(s: &mut Server, caster: u16, spell: u16) {
        let spell = s.spells.get(spell).unwrap().clone();
        s.cast_finished_procs(caster, &spell).await;
    }

    fn wear(s: &mut Server, client: u16, slot: i16, focus: i32, proc_rate: i32) {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9000 + slot as u32;
        d.Slots = 0x7f_ffff;
        d.Focus.Effect = focus;
        d.ProcRate = proc_rate as _;
        let inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(slot, inst);
    }

    fn hp(s: &Server, id: u16) -> i64 {
        s.mob_hp(id).unwrap().0
    }

    fn has_buff(s: &Server, id: u16, spell: u16) -> bool {
        s.entity
            .mob_ref(id)
            .unwrap()
            .buffs
            .slots
            .iter()
            .flatten()
            .any(|b| b.row.spell_id == spell)
    }

    #[test]
    fn a_longer_cast_procs_more_often() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let mut s = spell(1, &[(0, -1, 0)], true, 0);
        // 2 seconds: a quarter; a focus of rate 100, 6 procs a minute
        assert!(close(sympathetic_proc_chance(&s, 100, 0, 6.0), 0.15));
        assert!(close(sympathetic_proc_chance(&s, 30, 0, 6.0), 0.045));
        // the item's proc rate is added in percent
        assert!(close(sympathetic_proc_chance(&s, 100, 100, 6.0), 0.30));
        // the longer of recast and recovery counts with the cast time
        s.formula.recast_time = 3000;
        s.formula.recovery_time = 1500;
        assert!(close(
            sympathetic_proc_chance(&s, 100, 0, 6.0),
            0.06 * 10.0 * 0.668
        ));
        s.formula.recast_time = 12000;
        assert!(close(sympathetic_proc_chance(&s, 100, 0, 6.0), 1.2));
        // no time at all: nothing
        s.formula.recast_time = 0;
        s.formula.recovery_time = 0;
        s.formula.cast_time = 0;
        assert!(close(sympathetic_proc_chance(&s, 100, 0, 6.0), 0.0));
        // the first SympatheticProc effect of a focus
        let focus = spell(2, &[(0, 1, 0), (383, 40, 702)], false, 0);
        assert_eq!(sympathetic_effect(&focus), (40, 702));
        assert_eq!(sympathetic_effect(&s), (0, 0));
        // spells that need no target
        assert!(target_required(&s));
        s.formula.target_type = 6;
        assert!(!target_required(&s));
    }

    #[tokio::test]
    async fn a_twincast_focus_casts_the_spell_again() {
        let (mut s, me, foe) = fixture();
        // nothing without a focus
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 3000);
        // a twincast buff that counts two hits
        let mut twin = spell(800, &[(399, 100, 0)], false, 100);
        twin.numhits = 2;
        twin.numhits_type = 7;
        land(&mut s, me, me, twin).await;
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 2990);
        assert!(has_buff(&s, me, 800));
        // a spell that blocks it is not cast again, and uses no hit
        s.spells
            .insert_for_test(spell(706, &[(0, -10, 0), (39, 0, 0)], true, 0));
        finish(&mut s, me, 706).await;
        assert_eq!(hp(&s, foe), 2990);
        // the second twincast uses the buff up
        finish(&mut s, me, 702).await;
        assert_eq!(hp(&s, foe), 2970);
        assert!(!has_buff(&s, me, 800));
        finish(&mut s, me, 702).await;
        assert_eq!(hp(&s, foe), 2970);
        // a chance that fails
        land(&mut s, me, me, spell(801, &[(399, 50, 0)], false, 100)).await;
        script(&mut s, &[99.0]);
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 2970);
        // an NPC with a twincast buff casts twice on its target
        script(&mut s, &[]);
        s.entity.npcs.get_mut(&foe).unwrap().combat.target = Some(me);
        land(&mut s, foe, foe, spell(802, &[(399, 100, 0)], false, 100)).await;
        finish(&mut s, foe, 701).await;
        assert_eq!(hp(&s, me), 990);
        // through the end of a real cast: the spell, and the spell again
        let cast = crate::spells::Cast::npc(s.spells.get(702).unwrap().clone(), me, 1, 0, 0);
        s.entity.npcs.get_mut(&foe).unwrap().mob.casting.active = Some(cast);
        s.npc_finish_cast(foe).await;
        assert_eq!(hp(&s, me), 950);
    }

    #[tokio::test]
    async fn a_trigger_on_cast_focus_casts_its_spell() {
        let (mut s, me, foe) = fixture();
        // a worn focus: every cast sets off 702
        s.spells
            .insert_for_test(spell(810, &[(339, 100, 702)], false, 0));
        wear(&mut s, me, 2, 810, 0);
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 2980);
        // not for a cast of the proc itself
        finish(&mut s, me, 702).await;
        assert_eq!(hp(&s, foe), 2980);
        // a buff with half a chance, counting one hit: a miss leaves it, a hit uses it up
        let mut half = spell(811, &[(339, 50, 703)], false, 100);
        half.numhits = 1;
        half.numhits_type = 7;
        land(&mut s, me, me, half).await;
        // (the item's roll comes first)
        script(&mut s, &[0.0, 99.0]);
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 2960);
        assert!(has_buff(&s, me, 811));
        script(&mut s, &[0.0, 0.0]);
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 2960 - 20 - 40);
        assert!(!has_buff(&s, me, 811));
        // without a target, only a proc that needs none: the item's 702 does, 705 does not
        s.entity.clients.get_mut(&me).unwrap().combat.target = None;
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 2900);
        s.spells
            .insert_for_test(spell(810, &[(339, 100, 705)], false, 0));
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 2880);
        // a bard song triggers nothing
        let mut song = spell(707, &[(0, -1, 0)], true, 0);
        song.formula.classes[7] = 10;
        s.spells.insert_for_test(song);
        finish(&mut s, me, 707).await;
        assert_eq!(hp(&s, foe), 2880);
    }

    #[tokio::test]
    async fn a_sympathetic_proc_lands_on_the_target_or_the_caster() {
        let (mut s, me, foe) = fixture();
        // a worn focus that procs the nuke 702: 15 percent on a 2 second cast
        s.spells
            .insert_for_test(spell(820, &[(383, 100, 702)], false, 0));
        wear(&mut s, me, 2, 820, 0);
        // a draw over the chance: nothing
        script(&mut s, &[0.5]);
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 3000);
        // a detrimental proc of a detrimental cast: on the target
        script(&mut s, &[0.1, 0.0]);
        finish(&mut s, me, 701).await;
        assert_eq!((hp(&s, foe), hp(&s, me)), (2980, 1000));
        // of a beneficial cast: on the caster
        script(&mut s, &[0.1, 0.0]);
        finish(&mut s, me, 704).await;
        assert_eq!((hp(&s, foe), hp(&s, me)), (2980, 980));
        // an item with a proc rate of 300: 60 percent
        wear(&mut s, me, 2, 820, 300);
        script(&mut s, &[0.5, 0.0]);
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 2960);
        // nothing without a target
        s.entity.clients.get_mut(&me).unwrap().combat.target = None;
        script(&mut s, &[0.1, 0.0]);
        finish(&mut s, me, 701).await;
        assert_eq!(hp(&s, foe), 2960);
    }
}
