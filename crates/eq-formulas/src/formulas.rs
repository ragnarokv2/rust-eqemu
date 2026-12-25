use crate::combat::{self, ArmorPen, DamageHitInfo, DamageTable};
use crate::exp::{self, ExpShare, ExpZone, GroupMember, RaidMember, SplitTarget};
use crate::faction::{self, Faction, FactionMods, FactionTarget};
use crate::spells::{self, EffectArgs, EffectValue, ResistOptions, Spell};
use crate::stats::{self, BaseData, Pool};
use crate::{EqRandom, Mob, Rules, StatBonuses, mob};

/// Zone formulas from upstream EQEmu. Composed formulas dispatch through this trait,
/// so an override also applies when another formula calls it.
pub trait Formulas {
    type M: AsRef<Mob>;
    type R: AsRef<Rules>;

    // Classes
    /// `Mob::IsWarriorClass`
    fn is_warrior_class(&self, m: &Self::M, _r: &Self::R) -> bool {
        mob::is_warrior_class::<Self>(m)
    }

    /// `Mob::CanThisClassDoubleAttack`
    fn can_this_class_double_attack(&self, m: &Self::M) -> bool {
        mob::can_this_class_double_attack::<Self>(m)
    }

    /// `Mob::CanThisClassParry`
    fn can_this_class_parry(&self, m: &Self::M) -> bool {
        mob::can_this_class_parry::<Self>(m)
    }

    /// `Mob::CanThisClassDodge`
    fn can_this_class_dodge(&self, m: &Self::M) -> bool {
        mob::can_this_class_dodge::<Self>(m)
    }

    /// `Mob::CanThisClassRiposte`
    fn can_this_class_riposte(&self, m: &Self::M) -> bool {
        mob::can_this_class_riposte::<Self>(m)
    }

    /// `Mob::CanThisClassBlock`
    fn can_this_class_block(&self, m: &Self::M) -> bool {
        mob::can_this_class_block::<Self>(m)
    }

    /// `IsPlayerClass` (common/classes.cpp)
    fn is_player_class(&self, class_id: u8) -> bool {
        mob::is_player_class(class_id)
    }

    /// `GetPlayerClassBit` (common/classes.cpp)
    fn player_class_bit(&self, class_id: u8) -> u32 {
        mob::player_class_bit(self, class_id)
    }

    // Combat
    /// `Mob::GetMobFixedOffenseSkill`
    fn mob_fixed_offense_skill(&self, m: &Self::M) -> i32 {
        combat::mob_fixed_offense_skill::<Self>(m)
    }

    /// `Mob::GetMobFixedWeaponSkill`
    fn mob_fixed_weapon_skill(&self, m: &Self::M, r: &Self::R) -> i32 {
        combat::mob_fixed_weapon_skill::<Self>(m, r)
    }

    /// `Mob::compute_tohit`
    fn compute_tohit(&self, m: &Self::M, r: &Self::R, skillinuse: usize) -> i32 {
        combat::compute_tohit(self, m, r, skillinuse)
    }

    /// `Mob::GetTotalToHit`: -1 means always hit.
    fn total_to_hit(&self, m: &Self::M, r: &Self::R, s: usize, chance_mod: i32) -> i32 {
        combat::total_to_hit(self, m, r, s, chance_mod)
    }

    /// `Mob::compute_defense`
    fn compute_defense(&self, m: &Self::M, r: &Self::R) -> i32 {
        combat::compute_defense::<Self>(m, r)
    }

    /// `Mob::GetTotalDefense`: -1 means always avoid.
    fn total_defense(&self, m: &Self::M, r: &Self::R) -> i32 {
        combat::total_defense(self, m, r)
    }

    /// `Mob::CheckHitChance`; `m` is the defender. A Lua mod's `CheckHitChance` answers first (`LuaMod::CheckHitChance`).
    fn check_hit_chance(
        &self,
        m: &Self::M,
        r: &Self::R,
        _attacker: &Self::M,
        hit: &DamageHitInfo,
        rng: &mut dyn EqRandom,
    ) -> bool {
        let mobs = [("self", m.as_ref()), ("other", _attacker.as_ref())];
        if let Some(c) =
            r.as_ref()
                .mods
                .ignore("CheckHitChance", &mobs, &[], Some(&mut hit.clone()))
        {
            return c.flag.unwrap_or(false);
        }
        combat::check_hit_chance(self, m, r, _attacker, hit, rng)
    }

    /// `Mob::AvoidDamage`; `m` is the defender. True when the hit was avoided, with
    /// `hit.damage_done` set to the DMG_ code. `skill_up` is called where the C++ calls
    /// `Client::CheckIncreaseSkill` (clients only; skill-ups are not ported here).
    fn avoid_damage(
        &self,
        m: &Self::M,
        r: &Self::R,
        attacker: &mut Self::M,
        hit: &mut DamageHitInfo,
        rng: &mut dyn EqRandom,
        skill_up: &mut dyn FnMut(usize),
    ) -> bool {
        // LuaMod::AvoidDamage
        let mobs = [("self", m.as_ref()), ("other", attacker.as_ref())];
        if let Some(c) = r.as_ref().mods.ignore("AvoidDamage", &mobs, &[], Some(hit)) {
            return c.flag.unwrap_or(false);
        }
        combat::avoid_damage(self, m, r, attacker, hit, rng, skill_up)
    }

