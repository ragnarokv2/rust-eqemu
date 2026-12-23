//! Spell effects of the non-focus remainder: SE_Reflect (`SpellOnTarget`'s reflect block and
//! `GetActReflectedSpellDamage`), the Harmony level check (`HarmonySpellLevelCheck`), SE_SpinTarget,
//! SE_SetBodyType (`Mob::SetBodyType`) and `Mob::CastOnNumHitFade`.
//!
//! Not ported here: the skill damage amount parts of
//! `GetActReflectedSpellDamage` (its NPC spell focus / spell scale part is `npc_spell_scale`).

use crate::Server;
use crate::spell_data::SpellData;

const SHOUT: u32 = 262;
const SPELL_FAILURE: u32 = 289;
const SPELLS: u32 = 264;
/// `Chat::Emote`, `Chat::MeleeCrit`
const CHAT_EMOTE: u32 = 263;
const CHAT_MELEE_CRIT: u32 = 301;
/// `DEATH_PACT`, `DIVINE_INTERVENTION`
const DEATH_PACT: u32 = 1028;
const DIVINE_INTERVENTION: u32 = 1029;
/// `SPELL_TOUCH_OF_THE_DIVINE`
const SPELL_TOUCH_OF_THE_DIVINE: u16 = 4789;
/// "Your target is immune to the stun portion of this effect."
const IMMUNE_STUN: u32 = 241;
/// "Your target looks unaffected."
const SPELL_NO_EFFECT: u32 = 268;
/// "%1's spell has been reflected by %2."
const SPELL_REFLECT: u32 = 9082;
/// `NumHit::OffensiveSpellProcs`
const NUMHIT_OFFENSIVE_PROCS: i32 = 11;
/// `NumHit::ReflectSpell`
const NUMHIT_REFLECT_SPELL: i32 = 9;
/// `SpecialAbility::PacifyImmunity`
const PACIFY_IMMUNITY: usize = 31;
/// `SpecialAbility::StunImmunity`
const STUN_IMMUNITY: usize = 15;

pub(crate) const SE_SPIN_TARGET: i32 = 64;
pub(crate) const SE_SHADOW_STEP: i32 = 42;
pub(crate) const SE_LEAP: i32 = 384;
pub(crate) const SE_PERCENTAL_HEAL: i32 = 147;
pub(crate) const SE_COMPLETE_HEAL: i32 = 101;
pub(crate) const SE_ADD_HATE_PCT: i32 = 455;
pub(crate) const SE_ADD_HATE_OVER_TIME_PCT: i32 = 456;
const SE_RESOURCE_TAP: i32 = 457;
pub(crate) const SE_SET_BODY_TYPE: i32 = 367;
pub(crate) const SE_CAST_ON_NUM_HIT_FADE: i32 = 406;

/// `Spells:ReflectType`
const REFLECT_SINGLE_TARGET_SPELLS_ONLY: i32 = 1;
const REFLECT_ALL_PLAYER_SPELLS: i32 = 2;
const REFLECT_ALL_SINGLE_TARGET_SPELLS: i32 = 3;
const REFLECT_ALL_SPELLS: i32 = 4;
/// `ST_Target`
const ST_TARGET: i32 = 5;

impl Server {
    /// `Mob::HarmonySpellLevelCheck`: Harmony and Change Frenzy Radius take hold only up to their max level,
    /// and not on a mob immune to pacify.
    pub(crate) fn harmony_level_check(&self, spell: &SpellData, target: u16) -> bool {
        let Some(t) = self.spell_mob(target) else {
            return false;
        };
        let f = &spell.formula;
        !(0..f.effect_id.len()).any(|i| {
            matches!(f.effect_id[i], 30 | 86)
                && ((f.max_value[i] != 0 && i32::from(t.level) > f.max_value[i])
                    || t.special[PACIFY_IMMUNITY] != 0)
        })
    }

