//! The saves of a mob about to die, and the reflection of a spell:
//!
//! * `Mob::TryDeathSave` (SpellEffect::DeathSave 150, Death Pact and Divine Intervention): a heal when
//!   a hit takes the hit points under 16 percent, on a charisma roll;
//! * `Mob::TryDivineSave` (SpellEffect::DivineSave 232, Touch of the Divine): a chance to stay at 1
//!   hit point when a hit would kill;
//! * `Mob::TrySpellOnDeath` (SpellEffect::SpellOnDeath 361): spells cast as the mob dies;
//! * the reflect block of `Mob::SpellOnTarget` (SpellEffect::Reflect 158): a detrimental spell lands
//!   on its caster.
//!
//! The bonuses of these effects (`spellbonuses`, `aabonuses`, `itembonuses` of `ApplySpellsBonuses`
//! and `ApplyAABonuses`) are read when they are needed: a death or a reflectable spell is rare next
//! to a bonus pass.
//!
//! Not ported: `Spells:AdditiveBonusWornType` for the worn effects, the spell focus and spell scale of
//! an NPC in the damage of a spell it reflects, `Spells:AllowExtraDmgSkill`.

use crate::Server;
use crate::combat::FormulaRandom;
use crate::spell_data::SpellData;
use crate::worldserver::chat;

pub(crate) const SE_DEATH_SAVE: i32 = 150;
pub(crate) const SE_REFLECT: i32 = 158;
pub(crate) const SE_DIVINE_SAVE: i32 = 232;
pub(crate) const SE_UNFAILING_DIVINITY: i32 = 277;
pub(crate) const SE_SPELL_ON_DEATH: i32 = 361;

/// Touch of the Divine: "an Invulnerability/HoT/Purify effect"
const SPELL_TOUCH_OF_THE_DIVINE: u16 = 4789;
/// MAX_SPELL_TRIGGER: the spells on death of the AA ranks; the buffs' and the items' loop stops at half
const MAX_SPELL_TRIGGER: usize = 12;
/// NumHit::ReflectSpell
const NUMHIT_REFLECT_SPELL: i32 = 9;
/// ST_Target
const ST_TARGET: i32 = 5;

/// "%1 has been rescued by a Death Pact."
const DEATH_PACT: u32 = 1028;
/// "%1 has been rescued by Divine Intervention!"
const DIVINE_INTERVENTION: u32 = 1029;
/// "%1's spell has been reflected by %2."
const SPELL_REFLECT: u32 = 9082;
const CHAT_SPELLS: u32 = 264;

/// HealRate: read where a heal lands (spell_crit.rs)
const SE_HEAL_RATE: i32 = 120;

/// Whether the worn effects keep `effect` to be read when it is needed (worn_effects.rs): the
/// effects of this module, and the heal rate.
pub(crate) fn is_save_effect(effect: i32) -> bool {
    matches!(
        effect,
        SE_HEAL_RATE
            | SE_REFLECT
            | SE_DIVINE_SAVE
            | SE_UNFAILING_DIVINITY
            | SE_SPELL_ON_DEATH
            | crate::spell_triggers::SE_PROC_ON_KILL_SHOT
    )
}

/// One effect of a buff or of a worn item's spell: its value, limit value and max.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SaveEffect {
    pub id: i32,
    /// the buff slot (none for a worn effect)
    pub slot: Option<usize>,
    pub value: i32,
    pub limit: i32,
    pub max: i32,
}

/// `reflect[REFLECT_CHANCE, REFLECT_RESISTANCE_MOD, REFLECT_DMG_EFFECTIVENESS]` of a buff or item
/// pass: the best chance, with its resist modifier and damage percent.
fn reflect_of(effects: &[SaveEffect]) -> [i32; 3] {
    let mut r = [0; 3];
    for e in effects.iter().filter(|e| e.id == SE_REFLECT) {
        if r[0] < e.value {
            r = [e.value, e.limit, e.max];
        }
    }
    r
}

/// `DivineSaveChance[DIVINE_SAVE_CHANCE, DIVINE_SAVE_SPELL_TRIGGER_ID]`: the best chance and its spell
/// (`values` are chance and spell).
fn divine_save_of(values: impl Iterator<Item = (i32, i32)>) -> [i32; 2] {
    let mut d = [0; 2];
    for (chance, spell) in values {
        if d[0] < chance {
            d = [chance, spell];
        }
    }
    d
}