    /// `Mob::GetACSoftcap`
    fn get_ac_softcap(&self, m: &Self::M, _r: &Self::R) -> i32 {
        combat::get_ac_softcap::<Self>(m)
    }

    /// `Mob::GetSoftcapReturns`
    fn softcap_returns(&self, m: &Self::M, _r: &Self::R) -> f64 {
        combat::softcap_returns::<Self>(m)
    }

    /// `Mob::GetClassRaceACBonus`
    fn class_race_ac_bonus(&self, m: &Self::M, _r: &Self::R) -> i32 {
        combat::class_race_ac_bonus::<Self>(m)
    }

    /// `Mob::ACSum`
    fn ac_sum(&self, m: &Self::M, r: &Self::R, skip_caps: bool) -> i32 {
        combat::ac_sum(self, m, r, skip_caps)
    }

    /// `Mob::GetBestMeleeSkill`
    fn best_melee_skill(&self, m: &Self::M) -> i32 {
        combat::best_melee_skill::<Self>(m)
    }

    /// `Mob::offense`
    fn offense(&self, m: &Self::M, r: &Self::R, s: usize) -> i32 {
        combat::offense(self, m, r, s)
    }

    /// `Mob::RollD20`; `m` is the defender. Returns 0.1 to 2.0.
    fn roll_d20(&self, m: &Self::M, offense: i32, mitigation: i32, rng: &mut dyn EqRandom) -> f64 {
        combat::roll_d20::<Self>(m, offense, mitigation, rng)
    }

    /// `Mob::MeleeMitigation`; `m` is the defender. A Lua mod's `MeleeMitigation` runs first (`LuaMod::MeleeMitigation`).
    fn melee_mitigation(
        &self,
        m: &Self::M,
        r: &Self::R,
        attacker: &Self::M,
        hit: &mut DamageHitInfo,
        opts: Option<&ArmorPen>,
        rng: &mut dyn EqRandom,
    ) {
        let mobs = [("self", m.as_ref()), ("other", attacker.as_ref())];
        if r.as_ref()
            .mods
            .ignore("MeleeMitigation", &mobs, &[], Some(hit))
            .is_some()
        {
            return;
        }
        combat::melee_mitigation(self, m, r, attacker, hit, opts, rng)
    }

    /// `Mob::GetDamageTable`
    fn damage_table(&self, m: &Self::M, r: &Self::R) -> DamageTable {
        combat::damage_table(self, m, r)
    }

    /// `Mob::ApplyDamageTable`; `m` is the attacker. A Lua mod's `ApplyDamageTable` runs first (`LuaMod::ApplyDamageTable`).
    fn apply_damage_table(
        &self,
        m: &Self::M,
        r: &Self::R,
        hit: &mut DamageHitInfo,
        rng: &mut dyn EqRandom,
    ) {
        let mobs = [("self", m.as_ref())];
        if r.as_ref()
            .mods
            .ignore("ApplyDamageTable", &mobs, &[], Some(hit))
            .is_some()
        {
            return;
        }
        combat::apply_damage_table(self, m, r, hit, rng)
    }

    /// `Mob::GetCriticalChanceBonus`
    fn critical_chance_bonus(&self, m: &Self::M, s: usize) -> i32 {
        combat::critical_chance_bonus::<Self>(m, s)
    }

    /// `Mob::GetCritDmgMod` (without the pet owner, which only TryPetCriticalHit passes)
    fn crit_dmg_mod(&self, m: &Self::M, s: usize) -> i16 {
        combat::crit_dmg_mod::<Self>(m, s)
    }

    /// `Mob::GetMeleeDamageMod_SE`
    fn melee_damage_mod_se(&self, m: &Self::M, s: usize) -> i32 {
        combat::melee_damage_mod_se::<Self>(m, s)
    }

    /// `Mob::GetMeleeMinDamageMod_SE`
    fn melee_min_damage_mod_se(&self, m: &Self::M, s: usize) -> i32 {
        combat::melee_min_damage_mod_se::<Self>(m, s)
    }

    /// `Mob::GetSkillDmgAmt`
    fn skill_dmg_amt(&self, m: &Self::M, s: usize) -> i32 {
        combat::skill_dmg_amt::<Self>(m, s)
    }

    /// The bonus part of `Mob::GetSkillDmgTaken`
    fn skill_dmg_taken_se(&self, m: &Self::M, s: usize) -> i32 {
        combat::skill_dmg_taken_se::<Self>(m, s)
    }