    /// `SpellOnTarget`'s special case: a client's Harmony spell that fails the level check does not land
    /// ("Your target looks unaffected.").
    pub(crate) fn harmony_blocks(&mut self, caster: u16, target: u16, spell: &SpellData) -> bool {
        if !self.entity.clients.contains_key(&caster)
            || !crate::spell_hate::is_harmony_spell(spell)
            || self.harmony_level_check(spell, target)
        {
            return false;
        }
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string(SPELL_FAILURE, SPELL_NO_EFFECT);
        }
        true
    }

    /// The reflect block of `SpellOnTarget`: when `target` reflects the detrimental spell, the
    /// (effectiveness, resistance modifier) of the reflection. The buffs, the AAs and the items are tried in
    /// that order, one chance roll each (the AA reflect is always at full effectiveness).
    pub(crate) fn try_reflect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
    ) -> Option<(i32, i32)> {
        let m = self.spell_mob(target)?;
        let (sp, aa, item) = (
            m.spellbonuses.reflect,
            m.aabonuses.reflect,
            m.itembonuses.reflect,
        );
        if !spell.reflectable
            || caster == target
            || !spell.formula.detrimental
            || (sp[0] == 0 && aa[0] == 0 && item[0] == 0)
        {
            return None;
        }
        let player_spell = spell.formula.classes.iter().any(|&c| c < 255);
        let single = self.spell_data_target_type(spell) == ST_TARGET;
        let can = match self.rules.i("Spells:ReflectType") {
            REFLECT_SINGLE_TARGET_SPELLS_ONLY => single && player_spell,
            REFLECT_ALL_PLAYER_SPELLS => player_spell,
            REFLECT_ALL_SINGLE_TARGET_SPELLS => single,
            REFLECT_ALL_SPELLS => true,
            _ => false,
        };
        if !can {
            return None;
        }
        let effectiveness = |r: [i32; 3]| if r[2] != 0 { r[2] } else { 100 };
        let (effectiveness, adjust) = if sp[0] != 0 && self.roll_percent(i64::from(sp[0])) {
            (effectiveness(sp), sp[1])
        } else if aa[0] != 0 && self.roll_percent(i64::from(aa[0])) {
            (100, aa[1])
        } else if item[0] != 0 && self.roll_percent(i64::from(item[0])) {
            (effectiveness(item), item[1])
        } else {
            return None;
        };
        let (from, to) = (self.clean_name(caster), self.clean_name(target));
        if self.rules.b("Spells:ReflectMessagesClose") {
            if let Some(body) = self.combat_body(caster) {
                let range = self.rules.i("Range:SpellMessages") as f32;
                self.message_close_string(body, range, SPELLS, SPELL_REFLECT, &[&from, &to]);
            }
        } else if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string_args(SPELLS, SPELL_REFLECT, &[&from, &to]);
        }
        self.check_numhits_type(caster, NUMHIT_REFLECT_SPELL);
        Some((effectiveness, adjust))
    }

    /// `Mob::GetActReflectedSpellDamage`: the base damage (negative) of the spell scaled by the
    /// effectiveness, plus the reflector's item spell damage.
    pub(crate) fn act_reflected_spell_damage(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        effectiveness: i32,
    ) -> i64 {
        // an NPC reflector: SpellFocusDMG, then the spell scale
        let value = self.npc_spell_scale(caster, value);
        let base = value;
        let mut value = value * i64::from(effectiveness) / 100;
        if self.entity.clients.contains_key(&caster) && self.item_amt_applies(caster, spell) {
            let spell_dmg = self.entity.clients.get(&caster).map_or(0, |c| {
                i64::from(crate::bonuses::ItemBonuses::calc(c, &self.rules).spell_dmg)
            });
            if spell_dmg > 0 {
                value -= self.extra_spell_amt(spell, spell_dmg, base);
            }
        }
        value
    }

    /// SE_SpinTarget: the client does the spinning; the server stuns for the effect value unless the target
    /// is stun immune or above the max level (an NPC caster's spell may ignore the level).
    pub(crate) fn spin_target_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        i: usize,
        amount: i64,
    ) {
        let Some(t) = self.spell_mob(target) else {
            return;
        };
        let max = match spell.formula.max_value[i] {
            0 => self.rules.i("Spells:BaseImmunityLevel"),
            m => m,
        };
        let npc_caster = self.entity.npcs.contains_key(&caster);
        let caster_exists = self.entity.mob_ref(caster).is_some();
        let immune = t.special[STUN_IMMUNITY] != 0
            || (i32::from(t.level) > max
                && caster_exists
                && (!npc_caster || !self.rules.b("Spells:NPCIgnoreBaseImmunity")));
        if immune {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(SHOUT, IMMUNE_STUN);
            }
        } else {
            self.spell_stun(target, amount, 0, false);
        }
    }

    /// SpellEffect SE_Stun: a detrimental stun does not take on a stun-immune mob or one above the spell's max
    /// level (`Spells:BaseImmunityLevel` for 0) unless an NPC cast it under `Spells:NPCIgnoreBaseImmunity`; the
    /// caster is told IMMUNE_STUN. Otherwise the target's StunResist (item and spell, and AA for a player) may shake
    /// it off (SHAKE_OFF_STUN to a player); a player caster's SE_FcStunTimeMod lengthens it.
    #[inline(never)]
    pub(crate) fn stun_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        i: usize,
        amount: i64,
    ) {
        const SPELL_FAILURE: u32 = 289;
        const CHAT_STUN: u32 = 340;
        const SHAKE_OFF_STUN: u32 = 9077;
        let Some(t) = self.spell_mob(target) else {
            return;
        };
        let max = match spell.formula.max_value[i] {
            0 => self.rules.i("Spells:BaseImmunityLevel"),
            m => m,
        };
        let npc_caster = self.entity.npcs.contains_key(&caster);
        let caster_exists = self.entity.mob_ref(caster).is_some();
        let immune = spell.formula.detrimental
            && (t.special[STUN_IMMUNITY] != 0
                || (i32::from(t.level) > max
                    && caster_exists
                    && (!npc_caster || !self.rules.b("Spells:NPCIgnoreBaseImmunity"))));
        if immune {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(SPELL_FAILURE, IMMUNE_STUN);
            }
            return;
        }
        let player = self.entity.clients.contains_key(&target);
        let resist = t.itembonuses.more.stun_resist
            + t.spellbonuses.more.stun_resist
            + if player {
                t.aabonuses.more.stun_resist
            } else {
                0
            };
        let shaken = resist > 0
            && self
                .zone
                .as_mut()
                .is_some_and(|z| z.spawns.random.int(0, 99) < resist);
        if shaken {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string(CHAT_STUN, SHAKE_OFF_STUN);
            }
            return;
        }
        let mut amount = amount;
        if self.entity.clients.contains_key(&caster) {
            let focus =
                i64::from(self.focus_effect(caster, crate::spell_mods::FocusKind::StunTime, spell));
            amount += amount * focus / 100;
        }
        // the immunity is settled above
        self.spell_stun(target, amount, i32::MAX, false);
    }

    /// `Mob::SetBodyType(new_body, overwrite_orig)`: a change to or from the Special (11) or 65+ body types
    /// sends the NPC's spawn again.
    pub(crate) fn set_body_type(&mut self, id: u16, new_body: u8, overwrite_orig: bool) {
        let Some(m) = self.mob_mut(id) else { return };
        let respawn = m.bodytype == 11 || m.bodytype >= 65 || new_body == 11 || new_body >= 65;
        if overwrite_orig {
            m.orig_bodytype = new_body;
        }
        m.bodytype = new_body;
        if !respawn {
            return;
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if !n.spawned {
            return;
        }
        let spawn = n.create_spawn_packet(&self.rules);
        let delete = crate::structs::emu::DeleteSpawn_Struct {
            spawn_id: u32::from(id),
            Decay: 1,
        };
        self.entity.queue_clients(
            Some(id),
            false,
            eq_rof2::ops::OP_DeleteSpawn,
            crate::pod::bytes(&delete),
        );
        self.entity.queue_clients(
            Some(id),
            false,
            eq_rof2::ops::OP_NewSpawn,
            crate::pod::bytes(&spawn),
        );
    }

    /// `Mob::TrySkillProc`: the spells of `SE_SkillProcAttempt` / `SE_SkillProcSuccess` buffs name a proc spell
    /// (base value), its chance in percent of the skill proc chance (limit value) and the skill
    /// (`SE_LimitToSkill`) it follows; one proc per call. Kept: the `LimitToSkill[skill]` gate of the bonuses
    /// is the proc spell's own limit here. The item ones (worn and focus spells) are walked like the buffs'. The AA ones are: up to four
    /// ranks with the effect, tried over every rank's effects in order (the C++ does not look at the proc's own
    /// rank), once per rank, if some AA limits to `skill`. No spell and no rank is `Mob::HasSkillProcs` /
    /// `Mob::HasSkillProcSuccess` false; the chance is `Mob::GetSkillProcChances`.
    pub(crate) async fn try_skill_proc(
        &mut self,
        id: u16,
        on: u16,
        skill: i32,
        reuse_ms: u32,
        success: bool,
        hand: i32,
    ) {
        Box::pin(self.try_skill_proc_chance_of(id, on, skill, reuse_ms, success, hand, id)).await;
    }

    /// `Mob::TrySkillProc` with the chance (`GetSkillProcChances`) taken from the weapon of `chance_of`: the
    /// owner for an attack, the attacker for a defensive skill proc (`IsDefensive`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn try_skill_proc_chance_of(
        &mut self,
        id: u16,
        on: u16,
        skill: i32,
        reuse_ms: u32,
        success: bool,
        hand: i32,
        chance_of: u16,
    ) {
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        let list = if success {
            m.buffs.stats.skill_proc_success
        } else {
            m.buffs.stats.skill_proc
        };
        // the AA ranks with the effect (MAX_SKILL_PROCS, 4, of them; each is held once)
        let (aa_effects, aa_slots) = self.aa_skill_proc_effects(id, success);
        let item_slots = self.item_skill_procs(id, success);
        if list.iter().all(|&s| s == 0) && item_slots.iter().all(|&s| s == 0) && aa_slots == 0 {
            return;
        }
        // `if (!on || on->HasDied()) return` (attack.cpp:5978)
        if self.has_died(on) {
            return;
        }
        let per_minute = self.rules.r("Combat:AvgProcsPerMinute");
        let chance = if reuse_ms == 0 && hand != 0 {
            let mut c = self.weapon_speed(chance_of, hand) as f32 * per_minute / 60000.0;
            if hand == crate::procs::SLOT_SECONDARY {
                c /= 2.0;
            }
            c
        } else {
            reuse_ms as f32 * per_minute / 60000.0
        };
        self.skill_proc_spells(id, on, skill, chance, list, true)
            .await;
        // itembonuses: the same walk over the worn effect spells (no num hit is spent)
        let items = self.item_skill_procs(id, success);
        self.skill_proc_spells(id, on, skill, chance, items, false)
            .await;
        // the AA skill procs (`aabonuses.SkillProc[i]` is a rank id, the ranks are read again for the effects)
        if aa_slots > 0
            && aa_effects
                .iter()
                .any(|&(e, b, _)| e == 428 && b == skill && b <= 77)
        {
            'slots: for _ in 0..aa_slots {
                let (mut proc_spell, mut proc_mod) = (0i32, 0.0f32);
                for &(e, base, limit) in &aa_effects {
                    match e {
                        427 | 429 => {
                            proc_spell = base;
                            proc_mod = limit as f32;
                        }
                        428 if base <= 77 => {
                            if base == skill
                                && self.valid_spell(proc_spell)
                                && self.proc_roll(chance * (proc_mod / 100.0))
                            {
                                Box::pin(self.exec_weapon_proc(id, proc_spell as u16, on)).await;
                                break 'slots;
                            }
                        }
                        _ => {
                            proc_spell = 0;
                            proc_mod = 0.0;
                        }
                    }
                }
            }
        }
    }

    /// One of the spell lists of `Mob::TrySkillProc` (`spellbonuses` or `itembonuses` `SkillProc[i]` /
    /// `SkillProcSuccess[i]`): each spell names a proc spell (base value) and its percent of the skill proc
    /// chance (limit value) before the `SE_LimitToSkill` that picks the skill; one proc per list.
    /// `spend` is the `CheckNumHitsRemaining(OffensiveSpellProcs)` of the buffs (the items have none).
    fn skill_proc_spells(
        &mut self,
        id: u16,
        on: u16,
        skill: i32,
        chance: f32,
        list: [u32; 4],
        spend: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        // boxed as a `Send` future: the proc cast comes back to the skill procs, which overflows the auto trait
        Box::pin(async move {
            for base in list {
                let Some(sp) = self.spells.get(base as u16).cloned() else {
                    continue;
                };
                let (mut proc_spell, mut proc_mod) = (0i32, 0.0f32);
                for i in 0..sp.formula.effect_id.len() {
                    match sp.formula.effect_id[i] {
                        427 | 429 => {
                            proc_spell = sp.formula.base_value[i];
                            proc_mod = sp.limit_value[i] as f32;
                        }
                        428 if sp.formula.base_value[i] <= 77 => {
                            if sp.formula.base_value[i] == skill
                                && self.valid_spell(proc_spell)
                                && self.proc_roll(chance * (proc_mod / 100.0))
                            {
                                Box::pin(self.exec_weapon_proc(id, proc_spell as u16, on)).await;
                                if spend {
                                    self.check_numhits_of(id, base as u16, NUMHIT_OFFENSIVE_PROCS);
                                }
                                return;
                            }
                        }
                        _ => {
                            proc_spell = 0;
                            proc_mod = 0.0;
                        }
                    }
                }
            }
        })
    }

    /// `itembonuses.SkillProc[i]` / `SkillProcSuccess[i]`: the worn (and focus) item spells with SE_SkillProcAttempt
    /// (SE_SkillProcSuccess), each held once, at most `MAX_SKILL_PROCS` (4) of them.
    pub(crate) fn item_skill_procs(&self, id: u16, success: bool) -> [u32; 4] {
        let effect = if success { 429 } else { 427 };
        let mut out = [0u32; 4];
        let Some(c) = self.entity.clients.get(&id) else {
            return out;
        };
        for f in c
            .vitals
            .worn_all
            .iter()
            .filter(|f| f.id == effect && f.spell != 0)
        {
            let spell = u32::from(f.spell);
            if out.contains(&spell) {
                continue;
            }
            if let Some(slot) = out.iter_mut().find(|s| **s == 0) {
                *slot = spell;
            }
        }
        out
    }

    /// The effects of all the AA ranks of a client in order (base value, limit value) and how many ranks hold
    /// SE_SkillProcAttempt (427, or SE_SkillProcSuccess, 429, with `success`), at most `MAX_SKILL_PROCS` (4).
    fn aa_skill_proc_effects(&self, id: u16, success: bool) -> (Vec<(i32, i32, i32)>, usize) {
        let (Some(c), Some(z)) = (self.entity.clients.get(&id), self.zone.as_ref()) else {
            return (vec![], 0);
        };
        let proc_effect = if success { 429 } else { 427 };
        let (mut out, mut ranks) = (vec![], 0);
        for (&aa, &(points, _)) in &c.aa.ranks {
            let Some((_, rank)) = z.aa.ability_and_rank(aa, points as i32) else {
                continue;
            };
            out.extend(
                rank.effects
                    .iter()
                    .map(|e| (e.effect_id, e.base_value, e.limit_value)),
            );
            ranks += usize::from(rank.effects.iter().any(|e| e.effect_id == proc_effect));
        }
        (out, ranks.min(4))
    }

    /// `BuffFadeBySlot` -> SE_SetBodyType: the original body type comes back.
    pub(crate) fn rest_effects_faded(&mut self, id: u16, spell: &SpellData) {
        if spell.formula.effect_id.contains(&SE_SET_BODY_TYPE)
            && let Some(orig) = self.entity.mob_ref(id).map(|m| m.orig_bodytype)
        {
            self.set_body_type(id, orig, false);
        }
        // SE_Familiar (108) fades: the pet that spell made goes (`GetPetSpellID() == the buff's spell`)
        if spell.formula.effect_id.contains(&108)
            && let Some(pet) = self.pet_of(id)
            && let Some(n) = self.entity.npcs.get_mut(&pet)
            && n.pet.as_ref().is_some_and(|p| p.spell_id == spell.id)
        {
            n.p_depop = true;
        }
        // SE_EyeOfZomm fades: the eye goes
        if spell.formula.effect_id.contains(&67) {
            self.eye_of_zomm_faded(id);
        }
        // SE_BindSight fades: the client sees from its own place again
        if spell.formula.effect_id.contains(&73)
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.combat.bind_sight = None;
        }
    }

    /// SE_PercentalHeal (a percent of the target's maximum hit points, damage when negative, at most the
    /// max value) and SE_CompleteHeal (7500 times the effect value): the caster's healing or damage focus
    /// and criticals apply.
    pub(crate) async fn percental_heal_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        i: usize,
        amount: i64,
    ) {
        let caster_exists = self.entity.mob_ref(caster).is_some();
        let max = i64::from(spell.formula.max_value[i]);
        let val = if spell.formula.effect_id[i] == SE_COMPLETE_HEAL {
            let val = 7500 * amount;
            if caster_exists {
                self.act_spell_healing(caster, spell, val, target)
            } else {
                val
            }
        } else {
            let Some((_, max_hp)) = self.mob_hp(target) else {
                return;
            };
            let mut val = max_hp * i64::from(spell.formula.base_value[i]) / 100;
            if val < 0 {
                if max != 0 && -val > max {
                    val = -max;
                }
                if caster_exists {
                    val = self.act_spell_damage(caster, spell, val, target);
                }
            } else {
                if max != 0 && val > max {
                    val = max;
                }
                if caster_exists {
                    val = self.act_spell_healing(caster, spell, val, target);
                }
            }
            val
        };
        if val != 0 {
            self.spell_hit_points(caster, target, val, spell.id, false)
                .await;
        }
    }

    /// SE_Leap: the caster jumps to the spell's distance from the target of the effect when it is 10 to 75
    /// units away, in sight of the caster's own target (the effect also ends levitation). Kept: the C++ divides
    /// by a zero distance; the leap is skipped then.
    pub(crate) fn leap_effect(&mut self, caster: u16, target: u16, spell: &SpellData, i: usize) {
        self.buff_fade_by_effect(target, 57, None);
        let Some(caster_target) = self.mob_target(caster) else {
            return;
        };
        let (Some(from), Some(to), Some(aim)) = (
            self.combat_body(caster),
            self.combat_body(target),
            self.combat_body(caster_target),
        ) else {
            return;
        };
        let dist = ((to.pos[0] - from.pos[0]).powi(2)
            + (to.pos[1] - from.pos[1]).powi(2)
            + (to.pos[2] - from.pos[2]).powi(2))
        .sqrt();
        if dist <= 10.0 || dist >= 75.0 || !self.melee_los(from, aim) {
            return;
        }
        let value = spell.formula.base_value[i] as f32;
        let (xv, yv) = (to.pos[0] - from.pos[0], to.pos[1] - from.pos[1]);
        let hypot = (xv * xv + yv * yv).sqrt();
        if hypot == 0.0 {
            return;
        }
        let (x, y) = (
            to.pos[0] - xv / hypot * value,
            to.pos[1] - yv / hypot * value,
        );
        let ground = self.zone.as_ref().and_then(|z| {
            z.spawns
                .map
                .as_ref()
                .map(|m| m.find_best_z(&mut eq_map::Vec3::new(x, y, to.pos[2]), None))
        });
        let z = ground
            .filter(|&g| g != eq_map::BEST_Z_INVALID)
            .unwrap_or(to.pos[2]);
        let place = [x, y, z, to.pos[3]];
        if self.entity.clients.contains_key(&caster) {
            let (zone, instance) = self
                .zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id));
            self.move_pc(caster, zone, instance, place);
        } else {
            self.gm_move_npc(caster, place);
        }
    }

    /// The hit points of a client or an NPC set directly (`Mob::SetHP`), and the update sent.
    pub(crate) fn set_hp_and_send(&mut self, id: u16, hp: i64) {
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.set_hp_recorded(hp);
        } else if let Some(c) = self.entity.clients.get_mut(&id) {
            c.set_combat_hp(hp);
            c.send_hp_update(true);
        }
    }

    /// `Mob::TryDivineSave`: the chance of the AA, item and spell bonuses together avoids a death. The mob
    /// is left with 1 hit point, the divine save buffs fade, the saves' trigger spells and Touch of the Divine
    /// land on it.
    pub(crate) async fn try_divine_save(&mut self, id: u16) -> bool {
        let Some(m) = self.spell_mob(id) else {
            return false;
        };
        let chance = m.aabonuses.divine_save_chance[0]
            + m.itembonuses.divine_save_chance[0]
            + m.spellbonuses.divine_save_chance[0];
        if chance == 0 || !self.roll_percent(i64::from(chance)) {
            return false;
        }
        self.set_hp_and_send(id, 1);
        let triggers = [
            m.aabonuses.divine_save_chance[1],
            m.itembonuses.divine_save_chance[1],
            m.spellbonuses.divine_save_chance[1],
        ];
        // the effect fades first, so a trigger spell could apply it again
        self.buff_fade_by_effect(id, 232, None);
        for spell in triggers {
            if spell != 0 && self.valid_spell(spell) {
                Box::pin(self.spell_on_target(id, id, spell as u16)).await;
            }
        }
        Box::pin(self.spell_on_target(id, id, SPELL_TOUCH_OF_THE_DIVINE)).await;
        true
    }

    /// `Mob::TryDeathSave`: when a hit leaves the mob under 16% of its hit points a Death Pact (300 hit points)
    /// or Divine Intervention (8000, `Spells:DivineInterventionHeal`) buff may fire on a charisma based chance
    /// (at most 95%) and heal it; it is used up either way. Unfailing Divinity's second chance is the
    /// buff's `ExtraDIChance`, set from the caster when the buff lands.
    pub(crate) fn try_death_save(&mut self, id: u16) -> bool {
        let Some(m) = self.spell_mob(id) else {
            return false;
        };
        let [save_type, slot, min_level, bonus_heal] = m.spellbonuses.death_save;
        if save_type == 0 || slot < 0 {
            return false;
        }
        let slot = slot as usize;
        let ud = self
            .entity
            .mob_ref(id)
            .and_then(|e| e.buffs.slots.get(slot)?.as_ref())
            .map_or(0, |b| i64::from(b.row.ExtraDIChance));
        let chance =
            ((i64::from(m.cha) * i64::from(self.rules.i("Spells:DeathSaveCharismaMod")) + 1) / 10)
                .min(95);
        let (hp, max_hp) = self.mob_hp(id).unwrap_or((0, 0));
        let full = save_type == 2;
        let heal_of = |s: &Self| {
            let mut heal = if full {
                i64::from(s.rules.i("Spells:DivineInterventionHeal"))
            } else {
                300
            };
            if bonus_heal != 0 && i32::from(m.level) >= min_level {
                heal += i64::from(bonus_heal);
            }
            heal
        };
        let mut healed = None;
        if self.roll_percent(chance) {
            healed = Some(heal_of(self));
        } else if ud != 0 && self.roll_percent(chance) {
            healed = Some(heal_of(self) * ud / 100);
        }
        if let Some(heal) = healed {
            let heal = heal.min(max_hp - hp);
            self.set_hp_and_send(id, hp + heal);
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    CHAT_EMOTE,
                    &format!("The gods have healed you for {heal} points of damage."),
                );
            }
            if let Some(body) = self.combat_body(id) {
                let name = self.clean_name(id);
                let string = if full {
                    DIVINE_INTERVENTION
                } else {
                    DEATH_PACT
                };
                self.message_close_string(body, 200.0, CHAT_MELEE_CRIT, string, &[&name]);
            }
        }
        self.fade_spell_buff(id, slot);
        healed.is_some()
    }

    /// SE_Instant_Mana_Pct 522 / SE_Instant_Endurance_Pct 523 (ten thousandths of the maximum) and the tick of
    /// SE_Duration_Mana_Pct 525 / SE_Duration_Endurance_Pct 526 (percent): the base value's sign says give or
    /// take, the spell's max value caps it (endurance is a client's only).
    pub(crate) fn pct_resource_effect(&mut self, id: u16, effect: i32, base: i32, max: i32) {
        let (div, endurance) = match effect {
            522 => (10_000, false),
            523 => (10_000, true),
            525 => (100, false),
            _ => (100, true),
        };
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        if endurance && !self.entity.clients.contains_key(&id) {
            return;
        }
        let full = if endurance { m.max_end } else { m.max_mana };
        let mut amt = (full * i64::from(base) / div).abs();
        if max != 0 && amt > i64::from(max) {
            amt = i64::from(max);
        }
        let delta = if base < 0 { -amt } else { amt };
        if endurance {
            self.endurance_effect(id, delta);
        } else {
            self.mana_effect(id, delta);
        }
    }

    /// (`Mob::SetBottomRampageList` is the `top` false case)
    /// `Mob::SetTopRampageList` / `SetBottomRampageList`: on every NPC with the Rampage ability that has `id` on
    /// its hate list, `id` moves to the front or to the back of the rampage list (the C++ walks the mob's close
    /// mob list, here every NPC of the zone).
    pub(crate) fn set_rampage_list(&mut self, id: u16, top: bool) {
        for n in self.entity.npcs.values_mut() {
            if crate::combat_data::ability(&n.npc_type.special_abilities, 3).0 == 0
                || !n.combat.hate.contains(id)
            {
                continue;
            }
            if let Some(i) = n.combat.rampage.iter().position(|&r| r == id) {
                let e = n.combat.rampage.remove(i);
                if top {
                    n.combat.rampage.insert(0, e);
                } else {
                    n.combat.rampage.push(e);
                }
            }
        }
    }

    /// SE_Health_Transfer (509) on the target: the caster's maximum hit points times the limit value (per mille)
    /// hurt the target (a negative limit) or heal it.
    pub(crate) async fn health_transfer_effect(
        &mut self,
        caster: u16,
        target: u16,
        limit: i32,
        spell: u16,
    ) {
        let Some((_, max)) = self.mob_hp(caster) else {
            return;
        };
        let amt = (max * i64::from(limit) / 1000).abs();
        let signed = if limit < 0 { -amt } else { amt };
        Box::pin(self.spell_hit_points(caster, target, signed, spell, false)).await;
    }

    /// `Mob::ApplyHealthTransferDamage`: at the end of the cast the caster of a Health_Transfer spell pays its
    /// base value (per mille of the maximum hit points); at 0 or less it dies.
    pub(crate) async fn apply_health_transfer_damage(&mut self, caster: u16, spell: &SpellData) {
        for (i, &e) in spell.formula.effect_id.iter().enumerate() {
            if e != 509 {
                continue;
            }
            let Some((_, max)) = self.mob_hp(caster) else {
                return;
            };
            let new_hp = max - max * i64::from(spell.formula.base_value[i]) / 1000;
            if new_hp > 0 {
                self.set_hp_and_send(caster, new_hp);
            } else {
                // Mob::Kill
                let hp = self.mob_hp(caster).map_or(0, |(h, _)| h);
                Box::pin(self.apply_spell_damage(0, caster, hp.max(0) + 20, 0xFFFF, true)).await;
            }
        }
    }

    /// SE_ReclaimPet (68): the caster's own (not charmed) pet is released and the caster gets back 75 % of the
    /// pet spell's mana cost (`ImprovedReclaimEnergy`, SE 241, replaces the 75).
    pub(crate) fn reclaim_pet_effect(&mut self, caster: u16, target: u16) {
        let Some((spell, owner, charmed)) = self.entity.npcs.get(&target).and_then(|n| {
            let p = n.pet.as_ref()?;
            Some((
                p.spell_id,
                p.owner,
                p.pet_type == crate::pets::pet_type::CHARMED,
            ))
        }) else {
            return;
        };
        if owner != caster || charmed {
            return;
        }
        let (Some(entry), Some(mob)) = (self.spells.get(spell).cloned(), self.spell_mob(caster))
        else {
            return;
        };
        let Some(z) = self.zone.as_mut() else {
            return;
        };
        let cost = self
            .rules
            .f()
            .act_spell_cost(
                &mob,
                spell,
                &entry.formula,
                entry.formula.mana,
                false,
                &mut crate::combat::FormulaRandom(z.spawns.random.as_mut()),
            )
            .max(0);
        let improved = self.bonus_max(caster, 241);
        let improved = if improved == 0 { 75 } else { improved };
        self.mana_effect(caster, i64::from(cost * improved / 100));
        self.depop_pet_of(caster);
    }

    /// `Mob::SetMana(GetMana() + delta)` of a client or an NPC.
    pub(crate) fn mana_effect(&mut self, id: u16, delta: i64) {
        if self.entity.clients.contains_key(&id) {
            self.change_spell_mana(id, delta);
        } else if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.mana = n
                .mana
                .saturating_add(delta)
                .clamp(0, n.max_mana.max(n.mana));
        }
    }

    /// SE_AddHatePct and the tic of SE_AddHateOverTimePct: the caster's hate on the NPC changes by the
    /// percent of the spell's base value (at least 1).
    pub(crate) fn add_hate_pct(&mut self, caster: u16, target: u16, percent: i32) {
        let Some(n) = self.entity.npcs.get_mut(&target) else {
            return;
        };
        let hate = (n.combat.hate.hate_of(caster) * (100 + i64::from(percent)) / 100).max(1);
        n.combat.hate.set_amounts(caster, hate, 0);
    }

    /// `Mob::ResourceTap(damage, spell)` for the caster of a damage spell: a tenth of a percent of the damage
    /// (base value per 1000, at most the max value) goes back as hit points (or hurts at a negative base),
    /// mana or, for a client, endurance (the limit value picks which).
    pub(crate) async fn resource_tap(&mut self, caster: u16, damage: i64, spell: &SpellData) {
        let mut damage = damage;
        for i in 0..spell.formula.effect_id.len() {
            if spell.formula.effect_id[i] != SE_RESOURCE_TAP {
                continue;
            }
            damage = damage * i64::from(spell.formula.base_value[i]) / 1000;
            if damage == 0 {
                continue;
            }
            let max = i64::from(spell.formula.max_value[i]);
            if max != 0 && damage > max {
                damage = max;
            }
            match spell.limit_value[i] {
                0 if damage > 0 => {
                    self.spell_hit_points(caster, caster, damage, 0, false)
                        .await
                }
                0 => self.self_damage(caster, -damage).await,
                1 => self.mana_effect(caster, damage),
                2 => self.endurance_effect(caster, damage),
                _ => {}
            }
        }
    }

    /// The effects of worn (and focus) item spells resolved at the wearer's level: the ones
    /// `apply_spell_bonus` handles, and all of them.
    pub(crate) fn worn_fx_list(
        &mut self,
        mob: &eq_formulas::Mob,
        worn: &[(u16, u8, bool)],
    ) -> (Vec<crate::spell_bonuses::Fx>, Vec<crate::spell_bonuses::Fx>) {
        let mut fx = Vec::new();
        let mut all = Vec::new();
        for &(spell, level, additive) in worn {
            let Some(sp) = self.spells.get(spell).cloned() else {
                continue;
            };
            for i in 0..sp.formula.effect_id.len() {
                let effect = sp.formula.effect_id[i];
                if effect == 254 {
                    continue;
                }
                let Some(z) = self.zone.as_mut() else {
                    continue;
                };
                let value = self.rules.f().calc_spell_effect_value(
                    mob,
                    &self.rules.formula,
                    sp.id,
                    &sp.formula,
                    i as i32,
                    eq_formulas::spells::EffectArgs {
                        caster_level: i32::from(level),
                        // ApplySpellsBonuses' default (mob.h:353), no mod
                        instrument_mod: 10,
                        caster: None,
                        buff_caster: None,
                        ticsremaining: 0,
                    },
                    &mut crate::combat::FormulaRandom(z.spawns.random.as_mut()),
                );
                let one = crate::spell_bonuses::Fx {
                    id: effect,
                    value: value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                    limit: sp.limit_value[i],
                    base: sp.formula.base_value[i],
                    max: sp.formula.max_value[i],
                    spell: 0,
                    slot: -1,
                    additive,
                };
                if crate::spell_bonuses::handles(effect) {
                    fx.push(one.clone());
                }
                // `all` keeps the item spell (the item skill procs name it); `fx` is the bonus fold's
                all.push(crate::spell_bonuses::Fx {
                    spell: sp.id,
                    ..one
                });
            }
        }
        (fx, all)
    }

    /// The worn effects of a client's equipment (`AddItemBonuses`: `Worn.Effect` of type `ItemEffectWorn`)
    /// resolved into the effects `client_mob` folds into the item bonuses. Run at every equipment change,
    /// at zone-in, at every buff tic and at every cast (the C++ does it at every `CalcBonuses`).
    pub(crate) fn refresh_worn_fx(&mut self, id: u16) {
        self.refresh_worn_fx_list(id);
        // CalcBonuses' CalcSeeInvisibleLevel: the worn effects and the AAs may see invisible
        self.calc_invisible_levels(id);
    }

    fn refresh_worn_fx_list(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let calc = crate::bonuses::ItemBonuses::calc(c, &self.rules);
        let mut worn = calc.worn_effects;
        worn.extend(calc.focus_effects.iter().map(|&(s, l)| (s, l, false)));
        if worn == c.vitals.worn_key {
            return;
        }
        let Some(mob) = self.spell_mob(id) else {
            return;
        };
        let (fx, all) = self.worn_fx_list(&mob, &worn);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.vitals.worn_key = worn;
            c.vitals.worn_fx = fx;
            c.vitals.worn_all = all;
            // `Client::CalcBonuses` applies the worn effects with the item bonuses, before it calculates the maximums
            // (bonuses.cpp:64 to 96): a worn effect of hit points, mana or endurance counts at once, not at the next tick
            c.calc_max_values(&self.combat_data, &self.rules);
        }
    }

    /// `Mob::CastOnNumHitFade(spell_id)`: every SE_CastonNumHitFade of the spent buff casts its spell on the
    /// buffed mob. The cast waits for the next spell pass (`flush_fade_casts`) like the other fade casts.
    pub(crate) fn cast_on_num_hit_fade(&mut self, id: u16, spell: u16) {
        let Some(sp) = self.spells.get(spell) else {
            return;
        };
        let casts: Vec<u16> = (0..sp.formula.effect_id.len())
            .filter(|&i| sp.formula.effect_id[i] == SE_CAST_ON_NUM_HIT_FADE)
            .filter(|&i| self.valid_spell(sp.formula.base_value[i]))
            .map(|i| sp.formula.base_value[i] as u16)
            .collect();
        for cast in casts {
            self.fade_casts.push((id, cast));
        }
    }

    /// The buff in `slot` is used up by its hit count: `CastOnNumHitFade`, then the fade.
    pub(crate) fn num_hits_spent(&mut self, id: u16, slot: usize) {
        let spell = self
            .entity
            .mob_ref(id)
            .and_then(|m| m.buffs.slots.get(slot)?.as_ref())
            .map(|b| b.row.spell_id);
        if let Some(spell) = spell {
            self.cast_on_num_hit_fade(id, spell);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::spell_effects::tests::{spell, zone_fixture};

    /// SE_SpinTarget stuns for the effect value up to its max level (the NPC fixture is level 10).
    #[tokio::test]
    async fn spin_target_stuns_up_to_its_max_level() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let mut spin = spell(300, 64, 3000, 0, true);
        spin.formula.max_value[0] = 9;
        s.land_spell(caster, npc, &mob, &spin).await;
        assert!(!s.entity.npcs.get_mut(&npc).unwrap().combat.stun.active());
        spin.formula.max_value[0] = 10;
        s.land_spell(caster, npc, &mob, &spin).await;
        assert!(s.entity.npcs.get_mut(&npc).unwrap().combat.stun.active());
    }

    /// spell_effects.cpp:741-746: a spell with no max level stuns up to Spells:BaseImmunityLevel.
    #[tokio::test]
    async fn the_base_immunity_level_rule_bounds_a_stun() {
        // the NPC fixture is level 10
        for (level, stunned) in [("9", false), ("10", true)] {
            let (mut s, client, npc) = zone_fixture();
            s.rules.set("Spells:BaseImmunityLevel", level);
            let mob = s.spell_mob(client).unwrap();
            let stun = spell(303, 21, 3000, 0, true);
            s.land_spell(client, npc, &mob, &stun).await;
            let got = s.entity.npcs.get_mut(&npc).unwrap().combat.stun.active();
            assert_eq!(got, stunned, "level {level}");
        }
    }

    /// SE_Stun: a player's stun above its max level tells the caster IMMUNE_STUN; an NPC's ignores the max level
    /// (Spells:NPCIgnoreBaseImmunity); a player whose StunResist wins the roll shakes it off (SHAKE_OFF_STUN).
    #[tokio::test]
    async fn stun_immunity_npc_casters_and_stun_resist() {
        let (mut s, client, npc) = zone_fixture();
        let mut stun = spell(303, 21, 3000, 0, true);
        stun.formula.max_value[0] = 9;
        let said = |s: &crate::Server| -> Vec<u32> {
            s.entity.clients[&client]
                .outbox
                .iter()
                .filter(|(o, p)| *o == eq_rof2::ops::OP_SimpleMessage && p.len() >= 4)
                .map(|(_, p)| u32::from_le_bytes(p[0..4].try_into().unwrap()))
                .collect()
        };
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.stun_effect(client, npc, &stun, 0, 3000);
        assert!(!s.entity.npcs[&npc].combat.stun.is_active());
        assert!(said(&s).contains(&241), "IMMUNE_STUN");
        // an NPC caster on a player above the max level
        s.entity.clients.get_mut(&client).unwrap().level = 20;
        s.stun_effect(npc, client, &stun, 0, 3000);
        assert!(s.entity.clients[&client].combat.stun.is_active());
        // a player that resists every stun
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .combat
            .stun
            .stop();
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .buffs
            .stats
            .more
            .stun_resist = 100;
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.stun_effect(npc, client, &stun, 0, 3000);
        assert!(!s.entity.clients[&client].combat.stun.is_active());
        assert!(said(&s).contains(&9077), "SHAKE_OFF_STUN");
    }

    /// SE_SetBodyType sets the body type, the fade puts the original back.
    #[tokio::test]
    async fn set_body_type_lasts_until_the_buff_fades() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let orig = s.entity.npcs[&npc].bodytype;
        let sp = spell(301, 367, 21, 100, true);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &mob, &sp).await;
        assert_eq!(s.entity.npcs[&npc].bodytype, 21);
        assert_eq!(s.entity.npcs[&npc].orig_bodytype, orig);
        s.fade_spell_buff(npc, 0);
        assert_eq!(s.entity.npcs[&npc].bodytype, orig);
        // overwriting the original sticks
        s.set_body_type(npc, 7, true);
        s.set_body_type(npc, 9, false);
        assert_eq!(s.entity.npcs[&npc].orig_bodytype, 7);
    }

    /// Harmony and Change Frenzy Radius buffs replace the NPC's aggro and assist range.
    #[tokio::test]
    async fn harmony_buffs_change_the_ranges_and_the_level_check() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let base = s.entity.npcs[&npc].aggro_range();
        let mut harmony = spell(302, 86, 25, 100, true);
        harmony.formula.effect_id[1] = 30;
        harmony.formula.formula[1] = 100;
        harmony.formula.base_value[1] = 15;
        harmony.formula.max_value[0] = 9;
        harmony.formula.max_value[1] = 9;
        s.spells.insert_for_test(harmony.clone());
        // the NPC is level 10: above the max level of the spell, so the client's cast does not land
        assert!(!s.harmony_level_check(&harmony, npc));
        assert!(s.harmony_blocks(caster, npc, &harmony));
        // Before, the cast itself went ahead and only the landing refused it
        let mut single = harmony.clone();
        single.formula.target_type = 5;
        assert!(s.target_restriction_fails(caster, npc, &single));
        s.land_spell(caster, npc, &mob, &harmony).await;
        assert!(s.entity.npcs[&npc].buffs.slots.iter().all(Option::is_none));
        harmony.formula.max_value = [0; 12];
        s.spells.insert_for_test(harmony.clone());
        assert!(s.harmony_level_check(&harmony, npc));
        single.formula.max_value = [0; 12];
        assert!(!s.target_restriction_fails(caster, npc, &single));
        s.land_spell(caster, npc, &mob, &harmony).await;
        let n = &s.entity.npcs[&npc];
        assert_eq!((n.assist_range(), n.aggro_range()), (25.0, 15.0));
        s.fade_spell_buff(npc, 0);
        assert_eq!(s.entity.npcs[&npc].assist_range(), base);
    }

    /// SE_Reflect: a reflectable nuke goes back at the caster for the reflect effectiveness of its base
    /// damage; a spell that is not reflectable lands.
    #[tokio::test]
    async fn reflect_sends_the_spell_back_at_the_caster() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        s.entity.clients.get_mut(&caster).unwrap().current_hp = 1000;
        s.entity.npcs.get_mut(&npc).unwrap().buffs.stats.reflect = [100, 0, 50];
        let mut nuke = spell(303, 0, -100, 0, true);
        nuke.formula.target_type = 5;
        nuke.reflectable = true;
        s.spells.insert_for_test(nuke.clone());
        s.land_spell(caster, npc, &mob, &nuke).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 100);
        assert_eq!(s.entity.clients[&caster].current_hp, 950);
        // not reflectable: the NPC takes it
        nuke.reflectable = false;
        s.land_spell(caster, npc, &mob, &nuke).await;
        assert!(s.entity.npcs.get(&npc).is_none_or(|n| n.current_hp < 100));
    }

    /// spells.cpp:4360-4385: Spells:ReflectType picks the spells a reflect can send back: 0 none, 1 single target
    /// player spells, 2 player spells, 3 single target spells, 4 all.
    #[tokio::test]
    async fn the_reflect_type_rule_picks_the_reflectable_spells() {
        // (single target, a player spell) x the rule
        let cases = [
            ((true, true), [false, true, true, true, true]),
            ((false, true), [false, false, true, false, true]),
            ((true, false), [false, false, false, true, true]),
            ((false, false), [false, false, false, false, true]),
        ];
        for ((single, player), expected) in cases {
            for (rule, reflected) in expected.into_iter().enumerate() {
                let (mut s, caster, npc) = zone_fixture();
                s.entity.npcs.get_mut(&npc).unwrap().buffs.stats.reflect = [100, 0, 50];
                s.rules.set("Spells:ReflectType", &rule.to_string());
                let mut nuke = spell(303, 0, -100, 0, true);
                nuke.formula.target_type = if single { 5 } else { 8 };
                nuke.formula.classes = [if player { 1 } else { 255 }; 16];
                nuke.reflectable = true;
                let got = s.try_reflect(caster, npc, &nuke).is_some();
                assert_eq!(
                    got, reflected,
                    "rule {rule}, single {single}, player {player}"
                );
            }
        }
    }

    /// `CastOnNumHitFade`: the spent buff's SE_CastonNumHitFade spell is queued on the buffed mob.
    #[tokio::test]
    async fn spent_hit_counts_cast_the_num_hit_fade_spell() {
        let (mut s, _caster, npc) = zone_fixture();
        let follow = spell(305, 0, 5, 0, false);
        s.spells.insert_for_test(follow);
        let sp = spell(304, 406, 305, 100, false);
        s.spells.insert_for_test(sp);
        s.cast_on_num_hit_fade(npc, 304);
        assert_eq!(s.fade_casts, vec![(npc, 305)]);
    }

    /// SE_NegateSpellEffect: a buff clears the spell bonus of the effect it names (and not the others).
    #[tokio::test]
    async fn negate_spell_effect_clears_the_named_bonus() {
        let (mut s, caster, _npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let strength = spell(400, 4, 10, 100, false);
        let dex = spell(402, 5, 7, 100, false);
        let mut negate = spell(401, 382, 1, 100, false);
        negate.limit_value[0] = 4;
        for sp in [&strength, &dex] {
            s.spells.insert_for_test(sp.clone());
            s.land_spell(caster, caster, &mob, sp).await;
        }
        assert_eq!(s.entity.clients[&caster].buffs.stats.str, 10);
        s.spells.insert_for_test(negate.clone());
        s.land_spell(caster, caster, &mob, &negate).await;
        let b = &s.entity.clients[&caster].buffs.stats;
        assert_eq!((b.str, b.dex), (0, 7));
        // an item-only negation does not touch the spell bonuses
        let mut item_only = negate.clone();
        item_only.id = 403;
        item_only.formula.base_value[0] = 2;
        s.spells.insert_for_test(item_only.clone());
        s.fade_spell_buff(caster, 2);
        s.land_spell(caster, caster, &mob, &item_only).await;
        assert_eq!(s.entity.clients[&caster].buffs.stats.str, 10);
    }

    /// `Client::CalcMR` and friends: the base of an unlisted race, the buffs, the cap (500 at level 10) and a
    /// raised cap (SE_RaiseStatCap, limit 7 is magic).
    #[tokio::test]
    async fn client_resists_use_the_base_the_buffs_and_the_caps() {
        let (mut s, caster, _npc) = zone_fixture();
        let m = s.spell_mob(caster).unwrap();
        assert_eq!(
            (m.mr, m.fr, m.cr, m.dr, m.pr, m.corrup),
            (20, 20, 25, 15, 15, 15)
        );
        let buff = spell(410, 50, 600, 100, false);
        s.spells.insert_for_test(buff.clone());
        s.land_spell(caster, caster, &m, &buff).await;
        assert_eq!(s.spell_mob(caster).unwrap().mr, 500);
        let mut cap = spell(411, 262, 100, 100, false);
        cap.limit_value[0] = 7;
        s.spells.insert_for_test(cap.clone());
        s.land_spell(caster, caster, &m, &cap).await;
        assert_eq!(s.spell_mob(caster).unwrap().mr, 600);
        let all = spell(412, 111, -50, 100, false);
        s.spells.insert_for_test(all.clone());
        s.land_spell(caster, caster, &m, &all).await;
        let m = s.spell_mob(caster).unwrap();
        assert_eq!((m.mr, m.fr, m.dr), (570, 1, 1));
    }

    /// Spells:AdditiveBonusWornType = 2: the same effect worn on two items adds up instead of the best winning.
    #[tokio::test]
    async fn additive_worn_bonus_rule_stacks_worn_effects() {
        use crate::item_instance::{ItemInstance, Serials};
        let (mut s, caster, _npc) = zone_fixture();
        s.spells.insert_for_test(spell(421, 158, 40, 0, false));
        s.entity.clients.get_mut(&caster).unwrap().pp.race = 1;
        for (id, slot) in [(9001, 13), (9002, 14)] {
            let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            d.ID = id;
            d.Slots = 0x7f_ffff;
            d.Races = 0xffff_ffff;
            d.Classes = 0xffff;
            (d.Worn.Effect, d.Worn.Type, d.Worn.Level) = (421, 2, 10);
            let inst = ItemInstance::new(std::sync::Arc::new(d), 0, &mut Serials::default());
            s.entity
                .clients
                .get_mut(&caster)
                .unwrap()
                .items
                .inv
                .put_item(slot, inst);
        }
        s.refresh_worn_fx(caster);
        assert_eq!(s.spell_mob(caster).unwrap().itembonuses.reflect[0], 40);
        s.rules.set("Spells:AdditiveBonusWornType", "2");
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .vitals
            .worn_key
            .clear();
        s.refresh_worn_fx(caster);
        assert_eq!(s.spell_mob(caster).unwrap().itembonuses.reflect[0], 80);
    }

    /// A worn effect that adds hit points is in the maximum when it is put on (`CalcBonuses` applies it before
    /// `CalcMaxHP`); the zone-in's first maximum, calculated before the worn effects were resolved, lacked it until the
    /// next tick.
    #[tokio::test]
    async fn a_worn_effect_of_hit_points_raises_the_maximum_at_once() {
        use crate::item_instance::{ItemInstance, Serials};
        let (mut s, caster, _npc) = zone_fixture();
        // SE_TotalHP
        s.spells.insert_for_test(spell(422, 69, 500, 0, false));
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9003;
        d.Slots = 0x7f_ffff;
        d.Races = 0xffff_ffff;
        d.Classes = 0xffff;
        (d.Worn.Effect, d.Worn.Type, d.Worn.Level) = (422, 2, 10);
        let inst = ItemInstance::new(std::sync::Arc::new(d), 0, &mut Serials::default());
        let (data, rules) = (s.combat_data.clone(), s.rules.clone());
        let c = s.entity.clients.get_mut(&caster).unwrap();
        c.pp.race = 1;
        c.calc_max_values(&data, &rules);
        let before = c.max_hp;
        c.items.inv.put_item(13, inst);
        s.refresh_worn_fx(caster);
        assert_eq!(s.entity.clients[&caster].max_hp, before + 500);
    }

    /// A worn effect (`ItemEffectWorn`) puts the effects of its spell into the item bonuses.
    #[tokio::test]
    async fn worn_effects_join_the_item_bonuses() {
        use crate::item_instance::{ItemInstance, Serials};
        let (mut s, caster, _npc) = zone_fixture();
        let strength = spell(420, 4, 15, 0, false);
        s.spells.insert_for_test(strength);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9000;
        d.Slots = 0x7f_ffff;
        d.Races = 0xffff_ffff;
        d.Classes = 0xffff;
        d.Worn.Effect = 420;
        d.Worn.Type = 2;
        d.Worn.Level = 10;
        let inst = ItemInstance::new(std::sync::Arc::new(d), 0, &mut Serials::default());
        s.entity.clients.get_mut(&caster).unwrap().pp.race = 1;
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .items
            .inv
            .put_item(13, inst);
        assert_eq!(s.spell_mob(caster).unwrap().itembonuses.str, 0);
        s.refresh_worn_fx(caster);
        assert_eq!(s.spell_mob(caster).unwrap().itembonuses.str, 15);
        // the item comes off
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .items
            .inv
            .pop_item(13);
        s.refresh_worn_fx(caster);
        assert_eq!(s.spell_mob(caster).unwrap().itembonuses.str, 0);
    }

    /// SE_ResourceTap: a part per thousand of the damage comes back as hit points (or mana with limit 1),
    /// at most the max value.
    #[tokio::test]
    async fn resource_tap_gives_back_a_share_of_the_damage() {
        let (mut s, _caster, npc) = zone_fixture();
        let mut tap = spell(430, 457, 500, 0, false);
        tap.formula.max_value[0] = 40;
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 10;
        s.resource_tap(npc, 100, &tap).await;
        // 50 percent of 100, cut to the max of 40
        assert_eq!(s.entity.npcs[&npc].current_hp, 50);
        tap.limit_value[0] = 1;
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.max_mana = 100;
            n.mana = 0;
        }
        s.resource_tap(npc, 20, &tap).await;
        assert_eq!(s.entity.npcs[&npc].mana, 10);
    }

    /// SE_AddHatePct: the caster's hate on the NPC changes by the percent (at least 1).
    #[tokio::test]
    async fn add_hate_pct_scales_the_hate_of_the_caster() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(caster, 200, 0);
        let up = spell(431, 455, 50, 0, true);
        s.land_spell(caster, npc, &mob, &up).await;
        assert_eq!(s.entity.npcs[&npc].combat.hate.hate_of(caster), 300);
        let down = spell(432, 455, -100, 0, true);
        s.land_spell(caster, npc, &mob, &down).await;
        assert_eq!(s.entity.npcs[&npc].combat.hate.hate_of(caster), 1);
    }

    /// SE_DistanceRemoval: a buff fades on a tic once its target is further than the base value from where it
    /// was hit.
    #[tokio::test]
    async fn distance_removal_fades_the_buff_when_the_target_walks_off() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let buff = spell(433, 441, 10, 100, true);
        s.spells.insert_for_test(buff.clone());
        s.land_spell(caster, npc, &mob, &buff).await;
        assert!(s.entity.npcs[&npc].buffs.stats.distance_removal);
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert!(s.entity.npcs[&npc].buffs.slots[0].is_some());
        s.entity.npcs.get_mut(&npc).unwrap().position[0] += 50.0;
        crate::timer::set_for_test(12002);
        s.process_spell_ticks().await;
        assert!(s.entity.npcs[&npc].buffs.slots[0].is_none());
    }

    /// SE_PercentalHeal heals a percent of the maximum (cut by the max value) or hurts, SE_CompleteHeal heals all.
    #[tokio::test]
    async fn percental_and_complete_heals() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 10;
        let mut pct = spell(440, 147, 50, 0, false);
        pct.formula.max_value[0] = 30;
        s.land_spell(caster, npc, &mob, &pct).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 40);
        let mut bite = spell(442, 147, -20, 0, true);
        bite.formula.target_type = 5;
        s.land_spell(caster, npc, &mob, &bite).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 20);
        let complete = spell(441, 101, 1, 0, false);
        s.land_spell(caster, npc, &mob, &complete).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 100);
    }

    /// SE_PercentXPIncrease raises the exp rate of the formulas (100 plus the best buff).
    #[tokio::test]
    async fn percent_xp_increase_sets_the_xp_rate() {
        let (mut s, caster, _npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        assert_eq!(mob.xp_rate, 100);
        let a = spell(450, 337, 25, 100, false);
        let b = spell(451, 337, 50, 100, false);
        for sp in [&a, &b] {
            s.spells.insert_for_test(sp.clone());
            s.land_spell(caster, caster, &mob, sp).await;
        }
        assert_eq!(s.spell_mob(caster).unwrap().xp_rate, 150);
    }

    /// SE_Leap: an NPC caster 50 units from its target of the effect lands 5 units away from it.
    #[tokio::test]
    async fn leap_moves_the_caster_next_to_the_target() {
        let (mut s, client, npc) = zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().position = [0.0; 4];
        s.entity.npcs.get_mut(&npc).unwrap().position = [50.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(client);
        let mob = s.spell_mob(npc).unwrap();
        let leap = spell(460, 384, 5, 0, true);
        s.land_spell(npc, client, &mob, &leap).await;
        let p = s.entity.npcs[&npc].position;
        assert_eq!((p[0].round(), p[1].round()), (5.0, 0.0));
    }

    /// SE_DivineSave turns a killing blow into 1 hit point and fades; SE_DelayDeath keeps a client above the
    /// death line; SE_DeathSave is used up when a hit takes the client under 16% of its hit points.
    #[tokio::test]
    async fn divine_save_delay_death_and_death_save() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        // a client with 20 of 100 hit points
        {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.max_hp = 100;
            c.set_combat_hp(20);
        }
        // delay death: -30 is not dead (the line is -11 - 100)
        let delay = spell(470, 328, 100, 100, false);
        s.spells.insert_for_test(delay.clone());
        s.land_spell(caster, caster, &mob, &delay).await;
        s.apply_spell_damage(npc, caster, 50, 0, false).await;
        assert!(!s.entity.clients[&caster].combat.dead);
        assert_eq!(s.entity.clients[&caster].combat_hp(), -30);
        s.fade_spell_buff(caster, 0);
        // divine save: a killing blow leaves 1 hit point and the buff goes
        let divine = spell(471, 232, 100, 100, false);
        s.spells.insert_for_test(divine.clone());
        s.land_spell(caster, caster, &mob, &divine).await;
        // (a landing buff recalculates the maximum, CalcBonuses: the test's 100 again)
        s.entity.clients.get_mut(&caster).unwrap().max_hp = 100;
        s.entity.clients.get_mut(&caster).unwrap().set_combat_hp(20);
        s.apply_spell_damage(npc, caster, 500, 0, false).await;
        assert!(!s.entity.clients[&caster].combat.dead);
        assert_eq!(s.entity.clients[&caster].combat_hp(), 1);
        assert!(
            s.entity.clients[&caster]
                .buffs
                .slots
                .iter()
                .all(Option::is_none)
        );
        // death save: 20% to 5%: the buff is spent (healed or not)
        let pact = spell(472, 150, 1, 100, false);
        s.spells.insert_for_test(pact.clone());
        s.land_spell(caster, caster, &mob, &pact).await;
        // (a landing buff recalculates the maximum, CalcBonuses: the test's 100 again)
        s.entity.clients.get_mut(&caster).unwrap().max_hp = 100;
        s.entity.clients.get_mut(&caster).unwrap().set_combat_hp(20);
        s.apply_spell_damage(npc, caster, 15, 0, false).await;
        assert!(
            s.entity.clients[&caster]
                .buffs
                .slots
                .iter()
                .all(Option::is_none)
        );
    }

    /// SE 123: a Screech 1 buff keeps a Screech -1 spell out of the buff slots (and the client is told).
    #[tokio::test]
    async fn a_screech_buff_blocks_a_screech_minus_one_spell() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(npc).unwrap();
        let immunity = spell(490, 123, 1, 100, false);
        let screech = spell(491, 123, -1, 100, false);
        for sp in [&immunity, &screech] {
            s.spells.insert_for_test(sp.clone());
        }
        // the client carries the Screech 1 buff; the second spell is refused
        s.land_spell(caster, caster, &mob, &immunity).await;
        let count = |s: &crate::Server| {
            s.entity.clients[&caster]
                .buffs
                .slots
                .iter()
                .flatten()
                .count()
        };
        assert_eq!(count(&s), 1);
        s.land_spell(npc, caster, &mob, &screech).await;
        assert_eq!(count(&s), 1);
    }

    /// `Mob::ResistSpell` runs for a spell with no resist type too, and its fear resistance roll comes before the type is
    /// looked at (spells.cpp:5336-5345): a fearless target resists a fear spell whatever its resist type. Before, a resist
    /// type NONE skipped the roll.
    #[tokio::test]
    async fn a_fearless_target_resists_a_fear_spell_with_no_resist_type() {
        for (fearless, resist_type, buffs) in [(false, 0, 1), (true, 0, 0), (true, 2, 0)] {
            let (mut s, caster, npc) = zone_fixture();
            let mob = s.spell_mob(caster).unwrap();
            let mut fear = spell(31200, 23, 1, 10, true);
            fear.formula.resist_type = resist_type;
            s.spells.insert_for_test(fear.clone());
            s.entity
                .npcs
                .get_mut(&npc)
                .unwrap()
                .mob
                .buffs
                .stats
                .fearless = fearless;
            s.land_spell(caster, npc, &mob, &fear).await;
            let n = s.entity.npcs[&npc].buffs.slots.iter().flatten().count();
            assert_eq!(n, buffs, "fearless {fearless} resist type {resist_type}");
        }
    }

    /// `SpellOnTarget` resists a detrimental spell on its own caster too (spells.cpp:4451 has no gate on the target): a caster with
    /// a resist-spell bonus of 100 resists its own nuke. Before, a spell on its caster skipped `ResistSpell`.
    #[tokio::test]
    async fn a_caster_can_resist_its_own_detrimental_spell() {
        for (chance, hp) in [(0, 15), (100, 20)] {
            let (mut s, caster, _npc) = zone_fixture();
            let mob = s.spell_mob(caster).unwrap();
            let mut nuke = spell(31201, 0, -5, 0, true);
            nuke.formula.resist_type = 2;
            s.spells.insert_for_test(nuke.clone());
            s.entity
                .clients
                .get_mut(&caster)
                .unwrap()
                .mob
                .buffs
                .stats
                .resist_spell_chance = chance;
            s.land_spell(caster, caster, &mob, &nuke).await;
            assert_eq!(
                s.entity.clients[&caster].current_hp, hp,
                "resist chance {chance}"
            );
        }
    }

    /// BreakSneakWhenCastOn and BreakFeignDeathWhenCastOn run for any client the resistable spell is cast on, its caster
    /// too (spells.cpp:4522-4537): a hidden caster that nukes itself stops hiding. Before, the caster was left out.
    #[tokio::test]
    async fn a_hostile_spell_on_its_own_caster_breaks_the_hide() {
        let (mut s, caster, _npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let nuke = spell(31202, 0, -5, 0, true);
        s.spells.insert_for_test(nuke.clone());
        s.entity.clients.get_mut(&caster).unwrap().combat.hidden = true;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.land_spell(caster, caster, &mob, &nuke).await;
        // the client is told to stop sneaking and hiding
        let told = s.entity.clients[&caster]
            .outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_CancelSneakHide);
        assert!(told);
    }

    /// A feigned caster that casts a hostile spell on itself stands up (BreakFeignDeathWhenCastOn, spells.cpp:4524 and 4536,
    /// has no gate on the caster). Before, the caster was left out.
    #[tokio::test]
    async fn a_hostile_spell_on_its_own_caster_breaks_feign_death() {
        let (mut s, caster, _npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let nuke = spell(31203, 0, -5, 0, true);
        s.spells.insert_for_test(nuke.clone());
        s.set_feigned(caster, true);
        assert!(s.is_feigned(caster));
        s.land_spell(caster, caster, &mob, &nuke).await;
        assert!(!s.is_feigned(caster));
    }

    /// A Harm Touch of a client under the Unholy Aura discipline resists as disease, but `ResistSpell` makes the switch after
    /// the rolls that a resist type NONE skips (spells.cpp:5363-5366): a target with a resist-spell bonus does not resist a
    /// Harm Touch with no resist type. Before, the type was switched first and the bonus roll ran.
    #[tokio::test]
    async fn the_unholy_aura_switches_a_harm_touch_to_disease_after_the_gated_rolls() {
        for aura in [false, true] {
            let (mut s, caster, npc) = zone_fixture();
            let mob = s.spell_mob(caster).unwrap();
            let mut ht = spell(crate::spells::SPELL_HARM_TOUCH, 0, -30, 0, true);
            ht.formula.resist_type = 0;
            s.spells.insert_for_test(ht.clone());
            s.entity
                .npcs
                .get_mut(&npc)
                .unwrap()
                .mob
                .buffs
                .stats
                .resist_spell_chance = 100;
            if aura {
                let b = s.buffs_mut(caster).unwrap();
                b.slots.resize_with(4, || None);
                b.slots[0] = Some(crate::buffs::Buff {
                    row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                        spell_id: 4520,
                        ticsremaining: 50,
                        ..Default::default()
                    },
                    caster,
                });
            }
            s.land_spell(caster, npc, &mob, &ht).await;
            assert_eq!(s.entity.npcs[&npc].current_hp, 70, "aura {aura}");
        }
    }

    /// The buff stacking blockers: a buff of a B stacker keeps an A stacker line out until its last tic.
    #[tokio::test]
    async fn stacker_buffs_block_the_line_below() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let b = spell(480, 447, 5, 100, false);
        let a = spell(481, 446, 3, 100, false);
        let other = spell(482, 4, 3, 100, false);
        for sp in [&b, &a, &other] {
            s.spells.insert_for_test(sp.clone());
        }
        s.land_spell(caster, npc, &mob, &b).await;
        s.land_spell(caster, npc, &mob, &a).await;
        let ids = |s: &crate::Server| -> Vec<u16> {
            s.entity.npcs[&npc]
                .buffs
                .slots
                .iter()
                .flatten()
                .map(|b| b.row.spell_id)
                .collect()
        };
        assert_eq!(ids(&s), vec![480]);
        s.land_spell(caster, npc, &mob, &other).await;
        assert_eq!(ids(&s), vec![480, 482]);
        // the last tic lets the line below in
        s.buffs_mut(npc).unwrap().slots[0]
            .as_mut()
            .unwrap()
            .row
            .ticsremaining = 1;
        s.land_spell(caster, npc, &mob, &a).await;
        assert!(ids(&s).contains(&481));
    }

    /// `ApplySpellsBonuses` has an instrument mod of 10: a worn spell of an instrument skill works. Before, it
    /// gave 0.
    #[tokio::test]
    async fn a_worn_spell_of_an_instrument_skill_is_not_zeroed() {
        use crate::item_instance::{ItemInstance, Serials};
        let (mut s, caster, _npc) = zone_fixture();
        // SE_TotalHP, percussion
        let mut song = spell(423, 69, 500, 0, false);
        song.formula.skill = 70;
        s.spells.insert_for_test(song);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9004;
        d.Slots = 0x7f_ffff;
        d.Races = 0xffff_ffff;
        d.Classes = 0xffff;
        (d.Worn.Effect, d.Worn.Type, d.Worn.Level) = (423, 2, 10);
        let inst = ItemInstance::new(std::sync::Arc::new(d), 0, &mut Serials::default());
        let (data, rules) = (s.combat_data.clone(), s.rules.clone());
        let c = s.entity.clients.get_mut(&caster).unwrap();
        c.pp.race = 1;
        c.calc_max_values(&data, &rules);
        let before = c.max_hp;
        c.items.inv.put_item(13, inst);
        s.refresh_worn_fx(caster);
        assert_eq!(s.entity.clients[&caster].max_hp, before + 500);
    }
}
