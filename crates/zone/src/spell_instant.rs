//! Spell effects that act once, when the spell lands (spell_effects.cpp `Mob::SpellEffect`): the
//! percent and complete heals, endurance, the cures (poison, disease, curse and corruption
//! counters), the hate effects, the cast interrupt and the spell taunt. The lifetap heal of
//! `Mob::CommonDamage` and the mana tap live here as well.
//!
//! Not ported: `TryTriggerOnCastRequirement`, the packets a nearby player sees when an NPC's cast
//! is interrupted this way.

use eq_formulas::{Mob, mob::class};

use crate::Server;
use crate::spell_data::SpellData;

const SE_DISEASE_COUNTER: i32 = 35;
const SE_POISON_COUNTER: i32 = 36;
const SE_COMPLETE_HEAL: i32 = 101;
const SE_CURSE_COUNTER: i32 = 116;
const SE_PERCENTAL_HEAL: i32 = 147;
const SE_CURRENT_ENDURANCE: i32 = 189;
pub(crate) const SE_HATE: i32 = 192;
const SE_CURRENT_ENDURANCE_ONCE: i32 = 198;
const SE_TAUNT: i32 = 199;
pub(crate) const SE_INTERRUPT_CASTING: i32 = 343;
const SE_CORRUPTION_COUNTER: i32 = 369;
/// CastOnCurer and CastOnCure: a spell of the cured buff lands on who cured it, or on the cured
const SE_CAST_ON_CURER: i32 = 386;
const SE_CAST_ON_CURE: i32 = 387;
const SE_ADD_HATE_PCT: i32 = 455;

/// ST_Tap
const ST_TAP: i32 = 13;
/// Chat::Emote and Chat::Spells
const CHAT_EMOTE: u32 = 263;
const CHAT_SPELLS: u32 = 264;

pub(crate) fn is_instant_effect(effect: i32) -> bool {
    matches!(
        effect,
        SE_DISEASE_COUNTER
            | SE_POISON_COUNTER
            | SE_COMPLETE_HEAL
            | SE_CURSE_COUNTER
            | SE_PERCENTAL_HEAL
            | SE_CURRENT_ENDURANCE
            | SE_HATE
            | SE_CURRENT_ENDURANCE_ONCE
            | SE_TAUNT
            | SE_INTERRUPT_CASTING
            | SE_CORRUPTION_COUNTER
            | SE_ADD_HATE_PCT
    )
}

/// `CalculatePoisonCounters` and its siblings: the positive counters of one kind in the spell.
fn counters_of(s: &SpellData, kind: i32) -> u32 {
    let f = &s.formula;
    f.effect_id
        .iter()
        .zip(&f.base_value)
        .filter(|&(&effect, &base)| effect == kind && base > 0)
        .map(|(_, &base)| base as u32)
        .sum()
}

/// `CalculateCounters`: what a buff of the spell starts with (the first kind that has any).
pub(crate) fn calculate_counters(s: &SpellData) -> u32 {
    [
        SE_POISON_COUNTER,
        SE_DISEASE_COUNTER,
        SE_CURSE_COUNTER,
        SE_CORRUPTION_COUNTER,
    ]
    .into_iter()
    .map(|kind| counters_of(s, kind))
    .find(|&c| c != 0)
    .unwrap_or(0)
}

/// `IsManaTapSpell`
pub(crate) fn is_mana_tap_spell(s: &SpellData) -> bool {
    s.formula.target_type == ST_TAP && s.formula.effect_id.contains(&15)
}

/// `Mob::IsPureMeleeClass`
fn is_pure_melee_class(c: u8) -> bool {
    // the last four are the guild masters of the same classes
    matches!(
        c,
        class::WARRIOR | class::MONK | class::ROGUE | class::BERSERKER | 20 | 26 | 28 | 35
    )
}