    /// `Mob::ApplyMeleeDamageMods`
    fn apply_melee_damage_mods(&self, a: &Self::M, d: &Self::M, skill: usize, damage: &mut i64) {
        combat::apply_melee_damage_mods::<Self>(self, a, d, skill, damage)
    }

    /// `Mob::TryHeadShot`: the damage of a headshot, 0 for none.
    fn try_head_shot(
        &self,
        m: &Self::M,
        r: &Self::R,
        defender: &Self::M,
        s: usize,
        rng: &mut dyn EqRandom,
    ) -> i64 {
        combat::try_head_shot::<Self>(m, r, defender, s, rng)
    }

    /// `Mob::TryAssassinate`: the damage of an assassinate, 0 for none.
    fn try_assassinate(
        &self,
        m: &Self::M,
        r: &Self::R,
        defender: &Self::M,
        s: usize,
        rng: &mut dyn EqRandom,
    ) -> i64 {
        combat::try_assassinate::<Self>(m, r, defender, s, rng)
    }

    /// The archery and backstab parts of `Mob::CommonOutgoingHitSuccess`; returns `extra_mincap`.
    fn outgoing_archery_backstab(
        &self,
        m: &Self::M,
        r: &Self::R,
        defender: &Self::M,
        hit: &mut DamageHitInfo,
        rng: &mut dyn EqRandom,
    ) -> i64 {
        combat::outgoing_archery_backstab::<Self>(self, m, r, defender, hit, rng)
    }

    /// `Mob::GetCrippBlowChance`
    fn cripp_blow_chance(&self, m: &Self::M) -> i16 {
        combat::cripp_blow_chance::<Self>(m)
    }

    /// `Mob::TryFinishingBlow`: true when it fired, with `damage` replaced.
    fn try_finishing_blow(
        &self,
        m: &Self::M,
        r: &Self::R,
        defender: &Self::M,
        damage: &mut i64,
        rng: &mut dyn EqRandom,
    ) -> bool {
        combat::try_finishing_blow::<Self>(m, r, defender, damage, rng)
    }

    /// `Mob::TryCriticalHit`; `m` is the attacker. Returns the stun the C++ puts on the defender
    /// (`defender->Stun(ms)`), if any. A Lua mod's `TryCriticalHit` runs first (`LuaMod::TryCriticalHit`). The pet
    /// branch (`TryPetCriticalHit`) is not ported: callers must not pass a pet or swarm pet of a client/bot.
    fn try_critical_hit(
        &self,
        m: &Self::M,
        r: &Self::R,
        defender: &Self::M,
        hit: &mut DamageHitInfo,
        rng: &mut dyn EqRandom,
    ) -> Option<i32> {
        let mobs = [("self", m.as_ref()), ("other", defender.as_ref())];
        if r.as_ref()
            .mods
            .ignore("TryCriticalHit", &mobs, &[], Some(hit))
            .is_some()
        {
            return None;
        }
        combat::try_critical_hit(self, m, r, defender, hit, rng)
    }

    /// `Client::CheckDoubleAttack`
    fn client_check_double_attack(
        &self,
        m: &Self::M,
        _r: &Self::R,
        rng: &mut dyn EqRandom,
    ) -> bool {
        combat::client_check_double_attack::<Self>(m, rng)
    }

    /// `Client::CheckTripleAttack`. With `Combat:ClassicTripleAttack` the C++ reads an uninitialized
    /// chance unless the client is 60+ and its primary class is Warrior/Ranger/Monk/Berserker; Rust
    /// uses 0 (no triple attack) there.
    fn client_check_triple_attack(&self, m: &Self::M, r: &Self::R, rng: &mut dyn EqRandom) -> bool {
        combat::client_check_triple_attack::<Self>(m, r, rng)
    }

    /// `Mob::CheckDoubleAttack` (NPCs, pets, bots)
    fn check_double_attack(&self, m: &Self::M, rng: &mut dyn EqRandom) -> bool {
        combat::check_double_attack::<Self>(m, rng)
    }

    /// `Mob::CheckDualWield` (NPCs, pets, bots)
    fn check_dual_wield(&self, m: &Self::M, rng: &mut dyn EqRandom) -> bool {
        combat::check_dual_wield::<Self>(m, rng)
    }

    /// `Client::CheckDualWield`
    fn client_check_dual_wield(&self, m: &Self::M, rng: &mut dyn EqRandom) -> bool {
        combat::client_check_dual_wield::<Self>(m, rng)
    }

    /// `Mob::GetHaste` (NPCs, pets, bots, mercs). `owner_level` is the level of the pet's owner (or of
    /// the swarm pet's owner) when the C++ finds one.
    fn haste(&self, m: &Self::M, r: &Self::R, owner_level: Option<u8>) -> i32 {
        combat::haste::<Self>(m, r, owner_level)
    }

    /// `Client::CalcHaste`
    fn client_calc_haste(&self, m: &Self::M, r: &Self::R) -> i32 {
        combat::client_calc_haste::<Self>(m, r)
    }