/// `Mob::TryDeathSave`'s chance: `((CHA * Spells:DeathSaveCharismaMod) + 1) / 10`, 95 at most.
fn death_save_chance(cha: i32, charisma_mod: i32) -> i32 {
    ((cha.saturating_mul(charisma_mod)).saturating_add(1) / 10).min(95)
}

/// Whether `Spells:ReflectType` lets the spell be reflected.
fn reflect_type_allows(kind: i32, entry: &SpellData) -> bool {
    let player_spell = entry.formula.classes.iter().any(|&c| c < 255);
    let single_target = entry.formula.target_type == ST_TARGET;
    match kind {
        // REFLECT_SINGLE_TARGET_SPELLS_ONLY
        1 => single_target && player_spell,
        // REFLECT_ALL_PLAYER_SPELLS
        2 => player_spell,
        // RELFECT_ALL_SINGLE_TARGET_SPELLS
        3 => single_target,
        // REFLECT_ALL_SPELLS: "This is live like behavior"
        4 => true,
        _ => false,
    }
}

impl Server {
    /// The effects `effect` of the buffs of `id`, in slot order.
    pub(crate) fn buff_save_effects(&mut self, id: u16, effect: i32) -> Vec<SaveEffect> {
        if !self.has_buff_effect(id, effect) {
            return vec![];
        }
        let Some(mob) = self.spell_mob(id) else {
            return vec![];
        };
        let (Some(z), Some(m)) = (self.zone.as_mut(), self.entity.mob_ref(id)) else {
            return vec![];
        };
        let mut rng = FormulaRandom(z.spawns.random.as_mut());
        let mut out = vec![];
        for (slot, b) in m.buffs.slots.iter().enumerate() {
            let Some(b) = b else { continue };
            let Some(sd) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                if e != effect {
                    continue;
                }
                let v = crate::buffs::value(self.rules.f(), &mob, &sd.formula, i, b, &mut rng);
                out.push(SaveEffect {
                    id: effect,
                    slot: Some(slot),
                    value: v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                    limit: sd.limit_value[i],
                    max: sd.formula.max_value[i],
                });
            }
        }
        out
    }

    /// The effects `effect` of a client's AA ranks: base and limit values.
    pub(crate) fn aa_save_effects(&self, id: u16, effect: i32) -> Vec<(i32, i32)> {
        let (Some(c), Some(z)) = (self.entity.clients.get(&id), self.zone.as_ref()) else {
            return vec![];
        };
        c.aa.ranks
            .iter()
            .filter_map(|(&aa, &(points, _))| z.aa.ability_and_rank(aa, points as i32))
            .flat_map(|(_, r)| r.effects.iter())
            .filter(|e| e.effect_id == effect)
            .map(|e| (e.base_value, e.limit_value))
            .collect()
    }

    /// The effects `effect` of the spells of a client's worn items.
    pub(crate) fn worn_save_effects(&self, id: u16, effect: i32) -> Vec<SaveEffect> {
        self.entity.clients.get(&id).map_or(vec![], |c| {
            c.vitals
                .worn
                .saves
                .iter()
                .filter(|e| e.id == effect)
                .copied()
                .collect()
        })
    }

    /// The sum of the effect `effect` over the spells of a client's worn items (`itembonuses.*`).
    pub(crate) fn worn_effect_sum(&self, id: u16, effect: i32) -> i64 {
        self.worn_save_effects(id, effect)
            .iter()
            .map(|e| i64::from(e.value))
            .sum()
    }

    /// The reflect bonuses of `id`: of its buffs, AA ranks and worn items.
    fn reflect_bonuses(&mut self, id: u16) -> [[i32; 3]; 3] {
        let spell = reflect_of(&self.buff_save_effects(id, SE_REFLECT));
        // ApplyAABonuses: the best chance and the best resist modifier, each on its own
        let mut aa = [0; 3];
        for (base, limit) in self.aa_save_effects(id, SE_REFLECT) {
            aa[0] = aa[0].max(base);
            aa[1] = aa[1].max(limit);
        }
        let item = reflect_of(&self.worn_save_effects(id, SE_REFLECT));
        [spell, aa, item]
    }

    /// The reflect block of `Mob::SpellOnTarget`: whether the spell of `caster` is turned back by
    /// `target`. Gives the damage percent of the reflected spell and what its resist adjustment loses.
    pub(crate) fn try_reflect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
    ) -> Option<(i32, i32)> {
        if !entry.reflectable || caster == target || !entry.formula.detrimental {
            return None;
        }
        let [spell, aa, item] = self.reflect_bonuses(target);
        if spell[0] == 0 && aa[0] == 0 && item[0] == 0 {
            return None;
        }
        if !reflect_type_allows(self.rules.i("Spells:ReflectType"), entry) {
            return None;
        }
        // "Need value of 100 to do baseline unmodified damage."
        let (effectiveness, resist) = if spell[0] != 0 && self.roll_percent(i64::from(spell[0])) {
            (if spell[2] != 0 { spell[2] } else { 100 }, spell[1])
        } else if aa[0] != 0 && self.roll_percent(i64::from(aa[0])) {
            (100, aa[1])
        } else if item[0] != 0 && self.roll_percent(i64::from(item[0])) {
            (if item[2] != 0 { item[2] } else { 100 }, item[1])
        } else {
            return None;
        };
        let caster_name = self.mob_clean_name_bytes(caster).unwrap_or_default();
        let target_name = self.mob_clean_name_bytes(target).unwrap_or_default();
        if self.rules.b("Spells:ReflectMessagesClose") {
            if let Some(from) = self.combat_body(caster) {
                let range = self.rules.i("Range:SpellMessages") as f32;
                self.message_close_string(
                    from,
                    range,
                    CHAT_SPELLS,
                    SPELL_REFLECT,
                    &[&caster_name, &target_name],
                );
            }
        } else if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string_args(CHAT_SPELLS, SPELL_REFLECT, &[&caster_name, &target_name]);
        }
        // kept from the C++: the hits are counted on the caster, not on who reflects
        self.check_numhits_type(caster, NUMHIT_REFLECT_SPELL);
        Some((effectiveness, resist))
    }

    /// The Unfailing Divinity of the caster of a Death Pact or Divine Intervention (`ExtraDIChance`
    /// of the buff): AA ranks, worn items and buffs.
    pub(crate) fn unfailing_divinity(&mut self, caster: u16) -> i32 {
        let worn = self.worn_effect_sum(caster, SE_UNFAILING_DIVINITY);
        (self.bonus_sum(caster, SE_UNFAILING_DIVINITY) + worn)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }

    /// `Mob::TryDeathSave`, for a mob whose hit points fell under 16 percent: the heal of a Death Pact
    /// (300) or a Divine Intervention (`Spells:DivineInterventionHeal`) on a charisma roll, and when
    /// that fails a second roll for the part Unfailing Divinity gives. The buff fades either way.
    pub(crate) fn try_death_save(&mut self, id: u16) -> bool {
        // spellbonuses.DeathSave: the largest type, with its slot, level limit and heal
        let mut save: Option<SaveEffect> = None;
        for e in self.buff_save_effects(id, SE_DEATH_SAVE) {
            if save.map_or(0, |s| s.value) < e.value {
                save = Some(e);
            }
        }
        let Some(save) = save else {
            return false;
        };
        let Some(slot) = save.slot else {
            return false;
        };
        let Some(mob) = self.spell_mob(id) else {
            return false;
        };
        let extra = self
            .entity
            .mob_ref(id)
            .and_then(|m| m.buffs.slots.get(slot)?.as_ref())
            .map_or(0, |b| b.row.ExtraDIChance);
        let chance = i64::from(death_save_chance(
            mob.cha,
            self.rules.i("Spells:DeathSaveCharismaMod"),
        ));
        // the heal of the first roll, or the Unfailing Divinity percent of it on the second
        let percent = if self.roll_percent(chance) {
            Some(100)
        } else if extra != 0 && self.roll_percent(chance) {
            Some(i64::from(extra))
        } else {
            None
        };
        if let Some(percent) = percent {
            // DeathSave::HP8000
            let full = save.value == 2;
            let mut heal = if full {
                i64::from(self.rules.i("Spells:DivineInterventionHeal"))
            } else {
                300
            };
            // "[3] Bonus Heal [2] Level limit"
            if save.max != 0 && i32::from(mob.level) >= save.limit {
                heal += i64::from(save.max);
            }
            heal = heal * percent / 100;
            if let Some((hp, max)) = self.mob_hp(id) {
                heal = heal.min(max - hp);
            }
            self.heal_damage(id, heal);
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    chat::EMOTE,
                    &format!("The gods have healed you for {heal} points of damage."),
                );
            }
            let name = self.mob_clean_name_bytes(id).unwrap_or_default();
            if let Some(from) = self.combat_body(id) {
                let string = if full {
                    DIVINE_INTERVENTION
                } else {
                    DEATH_PACT
                };
                self.message_close_string(from, 200.0, chat::MELEE_CRIT, string, &[&name]);
            }
        }
        self.fade_spell_buff(id, slot);
        percent.is_some()
    }

    /// `Mob::TryDivineSave`, for a mob a hit would kill: on the chance of its AA ranks, items and
    /// buffs it stays at 1 hit point, the effect fades, and the spells of the effect and Touch of the
    /// Divine land on it.
    pub(crate) async fn try_divine_save(&mut self, id: u16) -> bool {
        let aa = divine_save_of(self.aa_save_effects(id, SE_DIVINE_SAVE).into_iter());
        let item = divine_save_of(
            self.worn_save_effects(id, SE_DIVINE_SAVE)
                .iter()
                .map(|e| (e.value, e.limit)),
        );
        let spell = divine_save_of(
            self.buff_save_effects(id, SE_DIVINE_SAVE)
                .iter()
                .map(|e| (e.value, e.limit)),
        );
        let chance = i64::from(aa[0]) + i64::from(item[0]) + i64::from(spell[0]);
        if chance == 0 || !self.roll_percent(chance) {
            return false;
        }
        self.set_mob_hp(id, 1);
        // "Fade the divine save effect here after saving the old effects off. That way, if desired,
        // the effect could apply SpellEffect::DivineSave again."
        self.fade_buffs_with_effect(id, SE_DIVINE_SAVE);
        let triggers = [aa[1], item[1], spell[1]]
            .into_iter()
            .filter(|&s| s != 0)
            .chain([i32::from(SPELL_TOUCH_OF_THE_DIVINE)]);
        for spell in triggers {
            let Some(entry) = u16::try_from(spell)
                .ok()
                .and_then(|s| self.spells.get(s).cloned())
            else {
                continue;
            };
            let Some(mob) = self.spell_mob(id) else {
                break;
            };
            Box::pin(self.land_spell(id, id, &mob, &entry)).await;
        }
        true
    }

    /// `Mob::TrySpellOnDeath`, before the mob dies: each spell of its AA ranks, items and buffs is
    /// cast on its chance. It never saves ("You should not be able to use this effect and survive").
    pub(crate) async fn try_spell_on_death(&mut self, id: u16) {
        // spell and chance; ApplyAABonuses: base = spell, limit = chance
        let aa: Vec<(i32, i32)> = self
            .aa_save_effects(id, SE_SPELL_ON_DEATH)
            .into_iter()
            .filter(|&(spell, _)| spell != 0)
            .take(MAX_SPELL_TRIGGER)
            .collect();
        // ApplySpellsBonuses: limit = spell, value = chance (its loop fills half the slots)
        let of = |effects: Vec<SaveEffect>| -> Vec<(i32, i32)> {
            effects
                .iter()
                .filter(|e| e.limit != 0)
                .map(|e| (e.limit, e.value))
                .take(MAX_SPELL_TRIGGER / 2)
                .collect()
        };
        let item = of(self.worn_save_effects(id, SE_SPELL_ON_DEATH));
        let spell = of(self.buff_save_effects(id, SE_SPELL_ON_DEATH));
        if aa.is_empty() && item.is_empty() && spell.is_empty() {
            return;
        }
        for i in 0..MAX_SPELL_TRIGGER {
            for &(spell, chance) in [aa.get(i), item.get(i), spell.get(i)].into_iter().flatten() {
                let Some(entry) = u16::try_from(spell)
                    .ok()
                    .and_then(|s| self.spells.get(s).cloned())
                else {
                    continue;
                };
                if self.roll_percent(i64::from(chance)) {
                    Box::pin(self.spell_finished(id, id, &entry)).await;
                }
            }
        }
    }

    /// CommonDamage, for a hit that would kill `id`: Divine Save first (true when it saved), then
    /// the spells on death. A mob already in here (a spell it cast as it died hurt it) gets neither.
    pub(crate) async fn death_saves(&mut self, id: u16) -> bool {
        let Some(m) = self.entity.mob_mut(id) else {
            return false;
        };
        if m.combat.dying {
            return false;
        }
        m.combat.dying = true;
        let saved = Box::pin(self.try_divine_save(id)).await;
        if !saved {
            Box::pin(self.try_spell_on_death(id)).await;
        }
        if let Some(m) = self.entity.mob_mut(id) {
            m.combat.dying = false;
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::ops::*;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::{ItemInstance, Serials};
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
        s
    }

    /// a nuke of 100 that can be reflected
    fn nuke(id: u16) -> SpellData {
        let mut s = spell(id, &[(0, -100, 0, 0)], true, 0);
        s.reflectable = true;
        s
    }

    /// a druid "Aaa" with 1000 hit points at the origin and an NPC "Foe" of 3000 next to it; the
    /// draws of the zone are `script`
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
        c.pp.race = 1;
        c.pp.CHA = 100;
        c.pp.STA = 255;
        c.current_hp = 1000;
        c.max_hp = 1000;
        let me = s.entity.add_client(c);
        let foe = s.add_npc(Npc::new(
            Arc::new(NpcType {
                name: "Foe".into(),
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

    fn set_hp(s: &mut Server, id: u16, hp: i64) {
        s.entity.clients.get_mut(&id).unwrap().current_hp = hp;
    }

    /// the eqstr ids of the formatted messages the client was sent
    fn formatted(s: &mut Server, id: u16) -> Vec<u32> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let out = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_FormattedMessage)
            .map(|(_, b)| u32::from_le_bytes(b[4..8].try_into().unwrap()))
            .collect();
        c.outbox.clear();
        out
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
    fn the_best_chance_wins_with_its_values() {
        let e = |value, limit, max| SaveEffect {
            id: SE_REFLECT,
            slot: None,
            value,
            limit,
            max,
        };
        assert_eq!(
            reflect_of(&[e(20, 5, 50), e(60, 10, 150), e(40, 99, 99)]),
            [60, 10, 150]
        );
        assert_eq!(reflect_of(&[]), [0; 3]);
        assert_eq!(
            divine_save_of([(10, 100), (30, 200), (20, 300)].into_iter()),
            [30, 200]
        );
        // ((CHA * 3) + 1) / 10, 95 at most
        assert_eq!(death_save_chance(100, 3), 30);
        assert_eq!(death_save_chance(255, 3), 76);
        assert_eq!(death_save_chance(400, 3), 95);
        assert_eq!(death_save_chance(0, 3), 0);
        // Spells:ReflectType
        let mut area = nuke(1);
        area.formula.target_type = 4;
        area.formula.classes = [255; 16];
        let mut player = nuke(2);
        player.formula.classes = [255; 16];
        player.formula.classes[5] = 20;
        let allowed = |kind| {
            (
                reflect_type_allows(kind, &area),
                reflect_type_allows(kind, &player),
            )
        };
        assert_eq!(allowed(0), (false, false));
        assert_eq!(allowed(1), (false, true));
        assert_eq!(allowed(2), (false, true));
        assert_eq!(allowed(3), (false, true));
        assert_eq!(allowed(4), (true, true));
        player.formula.classes = [255; 16];
        assert!(!reflect_type_allows(1, &player));
        assert!(reflect_type_allows(3, &player));
    }

    #[tokio::test]
    async fn a_reflected_spell_lands_on_its_caster() {
        let (mut s, me, foe) = fixture(&[]);
        // the NPC reflects every spell, at half damage
        land(
            &mut s,
            foe,
            foe,
            spell(500, &[(SE_REFLECT, 100, 0, 50)], false, 10),
        )
        .await;
        formatted(&mut s, me);
        land(&mut s, me, foe, nuke(501)).await;
        assert_eq!(hp(&s, foe), 3000);
        assert_eq!(hp(&s, me), 950);
        assert_eq!(formatted(&mut s, me), [SPELL_REFLECT]);
        // a spell that is not reflectable lands, and so does one whose roll fails
        let mut plain = nuke(502);
        plain.reflectable = false;
        land(&mut s, me, foe, plain).await;
        assert_eq!((hp(&s, foe), hp(&s, me)), (2900, 950));
        script(&mut s, &[99.0]);
        land(
            &mut s,
            foe,
            foe,
            spell(503, &[(SE_REFLECT, 50, 0, 0)], false, 10),
        )
        .await;
        s.fade_buffs_with_effect(foe, SE_REFLECT);
        land(
            &mut s,
            foe,
            foe,
            spell(503, &[(SE_REFLECT, 50, 0, 0)], false, 10),
        )
        .await;
        script(&mut s, &[99.0]);
        land(&mut s, me, foe, nuke(501)).await;
        assert_eq!((hp(&s, foe), hp(&s, me)), (2800, 950));
        // a beneficial spell is not reflected, nor is one's own
        let mut heal = spell(504, &[(0, 10, 0, 0)], false, 0);
        heal.reflectable = true;
        land(&mut s, me, foe, heal).await;
        assert_eq!(hp(&s, foe), 2810);
        // Spells:ReflectType 0: nothing is
        s.rules.set("Spells:ReflectType", "0");
        script(&mut s, &[]);
        land(&mut s, me, foe, nuke(501)).await;
        assert_eq!((hp(&s, foe), hp(&s, me)), (2710, 950));
    }

    #[tokio::test]
    async fn a_reflected_spell_is_not_reflected_again_and_worn_items_reflect() {
        let (mut s, me, foe) = fixture(&[]);
        // the client wears an item whose spell reflects (no damage percent: 100)
        let latent = spell(510, &[(SE_REFLECT, 100, 0, 0)], false, 0);
        s.spells.insert_for_test(latent);
        s.combat_data.spells = s.spells.clone();
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9000;
        d.Slots = 0x7f_ffff;
        d.Classes = 0xffff;
        d.Races = 0xffff;
        d.Worn.Effect = 510;
        d.Worn.Type = crate::worn_effects::ITEM_EFFECT_WORN;
        let inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        let c = s.entity.clients.get_mut(&me).unwrap();
        c.items.inv.put_item(2, inst);
        c.calc_bonuses(&s.combat_data, &s.rules);
        assert_eq!(s.reflect_bonuses(me)[2], [100, 0, 0]);
        // the NPC's nuke comes back to it in full
        land(&mut s, foe, me, nuke(511)).await;
        assert_eq!((hp(&s, foe), hp(&s, me)), (2900, 1000));
        // both reflect: the client's nuke is turned back once and lands on the client
        land(
            &mut s,
            foe,
            foe,
            spell(512, &[(SE_REFLECT, 100, 0, 0)], false, 10),
        )
        .await;
        land(&mut s, me, foe, nuke(511)).await;
        assert_eq!((hp(&s, foe), hp(&s, me)), (2900, 900));
    }

    #[tokio::test]
    async fn a_death_pact_heals_under_sixteen_percent() {
        let (mut s, me, foe) = fixture(&[]);
        set_hp(&mut s, me, 200);
        land(
            &mut s,
            me,
            me,
            spell(520, &[(SE_DEATH_SAVE, 1, 0, 0)], false, 100),
        )
        .await;
        // a hit that leaves more than 16 percent does nothing
        s.apply_spell_damage(foe, me, 30, 0, false).await;
        assert_eq!(hp(&s, me), 170);
        assert!(has_buff(&s, me, 520));
        formatted(&mut s, me);
        // 170 -> 70 of 1000: the pact heals 300 and fades
        s.apply_spell_damage(foe, me, 100, 0, false).await;
        assert_eq!(hp(&s, me), 370);
        assert!(!has_buff(&s, me, 520));
        assert_eq!(formatted(&mut s, me), [DEATH_PACT]);
        // a failed roll: the pact fades without a heal
        set_hp(&mut s, me, 200);
        land(
            &mut s,
            me,
            me,
            spell(520, &[(SE_DEATH_SAVE, 1, 0, 0)], false, 100),
        )
        .await;
        script(&mut s, &[99.0]);
        s.apply_spell_damage(foe, me, 100, 0, false).await;
        assert_eq!(hp(&s, me), 100);
        assert!(!has_buff(&s, me, 520));
    }

    #[tokio::test]
    async fn divine_intervention_and_unfailing_divinity() {
        let (mut s, me, foe) = fixture(&[]);
        // the caster's Unfailing Divinity stays with the buff
        land(
            &mut s,
            me,
            me,
            spell(530, &[(SE_UNFAILING_DIVINITY, 20, 0, 0)], false, 100),
        )
        .await;
        // a bonus heal of 50 from level 40
        let di = spell(531, &[(SE_DEATH_SAVE, 2, 40, 50)], false, 100);
        land(&mut s, me, me, di.clone()).await;
        let extra = |s: &Server| {
            s.entity.clients[&me]
                .buffs
                .slots
                .iter()
                .flatten()
                .find(|b| b.row.spell_id == 531)
                .map(|b| b.row.ExtraDIChance)
        };
        assert_eq!(extra(&s), Some(20));
        s.rules.set("Spells:DivineInterventionHeal", "500");
        set_hp(&mut s, me, 200);
        formatted(&mut s, me);
        s.apply_spell_damage(foe, me, 150, 0, false).await;
        assert_eq!(hp(&s, me), 50 + 550);
        assert_eq!(formatted(&mut s, me), [DIVINE_INTERVENTION]);
        // the first roll fails, the second gives the Unfailing Divinity part: 20% of 550
        land(&mut s, me, me, di).await;
        set_hp(&mut s, me, 200);
        script(&mut s, &[99.0, 0.0]);
        s.apply_spell_damage(foe, me, 150, 0, false).await;
        assert_eq!(hp(&s, me), 50 + 110);
        assert!(!has_buff(&s, me, 531));
    }

    #[tokio::test]
    async fn a_divine_save_leaves_one_hit_point() {
        let (mut s, me, foe) = fixture(&[]);
        // the save's own spell heals 40; Touch of the Divine is a divine aura here
        s.spells
            .insert_for_test(spell(541, &[(0, 40, 0, 0)], false, 0));
        s.spells.insert_for_test(spell(
            SPELL_TOUCH_OF_THE_DIVINE,
            &[(crate::spell_states::SE_DIVINE_AURA, 1, 0, 0)],
            false,
            3,
        ));
        let save = spell(540, &[(SE_DIVINE_SAVE, 100, 541, 0)], false, 100);
        land(&mut s, me, me, save.clone()).await;
        s.apply_spell_damage(foe, me, 5000, 0, false).await;
        let c = &s.entity.clients[&me];
        assert!(!c.combat.dead);
        assert_eq!(hp(&s, me), 41);
        assert!(!has_buff(&s, me, 540));
        assert!(has_buff(&s, me, SPELL_TOUCH_OF_THE_DIVINE));
        assert!(s.has_divine_aura(me));
        // an NPC is saved the same way
        land(&mut s, foe, foe, save).await;
        s.apply_spell_damage(me, foe, 5000, 0, false).await;
        assert_eq!(hp(&s, foe), 41);
        // a failed roll: death
        s.fade_buffs_with_effect(me, crate::spell_states::SE_DIVINE_AURA);
        let half = spell(542, &[(SE_DIVINE_SAVE, 50, 541, 0)], false, 100);
        land(&mut s, me, me, half).await;
        script(&mut s, &[99.0]);
        s.apply_spell_damage(foe, me, 5000, 0, false).await;
        assert!(s.entity.clients[&me].combat.dead);
    }

    #[tokio::test]
    async fn a_dying_mob_casts_its_spells_on_death() {
        let (mut s, me, foe) = fixture(&[]);
        // a burst around the dying NPC, and one that never fires
        let mut burst = spell(551, &[(0, -30, 0, 0)], true, 0);
        burst.formula.target_type = 4;
        burst.aoe_range = 50.0;
        s.spells.insert_for_test(burst);
        let mut never = spell(552, &[(0, -500, 0, 0)], true, 0);
        never.formula.target_type = 4;
        never.aoe_range = 50.0;
        s.spells.insert_for_test(never);
        land(
            &mut s,
            foe,
            foe,
            spell(
                550,
                &[
                    (SE_SPELL_ON_DEATH, 100, 551, 0),
                    (SE_SPELL_ON_DEATH, 0, 552, 0),
                ],
                false,
                100,
            ),
        )
        .await;
        // a hit that does not kill casts nothing
        s.apply_spell_damage(me, foe, 100, 0, false).await;
        assert_eq!(hp(&s, me), 1000);
        s.apply_spell_damage(me, foe, 5000, 0, false).await;
        assert!(!s.entity.npcs.contains_key(&foe));
        assert_eq!(hp(&s, me), 970);
    }
}