impl Server {
    /// One instant effect (`i`) of a spell that landed on `target`; `value` is its effect value and
    /// `timed` whether the spell made a buff.
    pub(crate) async fn instant_effect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
        i: usize,
        value: i64,
        timed: bool,
    ) {
        let s = &entry.formula;
        let base = s.base_value[i];
        match s.effect_id[i] {
            SE_PERCENTAL_HEAL => {
                let Some((_, max)) = self.mob_hp(target) else {
                    return;
                };
                // a part of the target's health, no more than the spell's max; a negative one harms
                let cap = i64::from(s.max_value[i]);
                let mut val = max * i64::from(base) / 100;
                if val < 0 {
                    if cap != 0 && -val > cap {
                        val = -cap;
                    }
                    val = self.act_spell_damage(caster, entry, val);
                } else {
                    if cap != 0 && val > cap {
                        val = cap;
                    }
                    val = self.act_spell_healing(caster, entry, val, target);
                }
                Box::pin(self.spell_hit_points(caster, target, val, entry.id, false)).await;
            }
            SE_COMPLETE_HEAL => {
                let val = self.act_spell_healing(caster, entry, 7500 * value, target);
                if val > 0 {
                    Box::pin(self.spell_hit_points(caster, target, val, entry.id, false)).await;
                }
            }
            SE_CURRENT_ENDURANCE | SE_CURRENT_ENDURANCE_ONCE => {
                if let Some(c) = self.entity.clients.get_mut(&target) {
                    let endurance = c.endurance.saturating_add(value);
                    c.set_endurance(endurance);
                }
            }
            kind @ (SE_DISEASE_COUNTER
            | SE_POISON_COUNTER
            | SE_CURSE_COUNTER
            | SE_CORRUPTION_COUNTER) => {
                if value < 0 {
                    let cured = self.cure_counters(caster, target, kind, value.saturating_neg());
                    // Mob::CastOnCurer and Mob::CastOnCure of each buff that was cured
                    for buff in cured {
                        let f = &buff.formula;
                        for (&effect, &spell) in f.effect_id.iter().zip(&f.base_value) {
                            let who = match effect {
                                SE_CAST_ON_CURER => caster,
                                SE_CAST_ON_CURE => target,
                                _ => continue,
                            };
                            let Some(entry) = u16::try_from(spell)
                                .ok()
                                .and_then(|s| self.spells.get(s).cloned())
                            else {
                                continue;
                            };
                            Box::pin(self.spell_finished(who, who, &entry)).await;
                        }
                    }
                }
            }
            SE_HATE => {
                // a buff's hate comes with its ticks
                if !timed {
                    self.hate_effect(caster, target, value);
                }
            }
            SE_ADD_HATE_PCT => {
                if let Some(n) = self.entity.npcs.get_mut(&target) {
                    let hate = n.combat.hate.hate_of(caster) * (100 + i64::from(base)) / 100;
                    n.combat.hate.set_amounts(caster, hate.max(1), 0);
                }
            }
            SE_INTERRUPT_CASTING => {
                if !timed && !entry.uninterruptible {
                    self.interrupt_casting_effect(target, base, false);
                }
            }
            SE_TAUNT
                if self.entity.npcs.contains_key(&target)
                    && self.entity.mob_ref(caster).is_some() =>
            {
                let bonus = i64::from(entry.limit_value[i]);
                self.taunt(caster, target, false, base, true, bonus);
            }
            _ => {}
        }
    }

    /// SE_Hate, as it lands and on each tick of its buff: hate for the caster (none while they
    /// feign), or less hate, never under 1.
    pub(crate) fn hate_effect(&mut self, caster: u16, target: u16, value: i64) {
        if value > 0 {
            if !self.is_feigned(caster) {
                self.spell_hate(caster, target, value, 0);
            }
        } else if let Some(n) = self.entity.npcs.get_mut(&target) {
            let hate = n.combat.hate.hate_of(caster).saturating_add(value).max(1);
            n.combat.hate.set_amounts(caster, hate, 0);
        }
    }

    /// SE_InterruptCasting: a casting target loses its spell on a roll of `chance`. On a tick of the
    /// buff (`tick`) a spell that can be cast sitting is safe.
    pub(crate) fn interrupt_casting_effect(&mut self, target: u16, chance: i32, tick: bool) {
        let Some(cast) = self
            .entity
            .mob_ref(target)
            .and_then(|m| m.casting.active.as_ref())
        else {
            return;
        };
        if tick && cast.spell.cast_not_standing {
            return;
        }
        if !self.roll(chance) {
            return;
        }
        if self.entity.clients.contains_key(&target) {
            self.interrupt_active_spell(target);
        } else {
            self.npc_cast_finished(target, false);
        }
    }

    /// A cure: `cure` counters of `kind` are taken from the target's buffs in slot order. A buff
    /// with no more counters than the cure has left fades (and the caster is told), a larger one
    /// keeps what remains of its counters and ends the cure. Gives the spells of the buffs a caster
    /// cured.
    fn cure_counters(
        &mut self,
        caster: u16,
        target: u16,
        kind: i32,
        mut cure: i64,
    ) -> Vec<std::sync::Arc<SpellData>> {
        let mut cured = vec![];
        let Some(buffs) = self.entity.mob_ref(target).map(|m| &m.buffs) else {
            return cured;
        };
        let slots: Vec<(usize, u16)> = buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, b)| b.as_ref().map(|b| (slot, b.row.spell_id)))
            .collect();
        for (slot, spell_id) in slots {
            let Some(spell) = self.spells.get(spell_id).cloned() else {
                continue;
            };
            if counters_of(&spell, kind) == 0 {
                continue;
            }
            let Some(buffs) = self.buffs_mut(target) else {
                return cured;
            };
            let Some(b) = buffs.slots.get_mut(slot).and_then(Option::as_mut) else {
                continue;
            };
            let counters = i64::from(b.row.counters);
            if cure >= counters {
                cure -= counters;
                b.row.counters = 0;
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message(
                        CHAT_SPELLS,
                        &format!("You have cured your target of {}!", spell.name),
                    );
                }
                // "if (caster)": a cure whose caster is gone casts nothing
                if self.entity.mob_ref(caster).is_some() {
                    cured.push(spell.clone());
                }
                self.fade_spell_buff(target, slot);
            } else {
                b.row.counters = (counters - cure) as u32;
                buffs.mark_dirty();
                break;
            }
        }
        cured
    }

    /// SE_CurrentMana and SE_CurrentManaOnce where they land. A bard gets no mana from an effect,
    /// good or bad. A mana tap takes from the target and gives the caster as much (a pure melee
    /// target has none to give).
    pub(crate) fn spell_mana_effect(
        &mut self,
        caster: u16,
        target: u16,
        defender: &Mob,
        entry: &SpellData,
        value: i64,
    ) {
        if defender.class == class::BARD {
            return;
        }
        if !is_mana_tap_spell(entry) {
            self.change_spell_mana(target, value);
        } else if !is_pure_melee_class(defender.class) {
            self.change_spell_mana(target, value);
            self.change_spell_mana(caster, value.saturating_abs());
        }
    }

    /// `Mob::CommonDamage`: a lifetap heals the one who cast it by the damage it did
    /// (`Spells:CompoundLifetapHeals`: with the caster's healing focus and criticals), and those
    /// near see the smile.
    pub(crate) fn lifetap_heal(&mut self, attacker: u16, target: u16, spell_id: u16, damage: i64) {
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return;
        };
        if !self.rules.f().is_lifetap_spell(spell_id, &spell.formula)
            || self.entity.mob_ref(attacker).is_none()
        {
            return;
        }
        let healed = if self.rules.b("Spells:CompoundLifetapHeals") {
            self.act_spell_healing(attacker, &spell, damage, attacker)
        } else {
            damage
        };
        self.heal_damage(attacker, healed);
        let Some(at) = self.combat_body(target) else {
            return;
        };
        let text = format!(
            "{} beams a smile at {}",
            self.mob_clean_name(attacker),
            self.mob_clean_name(target)
        );
        let range = self.rules.i("Range:SpellMessages") as f32;
        for c in self.entity.clients.values_mut() {
            if c.id != target && crate::combat::dist_squared((&*c).into(), at) <= range * range {
                c.message(CHAT_EMOTE, &text);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use std::sync::Arc;

    /// a made-up spell with no resist check: (effect, base value) pairs, a duration in ticks
    fn spell(id: u16, effects: &[(i32, i32)], duration: u32, detrimental: bool) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.name = format!("Spell {id}");
        s.formula.effect_id = [254; 12];
        for (i, &(effect, value)) in effects.iter().enumerate() {
            s.formula.effect_id[i] = effect;
            s.formula.formula[i] = 100;
            s.formula.base_value[i] = value;
        }
        s.formula.buff_duration_formula = if duration > 0 { 3 } else { 0 };
        s.formula.buff_duration = duration;
        s.formula.detrimental = detrimental;
        s.formula.resist_type = 0;
        s.formula.target_type = 5;
        s
    }

    fn client(s: &mut Server, class_: u8) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = class_;
        c.level = 50;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 20;
        c.max_hp = 1000;
        c.mana = 50;
        c.pp.WIS = 200;
        s.entity.add_client(c)
    }

    fn npc(s: &mut Server, max_hp: i64) -> u16 {
        npc_of(s, class::WARRIOR, max_hp)
    }

    fn npc_of(s: &mut Server, class_: u8, max_hp: i64) -> u16 {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_,
                level: 30,
                max_hp,
                current_hp: max_hp,
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        ))
    }

    /// a druid of level 50 and an NPC of 3000 hit points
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
        let caster = client(&mut s, class::DRUID);
        let target = npc(&mut s, 3000);
        (s, caster, target)
    }

    async fn land(s: &mut Server, caster: u16, target: u16, spell: SpellData) {
        let id = spell.id;
        s.spells.insert_for_test(spell);
        let spell = s.spells.get(id).unwrap().clone();
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, &spell).await;
    }

    /// (hate, damage) the NPC holds for `who`
    fn hate(s: &Server, npc: u16, who: u16) -> Option<(i64, i64)> {
        s.entity.npcs[&npc]
            .combat
            .hate
            .entries()
            .find(|e| e.0 == who)
            .map(|e| (e.2, e.1))
    }

    fn said(s: &mut Server, id: u16, text: &str) -> bool {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let found = c
            .outbox
            .iter()
            .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes()));
        c.outbox.clear();
        found
    }

    #[tokio::test]
    async fn a_spell_earns_the_hate_of_its_effects() {
        let (mut s, caster, target) = fixture();
        // nothing that angers: the NPC does not even notice
        land(&mut s, caster, target, spell(4000, &[(254, 0)], 0, true)).await;
        assert_eq!(hate(&s, target, caster), None);
        // a snare: a fifteenth of the NPC's 3000 hit points, and the first hate's 100
        land(&mut s, caster, target, spell(4001, &[(3, -40)], 20, true)).await;
        assert_eq!(hate(&s, target, caster), Some((300, 0)));
        // a nuke: the damage of its formula as hate, the damage done beside it
        land(&mut s, caster, target, spell(4002, &[(0, -50)], 0, true)).await;
        assert_eq!(hate(&s, target, caster), Some((350, 50)));
        assert_eq!(s.entity.npcs[&target].current_hp, 2950);
        // a spell with its own hate, and one that takes hate away (never under 1)
        let mut tash = spell(4003, &[(50, -30)], 20, true);
        tash.hate_added = 400;
        land(&mut s, caster, target, tash).await;
        assert_eq!(hate(&s, target, caster), Some((750, 50)));
        let mut calm = spell(4004, &[(254, 0)], 0, true);
        calm.hate_added = -700;
        land(&mut s, caster, target, calm.clone()).await;
        assert_eq!(hate(&s, target, caster), Some((50, 50)));
        land(&mut s, caster, target, calm).await;
        assert_eq!(hate(&s, target, caster), Some((1, 50)));
    }

    #[tokio::test]
    async fn a_resisted_spell_still_angers_and_a_tick_of_damage_adds_its_base() {
        let (mut s, caster, target) = fixture();
        // an NPC nothing magical lands on
        let wall = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 60,
                max_hp: 3000,
                current_hp: 3000,
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        ));
        s.entity.npcs.get_mut(&wall).unwrap().buffs.stats.mr = 30_000;
        let mut nuke = spell(4010, &[(0, -50)], 0, true);
        nuke.formula.resist_type = 1;
        land(&mut s, caster, wall, nuke).await;
        assert_eq!(s.entity.npcs[&wall].current_hp, 3000);
        assert_eq!(hate(&s, wall, caster), Some((150, 0)));
        // a damage over time spell: 10 as it lands, and 10 more with each tick's damage
        land(&mut s, caster, target, spell(4011, &[(0, -10)], 20, true)).await;
        assert_eq!(hate(&s, target, caster), Some((110, 0)));
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert_eq!(hate(&s, target, caster), Some((120, 10)));
        assert_eq!(s.entity.npcs[&target].current_hp, 2990);
        // not while the caster feigns death
        s.set_feigned(caster, true);
        crate::timer::set_for_test(12_002);
        s.process_spell_ticks().await;
        assert_eq!(s.entity.npcs[&target].current_hp, 2980);
        assert_eq!(
            hate(&s, target, caster).filter(|h| *h != (120, 10)),
            None,
            "a feigned caster's tick adds nothing (or the NPC forgot them)"
        );
    }

    #[tokio::test]
    async fn a_heal_angers_those_who_hate_the_healed() {
        let (mut s, healer, target) = fixture();
        let tank = client(&mut s, class::WARRIOR);
        let other = npc(&mut s, 3000);
        let script = |s: &mut Server, v: &[f64]| {
            s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(v));
        };
        s.entity
            .npcs
            .get_mut(&target)
            .unwrap()
            .combat
            .hate
            .add(tank, 500, 0);
        // the tank lacks hit points: a heal of 300 can earn two thirds of what it heals
        let (hp, max) = s.mob_hp(tank).unwrap();
        assert!(max - hp >= 300, "the tank is hurt ({hp}/{max})");
        // the witness roll (50%) lets this one go
        script(&mut s, &[0.0]);
        land(&mut s, healer, tank, spell(4020, &[(0, 300)], 0, false)).await;
        assert_eq!(hate(&s, target, healer), None);
        // and not this one: 200, and the first hate's 100
        script(&mut s, &[99.0]);
        land(&mut s, healer, tank, spell(4020, &[(0, 300)], 0, false)).await;
        assert_eq!(hate(&s, target, healer), Some((300, 0)));
        // a buff: 9
        script(&mut s, &[99.0]);
        land(&mut s, healer, tank, spell(4021, &[(4, 10)], 20, false)).await;
        assert_eq!(hate(&s, target, healer), Some((309, 0)));
        // a mesmerised NPC takes a quarter
        s.entity.npcs.get_mut(&target).unwrap().buffs.mezzed = true;
        script(&mut s, &[99.0]);
        land(&mut s, healer, tank, spell(4020, &[(0, 300)], 0, false)).await;
        let (after, _) = hate(&s, target, healer).unwrap();
        assert!(
            (310..=359).contains(&after),
            "a quarter of the heal's hate: {after}"
        );
        // an NPC that does not hate the tank does not care
        assert_eq!(hate(&s, other, healer), None);
    }

    #[tokio::test]
    async fn percent_and_complete_heals() {
        let (mut s, caster, target) = fixture();
        let set = |s: &mut Server, hp: i64| s.entity.npcs.get_mut(&target).unwrap().current_hp = hp;
        // half of the target's health
        set(&mut s, 1000);
        land(&mut s, caster, target, spell(4030, &[(147, 50)], 0, false)).await;
        assert_eq!(s.entity.npcs[&target].current_hp, 2500);
        // no more than the spell's max
        set(&mut s, 1000);
        let mut capped = spell(4031, &[(147, 50)], 0, false);
        capped.formula.max_value[0] = 600;
        land(&mut s, caster, target, capped).await;
        assert_eq!(s.entity.npcs[&target].current_hp, 1600);
        // a negative one harms
        set(&mut s, 3000);
        land(&mut s, caster, target, spell(4032, &[(147, -10)], 0, true)).await;
        assert_eq!(s.entity.npcs[&target].current_hp, 2700);
        // a complete heal: 7500 for each point of its value
        set(&mut s, 1);
        land(&mut s, caster, target, spell(4033, &[(101, 1)], 0, false)).await;
        assert_eq!(s.entity.npcs[&target].current_hp, 3000);
    }

    #[tokio::test]
    async fn endurance_and_mana_effects() {
        let (mut s, caster, target) = fixture();
        {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.max_end = 500;
            c.endurance = 100;
        }
        land(&mut s, caster, caster, spell(4040, &[(189, 50)], 0, false)).await;
        assert_eq!(s.entity.clients[&caster].endurance, 150);
        land(&mut s, caster, caster, spell(4041, &[(198, -70)], 0, false)).await;
        assert_eq!(s.entity.clients[&caster].endurance, 80);
        // mana for a caster, none for a bard, good or bad
        s.entity.clients.get_mut(&caster).unwrap().mana = 50;
        land(&mut s, caster, caster, spell(4042, &[(15, -20)], 0, false)).await;
        assert_eq!(s.entity.clients[&caster].mana, 30);
        let bard = client(&mut s, class::BARD);
        land(&mut s, bard, bard, spell(4042, &[(15, -20)], 0, false)).await;
        assert_eq!(s.entity.clients[&bard].mana, 50);
        // a mana tap gives the caster what it takes; a warrior has none to give
        let mut tap = spell(4043, &[(15, -15)], 0, true);
        tap.formula.target_type = ST_TAP;
        s.entity.clients.get_mut(&caster).unwrap().mana = 10;
        land(&mut s, caster, target, tap.clone()).await;
        assert_eq!(s.entity.clients[&caster].mana, 10);
        let shaman = npc_of(&mut s, class::SHAMAN, 3000);
        land(&mut s, caster, shaman, tap).await;
        assert_eq!(s.entity.clients[&caster].mana, 25);
    }

    #[tokio::test]
    async fn a_lifetap_heals_its_caster_by_the_damage_done() {
        let (mut s, caster, target) = fixture();
        s.rules.set("Spells:CompoundLifetapHeals", "false");
        let bystander = client(&mut s, class::WARRIOR);
        let before = s.entity.clients[&caster].current_hp;
        let mut tap = spell(4050, &[(0, -40)], 0, true);
        tap.formula.target_type = ST_TAP;
        land(&mut s, caster, target, tap).await;
        assert_eq!(s.entity.npcs[&target].current_hp, 2960);
        assert_eq!(s.entity.clients[&caster].current_hp, before + 40);
        assert!(said(&mut s, bystander, "beams a smile at"));
        // an ordinary nuke gives nothing back
        land(&mut s, caster, target, spell(4051, &[(0, -40)], 0, true)).await;
        assert_eq!(s.entity.clients[&caster].current_hp, before + 40);
        assert!(!said(&mut s, bystander, "beams a smile at"));
    }

    #[tokio::test]
    async fn a_cure_takes_counters_and_the_buff_when_none_are_left() {
        let (mut s, caster, target) = fixture();
        let counters = |s: &Server, spell: u16| {
            s.entity.npcs[&target]
                .buffs
                .slots
                .iter()
                .flatten()
                .find(|b| b.row.spell_id == spell)
                .map(|b| b.row.counters)
        };
        // a disease of 6 counters and a poison of 3
        land(&mut s, caster, target, spell(4060, &[(35, 6)], 20, true)).await;
        land(&mut s, caster, target, spell(4061, &[(36, 3)], 20, true)).await;
        assert_eq!(counters(&s, 4060), Some(6));
        assert_eq!(counters(&s, 4061), Some(3));
        // a cure of 4 disease counters leaves 2, and the poison alone
        let cure = spell(4062, &[(35, -4)], 0, false);
        land(&mut s, caster, target, cure.clone()).await;
        assert_eq!(counters(&s, 4060), Some(2));
        assert_eq!(counters(&s, 4061), Some(3));
        assert!(!said(&mut s, caster, "You have cured your target of"));
        // the next one ends it
        land(&mut s, caster, target, cure).await;
        assert_eq!(counters(&s, 4060), None);
        assert_eq!(counters(&s, 4061), Some(3));
        assert!(said(
            &mut s,
            caster,
            "You have cured your target of Spell 4060!"
        ));
        // a cure of the wrong kind does nothing
        land(&mut s, caster, target, spell(4063, &[(116, -30)], 0, false)).await;
        assert_eq!(counters(&s, 4061), Some(3));
    }

    #[tokio::test]
    async fn a_cured_buff_casts_on_the_curer_and_on_the_cured() {
        let (mut s, caster, target) = fixture();
        let has = |s: &Server, id: u16, spell: u16| {
            s.entity
                .mob_ref(id)
                .unwrap()
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == spell)
        };
        s.spells.insert_for_test(spell(4070, &[(1, 5)], 10, false));
        s.spells.insert_for_test(spell(4071, &[(1, 7)], 10, false));
        // a disease whose cure casts 4070 on the curer and 4071 on the cured
        let disease = spell(4072, &[(35, 6), (386, 4070), (387, 4071)], 20, true);
        land(&mut s, caster, target, disease).await;
        // a cure that leaves counters casts nothing
        land(&mut s, caster, target, spell(4073, &[(35, -4)], 0, false)).await;
        assert!(!has(&s, caster, 4070) && !has(&s, target, 4071));
        land(&mut s, caster, target, spell(4073, &[(35, -4)], 0, false)).await;
        assert!(!has(&s, target, 4072));
        assert!(has(&s, caster, 4070) && !has(&s, caster, 4071));
        assert!(has(&s, target, 4071) && !has(&s, target, 4070));
    }

    #[tokio::test]
    async fn the_hate_focus_joins_the_spell_aggro_modifier() {
        let (mut s, caster, target) = fixture();
        let nuke = spell(4080, &[(0, -200)], 0, true);
        let mob = s.spell_mob(caster).unwrap();
        assert_eq!(
            s.check_aggro_amount(caster, &mob, target, &nuke, false),
            200
        );
        // a buff that cuts the hate of the caster's spells by 40 percent
        land(
            &mut s,
            caster,
            caster,
            spell(4081, &[(130, -40)], 10, false),
        )
        .await;
        assert_eq!(
            s.check_aggro_amount(caster, &mob, target, &nuke, false),
            120
        );
        // the modifier counts for the first hate only
        s.spell_hate(caster, target, 10, 0);
        assert_eq!(
            s.check_aggro_amount(caster, &mob, target, &nuke, false),
            200
        );
        // a heal's hate takes it as well
        let heal = spell(4082, &[(0, 300)], 0, false);
        s.entity.npcs.get_mut(&target).unwrap().current_hp = 1000;
        let with = s.check_heal_aggro_amount(caster, &mob, target, &heal);
        s.fade_buffs_with_effect(caster, 130);
        let without = s.check_heal_aggro_amount(caster, &mob, target, &heal);
        assert!(without > 0);
        assert_eq!(with, without * 60 / 100);
    }

    #[tokio::test]
    async fn hate_effects_move_the_hate_the_target_has_for_the_caster() {
        let (mut s, caster, target) = fixture();
        let set = |s: &mut Server, v: i64| {
            s.entity
                .npcs
                .get_mut(&target)
                .unwrap()
                .combat
                .hate
                .set_hate(caster, v);
        };
        set(&mut s, 500);
        land(&mut s, caster, target, spell(4070, &[(192, -200)], 0, true)).await;
        assert_eq!(hate(&s, target, caster), Some((300, 0)));
        land(
            &mut s,
            caster,
            target,
            spell(4071, &[(192, -1000)], 0, true),
        )
        .await;
        assert_eq!(hate(&s, target, caster), Some((1, 0)));
        land(&mut s, caster, target, spell(4072, &[(192, 50)], 0, true)).await;
        assert_eq!(hate(&s, target, caster), Some((51, 0)));
        // a lasting one works with its ticks, not as it lands
        land(&mut s, caster, target, spell(4073, &[(192, 30)], 20, true)).await;
        assert_eq!(hate(&s, target, caster), Some((51, 0)));
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert_eq!(hate(&s, target, caster), Some((81, 0)));
        // a part of the hate, more or less
        set(&mut s, 400);
        land(&mut s, caster, target, spell(4074, &[(455, -50)], 0, true)).await;
        assert_eq!(hate(&s, target, caster), Some((200, 0)));
        land(&mut s, caster, target, spell(4075, &[(455, 100)], 0, true)).await;
        assert_eq!(hate(&s, target, caster), Some((400, 0)));
    }

    #[tokio::test]
    async fn a_taunt_spell_puts_its_caster_on_top() {
        let (mut s, caster, target) = fixture();
        let tank = client(&mut s, class::WARRIOR);
        s.entity
            .npcs
            .get_mut(&target)
            .unwrap()
            .combat
            .hate
            .add(tank, 500, 0);
        // a chance of 100 and 30 more hate than it takes
        let mut taunt = spell(4090, &[(SE_TAUNT, 100)], 0, true);
        taunt.limit_value[0] = 30;
        land(&mut s, caster, target, taunt).await;
        let (mine, _) = hate(&s, target, caster).unwrap();
        assert!(mine > 530, "over the tank's 500 and the bonus: {mine}");
        assert_eq!(s.entity.npcs[&target].combat.hate.target(), Some(caster));
    }

    #[tokio::test]
    async fn an_interrupt_spell_stops_a_cast_on_its_roll() {
        let (mut s, caster, target) = fixture();
        let casting = |s: &Server| s.entity.npcs[&target].mob.casting.is_casting();
        let begin = |s: &mut Server| {
            s.spells.insert_for_test(spell(4080, &[(0, -5)], 0, true));
            let cast =
                crate::spells::Cast::npc(s.spells.get(4080).unwrap().clone(), caster, 5000, 0, 0);
            s.entity.npcs.get_mut(&target).unwrap().mob.casting.active = Some(cast);
        };
        // a chance of 0 never does, one of 100 always does
        begin(&mut s);
        land(&mut s, caster, target, spell(4081, &[(343, 0)], 0, true)).await;
        assert!(casting(&s));
        land(&mut s, caster, target, spell(4082, &[(343, 100)], 0, true)).await;
        assert!(!casting(&s));
        // a spell flagged as uninterruptible does not interrupt (the C++ reads the flag of the
        // interrupting spell)
        begin(&mut s);
        let mut odd = spell(4083, &[(343, 100)], 0, true);
        odd.uninterruptible = true;
        land(&mut s, caster, target, odd).await;
        assert!(casting(&s));
    }

    #[test]
    fn a_buff_starts_with_the_counters_of_its_first_kind() {
        let mut s = SpellData::from_row(SpellsNew::default(), 3100);
        s.formula.effect_id = [254; 12];
        assert_eq!(calculate_counters(&s), 0);
        // disease 4 + 5, and a cure of curse (negative) that does not count
        s.formula.effect_id[0] = SE_DISEASE_COUNTER;
        s.formula.base_value[0] = 4;
        s.formula.effect_id[1] = SE_DISEASE_COUNTER;
        s.formula.base_value[1] = 5;
        s.formula.effect_id[2] = SE_CURSE_COUNTER;
        s.formula.base_value[2] = -9;
        assert_eq!(calculate_counters(&s), 9);
        assert_eq!(counters_of(&s, SE_CURSE_COUNTER), 0);
        // poison comes before disease
        s.formula.effect_id[3] = SE_POISON_COUNTER;
        s.formula.base_value[3] = 2;
        assert_eq!(calculate_counters(&s), 2);
    }

    #[test]
    fn a_mana_tap_is_a_tap_with_a_mana_effect() {
        let mut s = SpellData::from_row(SpellsNew::default(), 3101);
        s.formula.effect_id = [254; 12];
        s.formula.effect_id[0] = 15;
        assert!(!is_mana_tap_spell(&s));
        s.formula.target_type = ST_TAP;
        assert!(is_mana_tap_spell(&s));
        assert!(is_pure_melee_class(class::ROGUE));
        assert!(!is_pure_melee_class(class::CLERIC));
    }
}