    /// `Mob::CalcRecommendedLevelBonus` (zone/bonuses.cpp)
    fn calc_recommended_level_bonus(
        &self,
        current_level: u8,
        recommended_level: u8,
        base_stat: i32,
    ) -> i32 {
        combat::calc_recommended_level_bonus(current_level, recommended_level, base_stat)
    }

    // Experience
    /// `Client::GetEXPForLevel` (the Lua hook is not ported)
    fn exp_for_level(&self, m: &Self::M, r: &Self::R, check_level: u16) -> u32 {
        // LuaMod::GetEXPForLevel
        let nums = [("level", f64::from(check_level))];
        if let Some(c) =
            r.as_ref()
                .mods
                .ignore("GetEXPForLevel", &[("self", m.as_ref())], &nums, None)
        {
            return c.ret.unwrap_or(0.0) as u32;
        }
        exp::exp_for_level::<Self>(m, r, check_level)
    }

    /// `Client::CalcEXP`: exp for a kill of the client's own level (`EXP_FORMULA`) with modifiers.
    fn calc_exp(
        &self,
        m: &Self::M,
        r: &Self::R,
        z: &ExpZone,
        consider_level: u8,
        ignore_modifiers: bool,
    ) -> u64 {
        exp::calc_exp::<Self>(m, r, z, consider_level, ignore_modifiers)
    }

    /// `Client::GetRequiredAAExperience` (default path without the Lua hook).
    fn required_aa_experience(&self, m: &Self::M, r: &Self::R) -> u32 {
        // LuaMod::GetRequiredAAExperience
        let me = [("self", m.as_ref())];
        if let Some(c) = r
            .as_ref()
            .mods
            .ignore("GetRequiredAAExperience", &me, &[], None)
        {
            return c.ret.unwrap_or(0.0) as u32;
        }
        exp::required_aa_experience::<Self>(m, r)
    }

    /// `Client::CalculateNormalizedAAExp`
    fn calculate_normalized_aa_exp(
        &self,
        m: &Self::M,
        r: &Self::R,
        add_aaxp: u64,
        conlevel: u8,
        resexp: bool,
    ) -> u64 {
        exp::calculate_normalized_aa_exp(self, m, r, add_aaxp, conlevel, resexp)
    }

    /// `Client::CalculateStandardAAExp`
    fn calculate_standard_aa_exp(
        &self,
        m: &Self::M,
        r: &Self::R,
        z: &ExpZone,
        add_aaxp: u64,
        conlevel: u8,
        resexp: bool,
    ) -> u64 {
        exp::calculate_standard_aa_exp(self, m, r, z, add_aaxp, conlevel, resexp)
    }

    /// `Client::CalculateExp`: returns `(add_exp, add_aaxp)`. `add_exp` is the client's new total exp
    /// (`GetEXP() + gain`). Leadership exp (`CalculateLeadershipExp`) takes 20% when it is on
    /// (`ExpZone::leadership_on`); the zone adds the leadership exp itself.
    fn calculate_exp(
        &self,
        m: &Self::M,
        r: &Self::R,
        z: &ExpZone,
        in_add_exp: u64,
        conlevel: u8,
        resexp: bool,
    ) -> (u64, u64) {
        exp::calculate_exp(self, m, r, z, in_add_exp, conlevel, resexp)
    }

    /// `GetConLevelModifierPercent` (zone/exp.cpp)
    fn con_level_modifier_percent(&self, r: &Self::R, conlevel: u32) -> f32 {
        exp::con_level_modifier_percent::<Self>(r, conlevel)
    }

    /// `Mob::GetLevelCon(mylevel, other)`
    fn level_con(&self, r: &Self::R, mylevel: u8, other: u8) -> u32 {
        exp::level_con::<Self>(r, mylevel, other)
    }

    /// `ScaleAAXPBasedOnCurrentAATotal` (modern AA scaling).
    fn scale_aa_xp_based_on_current_aa_total(
        &self,
        _m: &Self::M,
        r: &Self::R,
        earned_aa: i32,
        add_aaxp: u64,
    ) -> u64 {
        exp::scale_aa_xp_based_on_current_aa_total::<Self>(r, earned_aa, add_aaxp)
    }

    /// `Group::SplitExp`: the `AddEXP(exp, con)` each member gets. `count` is `GroupCount()`,
    /// `highest` is `GetHighestLevel()`.
    fn group_split_exp(
        &self,
        r: &Self::R,
        exp: u64,
        members: &[Option<GroupMember>],
        count: u32,
        highest: u8,
        other: SplitTarget,
    ) -> Vec<ExpShare> {
        exp::group_split_exp(self, r, exp, members, count, highest, other)
    }

    /// `Raid::SplitExp`: the `AddEXP(exp, con)` each member gets. `count` is `RaidCount()`.
    fn raid_split_exp(
        &self,
        r: &Self::R,
        exp: u64,
        members: &[Option<RaidMember>],
        count: u32,
        highest: u8,
        other: SplitTarget,
    ) -> Vec<ExpShare> {
        exp::raid_split_exp(self, r, exp, members, count, highest, other)
    }

    /// `Client::GetExperienceForKill` (the Lua hook is not ported): `EXP_FORMULA` at the NPC's level
    /// times its `GetKillExpMod()`. Only NPCs give exp.
    fn experience_for_kill(&self, against: Option<&Self::M>) -> u64 {
        exp::experience_for_kill::<Self>(against)
    }

    // Faction
    /// `Client::GetFactionLevel`.
    /// `m` is the client, `char_faction` its `GetCharacterFactionLevel(faction_id)`.
    #[allow(clippy::too_many_arguments)]
    fn faction_level(
        &self,
        m: &Self::M,
        r: &Self::R,
        char_id: u32,
        race: u32,
        player_class: u32,
        deity: u32,
        faction_id: i32,
        faction: Option<&Faction>,
        target: Option<FactionTarget<'_, Self::M>>,
        zone_can_do_combat: bool,
    ) -> i32 {
        faction::faction_level(
            self,
            m,
            r,
            char_id,
            race,
            player_class,
            deity,
            faction_id,
            faction,
            target,
            zone_can_do_combat,
        )
    }

    /// `Client::UpdatePersonalFaction`: the new value, and whether the C++ writes it to the database.
    fn update_personal_faction(
        &self,
        m: &Self::M,
        npc_value: i32,
        current: i32,
        min: i32,
        max: i32,
        rng: &mut dyn EqRandom,
    ) -> (i32, bool) {
        faction::update_personal_faction::<Self>(m, npc_value, current, min, max, rng)
    }

    /// `Client::GetModCharacterFactionLevel`: personal value plus base and race/class/deity mods and
    /// the faction bonuses (`faction` as in [`faction_data`]).
    fn mod_character_faction_level(&self, m: &Self::M, faction: Option<&Faction>) -> i32 {
        faction::mod_character_faction_level(self, m, faction)
    }

    /// `CalculateFaction`
    fn calculate_faction(
        &self,
        r: &Self::R,
        fm: Option<&FactionMods>,
        character_value: i32,
    ) -> i32 {
        faction::calculate_faction::<Self>(r, fm, character_value)
    }

    /// `IsOfEqualRace`
    fn is_of_equal_race(&self, r1: i32, r2: i32) -> bool {
        faction::is_of_equal_race(r1, r2)
    }

    /// `IsOfIndiffRace`
    fn is_of_indiff_race(&self, r1: i32, r2: i32) -> bool {
        faction::is_of_indiff_race(r1, r2)
    }

    /// `ZoneDatabase::GetFactionData`. `faction` is `faction_array[faction_id]`: `None` when the id is
    /// out of range or has no record (the C++ returns false).
    fn faction_data(
        &self,
        faction: Option<&Faction>,
        class_mod: u32,
        race_mod: u32,
        deity_mod: u32,
    ) -> Option<FactionMods> {
        faction::faction_data(faction, class_mod, race_mod, deity_mod)
    }

    /// `Mob::GetSpecialFactionCon`. `me` and `other` are already `GetOwnerOrSelf()`; `None` other is
    /// a null `iOther`.
    fn special_faction_con(&self, me: &Self::M, other: Option<&Self::M>) -> i32 {
        faction::special_faction_con::<Self>(me, other)
    }

    // Spells
    /// `Mob::CalcSpellEffectValue_formula` (the Lua hook is not ported). `s` is `spells[spell_id]`.
    #[allow(clippy::too_many_arguments)]
    fn calc_spell_effect_value_formula(
        &self,
        m: &Self::M,
        formula: u32,
        base_value: i64,
        max_value: i64,
        caster_level: i32,
        s: &Spell,
        ticsremaining: i32,
        rng: &mut dyn EqRandom,
    ) -> EffectValue {
        spells::calc_spell_effect_value_formula(
            self,
            m,
            formula,
            base_value,
            max_value,
            caster_level,
            s,
            ticsremaining,
            rng,
        )
    }

    /// `Mob::CalcSpellEffectValue`
    #[expect(
        clippy::too_many_arguments,
        reason = "preserves the C++ inputs and the rule and RNG context"
    )]
    fn calc_spell_effect_value(
        &self,
        m: &Self::M,
        _r: &Self::R,
        spell_id: u16,
        s: &Spell,
        effect_id: i32,
        a: EffectArgs<'_, Self::M>,
        rng: &mut dyn EqRandom,
    ) -> i64 {
        spells::calc_spell_effect_value(self, m, _r, spell_id, s, effect_id, a, rng)
    }

    /// `Mob::GetResist`
    fn get_resist(&self, m: &Self::M, resist_type: u8) -> i32 {
        spells::get_resist::<Self>(m, resist_type)
    }

    /// `Mob::CalcResistChanceBonus`
    fn calc_resist_chance_bonus(&self, m: &Self::M) -> i16 {
        spells::calc_resist_chance_bonus::<Self>(m)
    }

    /// `Mob::CalcFearResistChance`
    fn calc_fear_resist_chance(&self, m: &Self::M) -> i16 {
        spells::calc_fear_resist_chance::<Self>(m)
    }

    /// `Mob::TrySpellEffectResist`
    fn try_spell_effect_resist(
        &self,
        m: &Self::M,
        spell_id: u16,
        s: &Spell,
        rng: &mut dyn EqRandom,
    ) -> bool {
        spells::try_spell_effect_resist(self, m, spell_id, s, rng)
    }

    /// `Mob::ResistSpell`; `m` is the target. Returns the effectiveness, 0 (resisted) to 100.
    /// `caster_owner` / `own_owner` are `GetOwner()` of the caster and of the target. The C++
    /// `Message` calls are not ported.
    #[allow(clippy::too_many_arguments)]
    fn resist_spell(
        &self,
        m: &Self::M,
        r: &Self::R,
        resist_type: u8,
        spell_id: u16,
        s: &Spell,
        caster: Option<&Self::M>,
        own_owner: Option<&Self::M>,
        o: ResistOptions,
        rng: &mut dyn EqRandom,
    ) -> f32 {
        let stock = spells::resist_spell(
            self,
            m,
            r,
            resist_type,
            spell_id,
            s,
            caster,
            own_owner,
            o,
            rng,
        );
        // ADR 0006: after the stock roll, so its draws stay; without a caster there is nothing to resist
        let (mods, Some(caster)) = (&r.as_ref().mods, caster) else {
            return stock;
        };
        mods.ignore(
            "ResistSpell",
            &[("self", m.as_ref()), ("other", caster.as_ref())],
            &[
                ("spell_id", f64::from(spell_id)),
                ("resist_type", f64::from(resist_type)),
                ("effectiveness", f64::from(stock)),
            ],
            None,
        )
        .and_then(|c| c.ret)
        .map_or(stock, |v| v as f32)
    }

    /// `Mob::GetSpecializeSkillValue`
    fn specialize_skill_value(&self, m: &Self::M, s: &Spell) -> u16 {
        spells::specialize_skill_value::<Self>(m, s)
    }

    /// `Mob::GetActSpellCost`. `full_focus_buff`: one of the caster's buffs has SE_ReduceManaCost and
    /// `CalcFocusEffect(focusManaCost, buff, spell) == 100` (the C++ loop over the buff slots).
    fn act_spell_cost(
        &self,
        m: &Self::M,
        spell_id: u16,
        s: &Spell,
        cost: i32,
        full_focus_buff: bool,
        rng: &mut dyn EqRandom,
    ) -> i32 {
        spells::act_spell_cost(self, m, spell_id, s, cost, full_focus_buff, rng)
    }

    /// `Mob::GetActSpellDuration`
    fn act_spell_duration(&self, m: &Self::M, spell_id: u16, s: &Spell, duration: i32) -> i32 {
        spells::act_spell_duration(self, m, spell_id, s, duration)
    }

    /// `Mob::GetActSpellCasttime`
    fn act_spell_casttime(&self, m: &Self::M, _r: &Self::R, s: &Spell, casttime: i32) -> i32 {
        spells::act_spell_casttime::<Self>(m, s, casttime)
    }

    /// `Mob::GetActSpellRange`
    fn act_spell_range(&self, m: &Self::M, range: f32) -> f32 {
        spells::act_spell_range::<Self>(m, range)
    }

    /// `IsValidSpell(id)` for a record the caller looked up (`id < SPDAT_RECORDS`).
    fn is_valid_spell(&self, id: u16, s: &Spell) -> bool {
        spells::is_valid_spell(id, s)
    }

    /// `IsEffectInSpell`
    fn is_effect_in_spell(&self, id: u16, s: &Spell, effect: i32) -> bool {
        spells::is_effect_in_spell(self, id, s, effect)
    }

    /// `IsBlankSpellEffect`
    fn is_blank_spell_effect(&self, id: u16, s: &Spell, i: usize) -> bool {
        spells::is_blank_spell_effect(self, id, s, i)
    }

    /// `IsInstrumentModifierAppliedToSpellEffect`
    fn is_instrument_modifier_applied(&self, id: u16, s: &Spell, effect: i32) -> bool {
        spells::is_instrument_modifier_applied(self, id, s, effect)
    }

    /// `IsLifetapSpell`
    fn is_lifetap_spell(&self, id: u16, s: &Spell) -> bool {
        spells::is_lifetap_spell(self, id, s)
    }

    /// `IsDamageSpell`
    fn is_damage_spell(&self, id: u16, s: &Spell) -> bool {
        spells::is_damage_spell(self, id, s)
    }

    /// `IsPartialResistableSpell`: decided by the first non-blank effect.
    fn is_partial_resistable_spell(&self, id: u16, s: &Spell) -> bool {
        spells::is_partial_resistable_spell(self, id, s)
    }

    /// `IsDispelSpell`
    fn is_dispel_spell(&self, id: u16, s: &Spell) -> bool {
        spells::is_dispel_spell(self, id, s)
    }

    /// `IsFearSpell`
    fn is_fear_spell(&self, id: u16, s: &Spell) -> bool {
        spells::is_fear_spell(self, id, s)
    }

    /// `IsHarmonySpell`
    fn is_harmony_spell(&self, id: u16, s: &Spell) -> bool {
        spells::is_harmony_spell(self, id, s)
    }

    /// `IsHarmTouchSpell`
    fn is_harm_touch_spell(&self, id: u16) -> bool {
        spells::is_harm_touch_spell(id)
    }

    /// `IsResurrectionSicknessSpell`
    fn is_resurrection_sickness_spell(&self, id: u16) -> bool {
        spells::is_resurrection_sickness_spell(id)
    }

    /// `IsDiscipline`
    fn is_discipline(&self, id: u16, s: &Spell) -> bool {
        spells::is_discipline(self, id, s)
    }

    /// `IsPureNukeSpell`
    fn is_pure_nuke_spell(&self, id: u16, s: &Spell) -> bool {
        spells::is_pure_nuke_spell(self, id, s)
    }

    /// `EQ::skills::IsBardInstrumentSkill` (brass, singing, stringed, wind, percussion)
    fn is_bard_instrument_skill(&self, skill: i32) -> bool {
        spells::is_bard_instrument_skill(skill)
    }

    /// `CalcBuffDuration_formula` (zone/spells.cpp)
    fn calc_buff_duration_formula(&self, level: i32, formula: i32, duration: i32) -> i32 {
        spells::calc_buff_duration_formula(level, formula, duration)
    }

    /// `Mob::CalcBuffDuration`. (The C++ substitutes one mob for the other when either is null.)
    fn calc_buff_duration(
        &self,
        r: &Self::R,
        spell_id: u16,
        s: &Spell,
        caster: &Self::M,
        target: &Self::M,
        caster_level_override: i32,
    ) -> i32 {
        spells::calc_buff_duration(self, r, spell_id, s, caster, target, caster_level_override)
    }

    /// `Mob::ResistPhysical`
    fn resist_physical(&self, level_diff: i32, caster_level: u8) -> i32 {
        spells::resist_physical(level_diff, caster_level)
    }

    /// `Mob::GetExtraSpellAmt` (item spell damage / heal amount scaled by cast time)
    fn extra_spell_amt(
        &self,
        r: &Self::R,
        s: &Spell,
        extra_spell_amt: i64,
        base_spell_dmg: i64,
    ) -> i64 {
        spells::extra_spell_amt::<Self>(r, s, extra_spell_amt, base_spell_dmg)
    }

    // Stats
    /// `Client::GetMaxStat`
    fn max_stat(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::max_stat::<Self>(m, r)
    }

    /// `Client::GetMaxResist`
    fn max_resist(&self, m: &Self::M) -> i32 {
        stats::max_resist::<Self>(m)
    }

    /// `Client::GetMaxSTR`
    fn max_str(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::max_str(self, m, r)
    }

    /// `Client::GetMaxSTA`
    fn max_sta(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::max_sta(self, m, r)
    }

    /// `Client::GetMaxDEX`
    fn max_dex(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::max_dex(self, m, r)
    }

    /// `Client::GetMaxAGI`
    fn max_agi(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::max_agi(self, m, r)
    }

    /// `Client::GetMaxINT`
    fn max_int(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::max_int(self, m, r)
    }

    /// `Client::GetMaxWIS`
    fn max_wis(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::max_wis(self, m, r)
    }

    /// `Client::GetMaxCHA`
    fn max_cha(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::max_cha(self, m, r)
    }

    /// `Mob::GetClassLevelFactor` (by the primary class)
    fn class_level_factor(&self, m: &Self::M) -> u32 {
        stats::class_level_factor::<Self>(m)
    }

    /// `Client::CalcBaseHP`
    fn base_hp(&self, m: &Self::M, r: &Self::R, rows: &[BaseData]) -> i64 {
        stats::base_hp(self, m, r, rows)
    }

    /// `Client::CalcMaxHP` and its update to current HP.
    fn calc_max_hp(&self, m: &Self::M, r: &Self::R, rows: &[BaseData]) -> Pool {
        stats::calc_max_hp(self, m, r, rows)
    }

    /// `Mob::IsIntelligenceCasterClass`
    fn is_intelligence_caster_class(&self, m: &Self::M, _r: &Self::R) -> bool {
        stats::is_intelligence_caster_class::<Self>(m)
    }

    /// `Mob::IsWisdomCasterClass`
    fn is_wisdom_caster_class(&self, m: &Self::M, _r: &Self::R) -> bool {
        stats::is_wisdom_caster_class::<Self>(m)
    }

    /// `Client::CalcBaseMana`
    fn base_mana(&self, m: &Self::M, r: &Self::R, rows: &[BaseData]) -> i64 {
        stats::base_mana(self, m, r, rows)
    }

    /// `Client::CalcMaxMana`
    fn calc_max_mana(&self, m: &Self::M, r: &Self::R, rows: &[BaseData]) -> Pool {
        stats::calc_max_mana(self, m, r, rows)
    }

    /// `Client::CalcBaseEndurance`
    fn base_endurance(&self, m: &Self::M, r: &Self::R, rows: &[BaseData]) -> i64 {
        stats::base_endurance(self, m, r, rows)
    }

    /// `Client::CalcMaxEndurance`
    fn calc_max_endurance(&self, m: &Self::M, r: &Self::R, rows: &[BaseData]) -> Pool {
        stats::calc_max_endurance(self, m, r, rows)
    }

    /// `Client::CalcAlcoholPhysicalEffect`
    fn alcohol_physical_effect(&self, m: &Self::M) -> i32 {
        stats::alcohol_physical_effect::<Self>(m)
    }

    /// `Client::CalcSTR`
    fn calc_str(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::calc_str(self, m, r)
    }

    /// `Client::CalcSTA`
    fn calc_sta(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::calc_sta(self, m, r)
    }

    /// `Client::CalcDEX`
    fn calc_dex(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::calc_dex(self, m, r)
    }

    /// `Client::CalcAGI` (halved when carrying twice STR*10 weight, gone at three times). `self.str` is
    /// the current STR.
    fn calc_agi(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::calc_agi(self, m, r)
    }

    /// `Client::CalcINT`
    fn calc_int(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::calc_int(self, m, r)
    }

    /// `Client::CalcWIS`
    fn calc_wis(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::calc_wis(self, m, r)
    }

    /// `Client::CalcCHA`
    fn calc_cha(&self, m: &Self::M, r: &Self::R) -> i32 {
        stats::calc_cha(self, m, r)
    }

    /// `Client::CalcMR`, `CalcFR`, `CalcCR`, `CalcDR`, `CalcPR`, `CalcCorrup`
    fn calc_resist(&self, m: &Self::M, kind: stats::ResistKind) -> i32 {
        stats::calc_resist(self, m, kind)
    }

    // Extension points: what the zone computed is passed through these, and a fork changes
    // it. Identity here, so upstream is unchanged.

    /// The sum of a client's item bonuses (`Client::CalcItemBonuses`), before the stats and
    /// the maximums are computed from it.
    fn adjust_item_bonuses(&self, _m: &Self::M, _r: &Self::R, _bonuses: &mut StatBonuses) {}

    /// A mob's AA bonuses (`Client::CalcAABonuses`).
    fn adjust_aa_bonuses(&self, _m: &Self::M, _r: &Self::R, _bonuses: &mut StatBonuses) {}

    /// A mob's buff bonuses (`Mob::CalcSpellBonuses`).
    fn adjust_spell_bonuses(&self, _m: &Self::M, _r: &Self::R, _bonuses: &mut StatBonuses) {}

    /// `Client::CalcHPRegen(bCombat)`, after the item regen and the rule multiplier.
    fn adjust_hp_regen(&self, _m: &Self::M, _r: &Self::R, regen: i64, _in_combat: bool) -> i64 {
        regen
    }

    /// `Client::CalcManaRegen(bCombat)`
    fn adjust_mana_regen(&self, _m: &Self::M, _r: &Self::R, regen: i64, _in_combat: bool) -> i64 {
        regen
    }

    /// `Client::CalcEnduranceRegen(bCombat)`
    fn adjust_end_regen(&self, _m: &Self::M, _r: &Self::R, regen: i64, _in_combat: bool) -> i64 {
        regen
    }

    /// `SkillCaps::GetSkillCap(class, skill, level)` after the `skill_caps` table lookup
    /// (`db_cap`; 0 = the class cannot have the skill at that level).
    fn skill_cap(&self, _class_id: u8, _level: u8, _skill: usize, db_cap: u16) -> u16 {
        db_cap
    }

    /// `Zone::GetBaseData`: the row for (level, class), or an empty one (level 0).
    fn base_data_for(&self, rows: &[BaseData], level: u8, class_id: u8) -> BaseData {
        stats::base_data_for(rows, level, class_id)
    }
}

/// The upstream formula implementation over the stock mob snapshot and rules.
#[derive(Clone, Copy, Debug, Default)]
pub struct Vanilla;

impl Formulas for Vanilla {
    type M = Mob;
    type R = Rules;
}

impl AsRef<Mob> for Mob {
    fn as_ref(&self) -> &Mob {
        self
    }
}

impl AsRef<Rules> for Rules {
    fn as_ref(&self) -> &Rules {
        self
    }
}

/// The trait object a zone holds: a fork's formulas behind one pointer.
pub type DynFormulas = dyn Formulas<M = Mob, R = Rules> + Send + Sync;

/// Upstream's formulas as the object a zone holds (the default of `Hooks::formulas`).
pub fn vanilla_formulas() -> std::sync::Arc<DynFormulas> {
    std::sync::Arc::new(Vanilla)
}
