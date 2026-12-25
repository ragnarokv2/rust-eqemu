//! A client's hit points, mana and endurance: Client::CalcBonuses (the item part), CalcMaxHP/Mana/
//! Endurance, CalcHP/Mana/EnduranceRegen and the regen ticks, the rest state, SetHP/SetMana/
//! SetEndurance with their packets (OP_HPUpdate, OP_ManaChange, OP_ManaUpdate, OP_EnduranceUpdate,
//! OP_RestState) and Client::SetLevel's effects. zone/client_mods.cpp, client_process.cpp,
//! mob.cpp (SendHPUpdate), client.cpp and exp.cpp. Spell and AA bonuses, buffs, the tribute and
//! group leadership parts are counted in (the tribute items in bonuses.rs, the group bonuses in leadership.rs).

use eq_rof2::ops::{
    OP_EnduranceUpdate, OP_HPUpdate, OP_LevelUpdate, OP_ManaChange, OP_ManaUpdate, OP_Marquee,
    OP_MobHealth, OP_RestState,
};

use crate::bonuses::ItemBonuses;
use crate::client::Client;
use crate::combat::{client_mob, mob_health};
use crate::combat_data::CombatData;
use crate::inventory_profile::{invbag, invslot};
use crate::pod;
use crate::rules::Rules;
use crate::structs::emu::SpawnHPUpdate_Struct;
use crate::timer::{Timer, current_time};

/// The state CalcBonuses and the regen ticks keep per client.
pub struct Vitals {
    pub item: ItemBonuses,
    /// `itembonuses.HP` of the last CalcMaxHP (the items' HP with their worn effects): what the own
    /// OP_HPUpdate takes off both numbers, since the client adds the HP of its items itself. Not
    /// `item.hp`, which is only as new as the last CalcBonuses and has no worn effects.
    pub item_hp: i64,
    /// the worn effect spells `worn_fx` was resolved for, and the effects they put into the item bonuses
    pub(crate) worn_key: Vec<(u16, u8, bool)>,
    pub(crate) worn_fx: Vec<crate::spell_bonuses::Fx>,
    /// every effect of those spells with its value (what `bonus_sum_limit` and the other consumers add in)
    pub(crate) worn_all: Vec<crate::spell_bonuses::Fx>,
    /// Mob::last_hp / last_hp_percent (SendHPUpdate), last_reported_* (CheckManaEndUpdate)
    pub last_hp: i64,
    /// what the own OP_HPUpdate / OP_ManaUpdate+OP_EnduranceUpdate sent since the last client frame
    /// (`STATS_HP`, `STATS_MANA_END`); `Hooks::self_stats_sent` takes it
    pub stats_sent: u8,
    pub last_hp_percent: i32,
    pub last_reported_mana: i64,
    pub last_reported_end: i64,
    pub last_reported_mana_percent: u8,
    pub last_reported_end_percent: u8,
    /// the mana (`PARTY_MANA`) or endurance (`PARTY_END`) percent changed since the party and the
    /// extended targeters were told: `Server::send_mana_end_to_others` takes it
    pub others_due: u8,
    /// Timer::GetCurrentTime() when the client sat down (tmSitting)
    pub tm_sitting: u32,
    pub rest_timer: Timer,
    pub ooc_regen: bool,
    /// Client::AreaHPRegen, AreaManaRegen, AreaEndRegen: the regen multipliers a script sets
    /// (Client::EnableArea*Regen: value * 0.001; 1.0 off)
    pub area_regen: [f32; 3],
    /// The zone's `newzone_data.fast_regen_hp`, `_mana` and `_endurance` (the divisors of the sitting and
    /// meditating regen floor): the zone's values, 180 when it has none. Copied at every tic.
    pub fast_regen: [u32; 3],
    pub aggro_count: u32,
    /// CalcCurrentWeight() (tenths)
    pub weight: i32,
    /// the seven stats after CalcSTR..CalcCHA: STR STA DEX AGI INT WIS CHA
    pub stats: [i32; 7],
    /// the AGI the cached mitigation AC was calculated with: the AGI of the calculation before the last `calc_bonuses`
    /// (`Client::CalcBonuses` runs `CalcAC` before `CalcAGI`); 0 until there was one
    pub ac_agi: i32,
    /// the AGI field (`CalcAGI`) at the end of the last `calc_bonuses`
    pub agi_field: i32,
}

/// AppearanceType::WhoLevel: the level a spawn shows in the zone's /who and to a consider (22 is the guild)
pub(crate) const APPEARANCE_WHO_LEVEL: u16 = 1;

impl Default for Vitals {
    fn default() -> Self {
        Vitals {
            item: ItemBonuses::default(),
            item_hp: 0,
            worn_key: Vec::new(),
            worn_fx: Vec::new(),
            worn_all: Vec::new(),
            last_hp: 0,
            stats_sent: 0,
            last_hp_percent: 0,
            last_reported_mana: 0,
            last_reported_end: 0,
            last_reported_mana_percent: 0,
            last_reported_end_percent: 0,
            others_due: 0,
            tm_sitting: 0,
            rest_timer: Timer::new(1),
            ooc_regen: false,
            area_regen: [1.0; 3],
            fast_regen: [180; 3],
            aggro_count: 0,
            weight: 0,
            stats: [0; 7],
            ac_agi: 0,
            agi_field: 0,
        }
    }
}

/// SkillMeditate
pub(crate) const MEDITATE: usize = 31;

/// Client::CalcCurrentWeight (RoF2 coin has no weight)
pub fn current_weight(c: &Client) -> i32 {
    let mut total: i32 = 0;
    for slot in invslot::POSSESSIONS_BEGIN..=invslot::POSSESSIONS_END {
        if let Some(i) = c.items.inv.get(slot) {
            total += i.item.Weight;
        }
    }
    for slot in invbag::GENERAL_BAGS_BEGIN..=invbag::CURSOR_BAG_END {
        let Some(i) = c.items.inv.get(slot) else {
            continue;
        };
        let mut w = i.item.Weight;
        if w > 0 {
            let mut bag = invslot::GENERAL_BEGIN;
            let mut m = invbag::GENERAL_BAGS_BEGIN + invbag::SLOT_COUNT;
            while m <= invbag::CURSOR_BAG_END {
                if slot >= m {
                    bag += 1;
                }
                m += invbag::SLOT_COUNT;
            }
            if let Some(b) = c.items.inv.get(bag).filter(|b| b.item.ItemClass == 1) {
                let reduction = i32::from(b.item.BagWR);
                if reduction > 0 {
                    w -= w * reduction / 100;
                }
            }
            total += w;
        }
    }
    // Packrat (SPA 221): a percent off the whole weight, from the AAs, the buffs and the worn effects
    let mut worn = eq_formulas::StatBonuses::default();
    for fx in c.vitals.worn_fx.iter().filter(|f| f.id == 221) {
        crate::spell_bonuses::apply_spell_bonus(&mut worn, &Default::default(), fx);
    }
    let packrat = f32::from(c.buffs.stats.more.packrat)
        + f32::from(c.aa.bonuses.more.packrat)
        + f32::from(worn.more.packrat);
    if packrat > 0.0 {
        total = (total as u32 as f32 * (1.0 - packrat / 100.0)) as u32 as i32;
    }
    total
}

pub(crate) fn percent(cur: i64, max: i64) -> u8 {
    if max <= 0 {
        0
    } else {
        ((cur as f32 / max as f32) * 100.0) as u8
    }
}

/// `Vitals::others_due` bits
pub const PARTY_MANA: u8 = 1;
pub const PARTY_END: u8 = 2;

/// `Vitals::stats_sent` bits
pub const STATS_HP: u8 = 1;
pub const STATS_MANA_END: u8 = 2;

impl Client {
    /// Mob::GetHP
    pub fn hp(&self) -> i64 {
        self.combat_hp()
    }

    pub fn is_sitting(&self) -> bool {
        self.combat.sitting()
    }

    /// Client::CanMedOnHorse: on a horse that stands still, and not attacking.
    pub fn can_med_on_horse(&self) -> bool {
        self.horse_id != 0
            && !self.combat.auto_attack
            && self.animation == 0
            && self.delta[0] == 0.0
            && self.delta[1] == 0.0
    }

    /// `IsSitting() || CanMedOnHorse()`: what the meditation and the resting regens ask for.
    pub fn is_medding(&self) -> bool {
        self.is_sitting() || self.can_med_on_horse()
    }

    /// Mob::SetHP (the HP can go negative)
    pub fn set_hp(&mut self, hp: i64) {
        let max = self.max_hp;
        // the mob's current HP only: m_pp.cur_hp changes when the character is saved
        self.current_hp = if hp >= max { max } else { hp };
    }

    /// Client::SetMana without the packets (the Mob part)
    pub(crate) fn set_mana_raw(&mut self, amount: i64) {
        self.mana = amount.clamp(0, self.max_mana.max(0));
    }

    /// Client::SetEndurance (clamped); the packets follow in `check_mana_end_update`
    fn set_endurance_raw(&mut self, amount: i64) {
        self.endurance = amount.clamp(0, self.max_end.max(0));
    }

    /// Client::SetMana + CheckManaEndUpdate
    pub fn set_mana(&mut self, amount: i64) {
        self.set_mana_raw(amount);
        self.check_mana_end_update();
    }

    /// Client::SetEndurance + CheckManaEndUpdate
    pub fn set_endurance(&mut self, amount: i64) {
        self.set_endurance_raw(amount);
        self.check_mana_end_update();
    }

    /// What `Mob::SpellFinished` takes for a spell's endurance cost (spells.cpp:2772-2776): never more than there is, and a
    /// negative cost gives endurance back, up to the maximum.
    pub fn pay_spell_endurance(&mut self, cost: i64) {
        self.set_endurance(self.endurance - cost.min(self.endurance));
    }

    /// Client::CheckManaEndUpdate: OP_ManaUpdate, OP_EnduranceUpdate (SoD and later) and OP_ManaChange
    /// when the mana or endurance changed since the last report.
    pub fn check_mana_end_update(&mut self) {
        if !self.connected() {
            return;
        }
        let v = &self.vitals;
        if v.last_reported_mana == self.mana && v.last_reported_end == self.endurance {
            return;
        }
        let (mana, end, max_mana, max_end, id) = (
            self.mana,
            self.endurance,
            self.max_mana,
            self.max_end,
            self.id,
        );
        let upd = |cur: i64, max: i64| {
            let mut b = (cur as u32).to_le_bytes().to_vec();
            b.extend((max as u32).to_le_bytes());
            b.extend(id.to_le_bytes());
            b
        };
        self.vitals.stats_sent |= STATS_MANA_END;
        self.queue(OP_ManaUpdate, upd(mana, max_mana));
        self.queue(OP_EnduranceUpdate, upd(end, max_end));
        // ManaChange_Struct {new_mana, stamina, spell_id, keepcasting, padding[3], slot}
        let mut mc = (mana as u32).to_le_bytes().to_vec();
        mc.extend((end as u32).to_le_bytes());
        // `mana_change->spell_id = casting_spell_id` (zone/client.cpp:2433)
        let casting = self
            .casting
            .active
            .as_ref()
            .map_or(self.casting.finishing_spell, |c| c.spell.id);
        mc.extend(u32::from(casting).to_le_bytes());
        mc.extend([1, 0, 0, 0]);
        mc.extend((-1i32).to_le_bytes());
        self.queue(OP_ManaChange, mc);
        let mp = percent(mana, max_mana);
        if mp != self.vitals.last_reported_mana_percent {
            self.queue(OP_ManaUpdate, upd(mana, max_mana));
            self.vitals.last_reported_mana_percent = mp;
            self.vitals.others_due |= PARTY_MANA;
        }
        let ep = percent(end, max_end);
        if ep != self.vitals.last_reported_end_percent {
            self.queue(OP_EnduranceUpdate, upd(end, max_end));
            self.vitals.last_reported_end_percent = ep;
            self.vitals.others_due |= PARTY_END;
        }
        self.vitals.last_reported_mana = mana;
        self.vitals.last_reported_end = end;
    }

    /// Client::CalcBonuses as far as it is ported: the item bonuses, the weight, the seven stats
    /// and the three maximums.
    /// `Mob::CalcBonuses`
    pub fn calc_bonuses(&mut self, data: &CombatData, rules: &Rules) {
        // bonuses.cpp:77: `CalcAC()` comes before `CalcAGI()`, so the AC of this calculation has the AGI of the last one
        let prior_agi = self.vitals.agi_field;
        self.vitals.item = ItemBonuses::calc(self, rules);
        self.vitals.weight = current_weight(self);
        self.vitals.ac_agi = prior_agi;
        self.calc_max_values(data, rules);
        self.vitals.agi_field = self.vitals.stats[3];
        // bonuses.cpp: `CalcBonuses` ends in `SetAttackTimer()`, which switches a disabled ranged timer on again
        crate::special_attacks::reenable_ranged_timer(self, data, rules);
    }

    /// CalcSTR..CalcCHA, CalcMaxHP, CalcMaxMana and CalcMaxEndurance (client_mod.cpp). The current
    /// values are clamped to the new maximums like the C++ does.
    pub fn calc_max_values(&mut self, data: &CombatData, rules: &Rules) {
        let m = client_mob(self, data, rules);
        let r = &rules.formula;
        self.vitals.stats = [m.str, m.sta, m.dex, m.agi, m.int, m.wis, m.cha];
        let hp = rules.f().calc_max_hp(&m, r, &data.base);
        self.max_hp = hp.max;
        self.vitals.item_hp = m.itembonuses.hp;
        // `Client::CalcMaxHP` assigns `current_hp` what the formula returns (client_mods.cpp:327-335): the new maximum or the
        // percent cap of SE 408 when they are lower, and the percent cap when the amount cap of SE 408 is under the hit points
        // (which raises them); a `calc_max_hp` formula may also raise them with a higher maximum
        if self.combat_hp() != hp.current {
            // live 13: the HP of a GM dropped to about half with nothing in the log; a recalculation that
            // loses the item or buff bonuses lands here
            crate::log!(
                Info,
                "CalcMaxHP {} the HP of character {}: {} -> {} (max {}, item hp {}, perc cap {:?})",
                if self.combat_hp() > hp.current {
                    "lowered"
                } else {
                    "raised"
                },
                self.character_id,
                self.combat_hp(),
                hp.current,
                hp.max,
                m.itembonuses.hp,
                m.spellbonuses.hp_perc_cap
            );
            self.current_hp = hp.current;
        }
        let mut m = m;
        m.current_mana = self.mana;
        m.current_endurance = self.endurance;
        let mana = rules.f().calc_max_mana(&m, r, &data.base);
        self.max_mana = mana.max;
        self.mana = mana.current;
        let end = rules.f().calc_max_endurance(&m, r, &data.base);
        self.max_end = end.max;
        self.endurance = end.current;
    }

    /// Client::LevelRegen is the C++'s fallback in `CalcHPRegen` callers; the live formula is
    /// CalcHPRegen(bCombat).
    /// `Client::IsStarved`: with the hunger penalties on, an empty stomach or water skin stops the regens.
    pub fn is_starved(&self, rules: &Rules) -> bool {
        !self.get_gm()
            && rules.b("Character:EnableFoodRequirement")
            && rules.b("Character:EnableHungerPenalties")
            && (self.pp.hunger_level == 0 || self.pp.thirst_level == 0)
    }

    pub fn calc_hp_regen(&self, data: &CombatData, rules: &Rules, in_combat: bool) -> i64 {
        let v = &self.vitals;
        let level = self.level;
        // ProcessItemCaps: the item regen is capped
        // Mob::ProcessItemCaps: the item regen and the other item caps
        let item_regen = (i64::from(v.item.hp_regen) + self.worn_regen(0))
            .min(self.calc_hp_regen_cap(rules))
            + v.item.heroic_hp_regen
            + self.aa.bonuses.hp_regen;
        let mut base: i64 = 0;
        let bd = rules.f().base_data_for(&data.base, level, self.class_);
        if bd.level == level {
            base = bd.hp_regen as i64;
        }
        let innate_regen = self.pp.InnateSkills[10] != 255;
        let mut skip_innate = false;
        if self.is_sitting() {
            if level >= 50 {
                base += 1;
                if level >= 65 {
                    base += 1;
                }
            }
            let sat = current_time().wrapping_sub(v.tm_sitting);
            // a Lich spell's buff takes the long sit bonus away
            if sat > 60000 && !self.buffs.lich {
                let tic_diff = (sat / 60000).min(9) as i64;
                if tic_diff != 1 {
                    let mut tic_bonus = (tic_diff as f64 * 1.5 * base as f64) as i64;
                    if innate_regen {
                        tic_bonus = (tic_bonus as f64 * 1.2) as i64;
                    }
                    base = tic_bonus;
                    skip_innate = true;
                } else if !innate_regen {
                    base = (base as f64 * 1.5) as i64;
                }
            }
        }
        if !skip_innate && innate_regen {
            if level >= 50 {
                base += 1;
                if level >= 55 {
                    base += 1;
                }
            }
            base *= 2;
        }
        if self.is_starved(rules) {
            base = 0;
        }
        base += i64::from(self.lead_bonus.regen);
        base = (base as f32 * 100.0 * self.vitals.area_regen[0] * 0.01 + 0.5) as i64;
        if !in_combat && self.vitals.ooc_regen && self.is_medding() {
            // a zone without a fast regen value (0) uses 180
            let divisor = match self.vitals.fast_regen[0] {
                0 => 180,
                d => d,
            };
            let fast = 6 * (self.max_hp / i64::from(divisor));
            if base < fast {
                base = fast;
            }
        }
        // spellbonuses.HPRegen
        let regen = base + item_regen + self.mob.buffs.stats.hp_regen;
        let regen = regen * i64::from(rules.i("Character:HPRegenMultiplier")) / 100;
        rules
            .f()
            .adjust_hp_regen(&self.regen_mob(), &rules.formula, regen, in_combat)
    }

    /// What the regen adjustments of `Formulas` see of this client.
    fn regen_mob(&self) -> eq_formulas::Mob {
        let mut m = crate::combat::mob_base(&self.mob);
        m.is_client = true;
        m.char_id = self.character_id;
        m.current_hp = self.combat_hp();
        m.current_mana = self.mana;
        m.current_endurance = self.endurance;
        m
    }

    pub fn calc_hp_regen_cap(&self, rules: &Rules) -> i64 {
        let level = i64::from(self.level);
        let mut cap = i64::from(rules.i("Character:ItemHealthRegenCap"));
        if level > 60 {
            cap = cap.max(level - 30);
        }
        if level > 65 {
            cap += level - 65;
        }
        cap += self.regen_cap_bonus(317, |m| i64::from(m.item_hp_regen_cap));
        cap * i64::from(rules.i("Character:HPRegenMultiplier")) / 100
    }

    /// The regeneration the worn (and focus) effects add to `itembonuses` (`Mob::ApplySpellsBonuses`, bonuses.cpp:1916-1925
    /// and 2034): 0 CurrentHP (when positive), 15 CurrentMana (417 ManaRegen_v2 with it), 189 CurrentEndurance
    pub(crate) fn worn_regen(&self, effect: i32) -> i64 {
        self.vitals
            .worn_all
            .iter()
            .filter(|x| x.id == effect || (effect == 15 && x.id == 417))
            .filter(|x| effect != 0 || x.value > 0)
            .map(|x| i64::from(x.value))
            .sum()
    }

    /// The AA, buff and worn-effect parts of an item regen cap (SE 317, 318, 489).
    fn regen_cap_bonus(
        &self,
        effect: i32,
        f: impl Fn(&eq_formulas::mob::StatBonusesMore) -> i64,
    ) -> i64 {
        f(&self.aa.bonuses.more)
            + f(&self.mob.buffs.stats.more)
            + self
                .vitals
                .worn_fx
                .iter()
                .filter(|x| x.id == effect)
                .map(|x| i64::from(x.value))
                .sum::<i64>()
    }

    /// `Client::CalcEnduranceRegenCap`
    pub fn calc_end_regen_cap(&self, rules: &Rules) -> i64 {
        let cap = i64::from(rules.i("Character:ItemEnduranceRegenCap"))
            + self.regen_cap_bonus(489, |m| i64::from(m.item_endurance_regen_cap));
        cap * i64::from(rules.i("Character:EnduranceRegenMultiplier")) / 100
    }

    /// `Client::CalcManaRegen`: the value `Mob::GetManaRegen` answers
    pub fn calc_mana_regen(&self, rules: &Rules, in_combat: bool) -> i64 {
        let level = i64::from(self.level);
        let mut regen: i64 = 0;
        let old = rules.b("Character:OldMinMana");
        if self.is_starved(rules) {
            // no sitting or meditation regen
        } else if self.is_medding() {
            if self.class_ != 8 {
                let skill = self.meditate_skill();
                if skill > 0 {
                    regen += 1;
                    if skill > 1 {
                        regen += 1;
                    }
                    if skill >= 15 {
                        regen += skill / 15;
                    }
                }
            }
            if old {
                regen = regen.max(2);
            }
        } else if old {
            regen = regen.max(1);
        }
        if level > 61 {
            regen += 1;
            if level > 63 {
                regen += 1;
            }
        }
        regen += self.aa.bonuses.more.mana_regen;
        regen += (i64::from(self.vitals.item.mana_regen) + self.worn_regen(15))
            .min(self.calc_mana_regen_cap(rules))
            + self.vitals.item.heroic_mana_regen;
        if level <= 70 && regen > 65 {
            regen = 65;
        }
        regen = (regen as f32 * 100.0 * self.vitals.area_regen[1] * 0.01 + 0.5) as i64;
        if !in_combat && self.vitals.ooc_regen && self.is_medding() {
            // fast_regen_mana of the zone (newzone_data)
            let fast = 6 * (self.max_mana / i64::from(self.vitals.fast_regen[1].max(1)));
            if regen < fast {
                regen = fast;
            }
        }
        // spellbonuses.ManaRegen (the buffs' mana regen), added before the multiplier
        regen += self.buffs.mana_regen;
        let regen = regen * i64::from(rules.i("Character:ManaRegenMultiplier")) / 100;
        rules
            .f()
            .adjust_mana_regen(&self.regen_mob(), &rules.formula, regen, in_combat)
    }

    /// `GetSkill(SkillMeditate)`
    fn meditate_skill(&self) -> i64 {
        let raw = self.pp.skills[MEDITATE];
        i64::from(self.vitals.item.modded_skill(MEDITATE, raw))
    }

    /// `Client::CalcBaseManaRegen`: sitting (or mounted) with the meditate skill is worth more than 2
    pub fn calc_base_mana_regen(&self, data: &CombatData, rules: &Rules) -> i64 {
        let level = i64::from(self.level);
        let skill = self.meditate_skill();
        if (self.is_sitting() || self.horse_id != 0) && self.has_skill(data, rules, MEDITATE) {
            ((skill / 10 + (level - level / 4)) / 4) + 4
        } else {
            2
        }
    }

    pub fn calc_mana_regen_cap(&self, rules: &Rules) -> i64 {
        (i64::from(rules.i("Character:ItemManaRegenCap"))
            + self.regen_cap_bonus(318, |m| i64::from(m.item_mana_regen_cap)))
            * i64::from(rules.i("Character:ManaRegenMultiplier"))
            / 100
    }

    pub fn calc_end_regen(&self, data: &CombatData, rules: &Rules, in_combat: bool) -> i64 {
        let level = self.level;
        let mut base: i64 = 0;
        let bd = rules.f().base_data_for(&data.base, level, self.class_);
        if bd.level == level && !self.is_starved(rules) {
            base = bd.end_regen as i64;
            if !self.combat.auto_attack && base > 0 {
                base += base / 2;
            }
        }
        let is_running = self.runmode && self.animation != 0 && self.horse_id == 0;
        let str_now = self.vitals.stats[0];
        let weight_limit = if self.class_ == 7 {
            match level {
                100.. => 58,
                95..=99 => 57,
                90..=94 => 56,
                85..=89 => 55,
                80..=84 => 54,
                65..=79 => 53,
                64 => 50,
                62..=63 => 47,
                60..=61 => 45,
                55..=59 => 40,
                51..=54 => 38,
                45..=50 => 36,
                30..=44 => 34,
                15..=29 => 32,
                _ => 30,
            }
        } else {
            str_now
        };
        let encumbered = self.vitals.weight / 10 >= weight_limit;
        let lvl = i64::from(level);
        if is_running {
            base += lvl / -15;
        }
        if encumbered {
            base += lvl / -15;
        }
        base += (i64::from(self.vitals.item.end_regen) + self.worn_regen(189))
            .min(self.calc_end_regen_cap(rules))
            + self.vitals.item.heroic_end_regen;
        base = (base as f32 * self.vitals.area_regen[2] + 0.5) as i64;
        let mut aa_regen: i64 = self.aa.bonuses.endurance_regen;
        if !in_combat && self.vitals.ooc_regen && self.is_medding() {
            let fast = 6 * (self.max_end / i64::from(self.vitals.fast_regen[2].max(1)));
            if aa_regen < fast {
                aa_regen = fast;
            }
        }
        // spellbonuses.EnduranceRegen
        let regen = (base + aa_regen + self.mob.buffs.stats.endurance_regen)
            * i64::from(rules.i("Character:EnduranceRegenMultiplier"))
            / 100;
        rules
            .f()
            .adjust_end_regen(&self.regen_mob(), &rules.formula, regen, in_combat)
    }

    /// `Client::CalcRestState`; `rest_blocked`: a detrimental buff with tics left whose spell does not allow
    /// rest (`IsRestAllowedSpell`), which the server reads off the buffs (`Server::rest_blocked`).
    fn calc_rest_state(&mut self, rules: &Rules, rest_blocked: bool) {
        if !rules.b("Character:RestRegenEnabled") {
            return;
        }
        self.vitals.ooc_regen = false;
        if self.vitals.aggro_count != 0 || !self.is_medding() {
            return;
        }
        if !self.vitals.rest_timer.check_reset(false) {
            return;
        }
        self.pp.RestTimer = 0;
        if rest_blocked {
            return;
        }
        self.vitals.ooc_regen = true;
    }

    /// Client::GetRestTimer: the saved rest time while a mob hates us, else the time left
    /// (seconds).
    pub fn get_rest_timer(&self) -> u32 {
        if self.vitals.aggro_count != 0 {
            self.pp.RestTimer
        } else {
            self.vitals.rest_timer.remaining() / 1000
        }
    }

    /// Client::UpdateRestTimer: a helpful spell on someone takes on their rest timer when it is
    /// longer than ours (the saved one while a mob hates us, else the running one and the client).
    pub fn update_rest_timer(&mut self, rules: &Rules, new_timer: u32) {
        if new_timer == 0 || !rules.b("Character:RestRegenEnabled") {
            return;
        }
        if self.vitals.aggro_count != 0 {
            if self.pp.RestTimer < new_timer {
                self.pp.RestTimer = new_timer;
            }
        } else if self.vitals.rest_timer.remaining() / 1000 < new_timer {
            self.vitals.rest_timer.start(new_timer * 1000);
            let mut b = vec![0u8];
            b.extend(new_timer.to_le_bytes());
            self.queue(OP_RestState, b);
        }
    }

    /// Client::IncrementAggroCount: the first mob that hates us ends the rest state
    pub fn increment_aggro(&mut self, rules: &Rules) {
        self.vitals.aggro_count += 1;
        if !rules.b("Character:RestRegenEnabled") {
            return;
        }
        let new_timer = rules.i("Character:RestRegenTimeToActivate") as u32;
        if self.vitals.aggro_count == 1 && self.vitals.rest_timer.remaining() != 0 {
            self.pp.RestTimer = (self.vitals.rest_timer.remaining() / 1000).max(1);
        }
        self.pp.RestTimer = self.pp.RestTimer.max(new_timer);
        if self.vitals.aggro_count > 1 {
            return;
        }
        self.queue(OP_RestState, vec![1]);
    }

    /// Client::DecrementAggroCount
    pub fn decrement_aggro(&mut self, rules: &Rules) {
        if self.vitals.aggro_count == 0 {
            return;
        }
        self.vitals.aggro_count -= 1;
        if !rules.b("Character:RestRegenEnabled") || self.vitals.aggro_count != 0 {
            return;
        }
        let t = self.pp.RestTimer;
        self.vitals.rest_timer.start(t * 1000);
        let mut b = vec![0u8];
        b.extend(t.to_le_bytes());
        self.queue(OP_RestState, b);
    }

    /// Mob::SendHPUpdate for a client: the own OP_HPUpdate when the HP changed. Returns the
    /// OP_MobHealth body to send to whoever targets us when the percentage changed.
    pub fn send_hp_update(&mut self, force: bool) -> Option<Vec<u8>> {
        let cur = self.combat_hp();
        let max = self.max_hp;
        if cur != self.vitals.last_hp || force {
            let item_hp = self.vitals.item_hp;
            let p = SpawnHPUpdate_Struct {
                cur_hp: cur.saturating_sub(item_hp) as u32,
                max_hp: (max - item_hp) as i32,
                spawn_id: self.id as i16,
            };
            self.queue(OP_HPUpdate, pod::to_vec(&p));
            self.vitals.stats_sent |= STATS_HP;
            self.hpupdate_timer.start(0);
            self.vitals.last_hp = cur;
        }
        let pct = if max == 0 || cur <= 0 {
            0
        } else if cur >= max {
            100
        } else {
            (cur as f32 * 100.0 / max as f32) as i32
        };
        if pct == self.vitals.last_hp_percent && !force {
            self.hpupdate_timer.start(0);
            return None;
        }
        self.vitals.last_hp_percent = pct;
        // Character:MarqueeHPUpdates: Client::SendHPUpdateMarquee (C++ keeps the "%%" fmt left in the text)
        if self.marquee_hp_updates && cur > 0 && max > 0 {
            let health = (cur * 100 / max) as u8;
            if health < 100
                && let Some(b) = crate::czww::marquee_packet(
                    15,
                    510,
                    0,
                    3000,
                    3000,
                    &format!("Health: {health}%%"),
                )
            {
                self.queue(OP_Marquee, b);
            }
        }
        Some(mob_health(self.id, cur, max))
    }

    /// The per-tic work of Client::Process: CalcMaxHP/Mana/Endurance, CalcRestState and the three
    /// regens. The returned bytes go to the clients that target this one (OP_MobHealth).
    pub fn vitals_tic(
        &mut self,
        data: &CombatData,
        rules: &Rules,
        rest_blocked: bool,
    ) -> Option<Vec<u8>> {
        if self.combat.dead {
            return None;
        }
        self.calc_max_values(data, rules);
        self.calc_rest_state(rules, rest_blocked);
        // DoHPRegen
        let regen = self.calc_hp_regen(data, rules, false);
        let regen = self.mod_regen("GetHPRegen", "hp_regen", regen, data, rules);
        self.set_hp(self.combat_hp() + regen);
        let health = self.send_hp_update(false);
        // DoManaRegen: at full mana only a buff that drains mana still counts
        if !(self.mana >= self.max_mana && self.buffs.mana_regen >= 0) {
            let r = self.calc_mana_regen(rules, false);
            let r = self.mod_regen("GetManaRegen", "mana_regen", r, data, rules);
            self.set_mana(self.mana + r);
        }
        // DoEnduranceRegen
        let regen = self.calc_end_regen(data, rules, false);
        if regen < 0 || (regen > 0 && self.endurance < self.max_end) {
            self.set_endurance(self.endurance + regen);
        }
        health
    }

    /// Client::SetLevel (exp.cpp): the level update packet, points, CalcBonuses, HP and mana to
    /// the new maximums, who-level appearance. Quest events, player event logs, guild and merc
    /// updates and tribute are not ported.
    pub fn set_level(
        &mut self,
        set_level: u8,
        command: bool,
        exp_for_level: impl Fn(u16) -> u32,
        data: &CombatData,
        rules: &Rules,
    ) -> Vec<(u16, Vec<u8>)> {
        let mut out = vec![];
        if exp_for_level(u16::from(set_level)) == u32::MAX {
            return out;
        }
        // PlayerEvent::LEVEL_GAIN / LEVEL_LOSS
        let from = self.pp.level;
        if u32::from(set_level) > from {
            self.player_event(
                crate::player_events::kind::LEVEL_GAIN,
                || crate::pe_body!("from_level" => from, "to_level" => set_level, "levels_gained" => u32::from(set_level) - from),
            );
        } else if u32::from(set_level) < from {
            self.player_event(
                crate::player_events::kind::LEVEL_LOSS,
                || crate::pe_body!("from_level" => from, "to_level" => set_level, "levels_lost" => from - u32::from(set_level)),
            );
        }
        // LevelUpdate_Struct {level, level_old, exp}
        let old = if self.pp.level2 != 0 {
            u32::from(self.pp.level2)
        } else {
            u32::from(self.level)
        };
        self.level = set_level;
        let sl = u32::from(set_level);
        let level2 = u32::from(self.pp.level2);
        if sl > level2 {
            if level2 == 0 {
                self.pp.points += 5;
            } else {
                self.pp.points += 5 * (sl - level2);
            }
            self.pp.level2 = set_level;
        }
        self.pp.level = sl;
        let floor = exp_for_level(u16::from(set_level));
        let next = exp_for_level(u16::from(set_level) + 1);
        let lu_exp = if command {
            self.pp.exp = floor;
            self.message(
                crate::worldserver::chat::YELLOW,
                &format!("Welcome to level {set_level}!"),
            );
            0
        } else if next > floor && next != u32::MAX {
            (330.0 * (self.pp.exp.wrapping_sub(floor) as f32 / (next - floor) as f32)) as u32
        } else {
            0
        };
        let mut lu = sl.to_le_bytes().to_vec();
        lu.extend(old.to_le_bytes());
        lu.extend(lu_exp.to_le_bytes());
        self.queue(OP_LevelUpdate, lu);
        // SendAppearancePacket(WhoLevel, level)
        out.push((APPEARANCE_WHO_LEVEL, sl.to_le_bytes().to_vec()));
        self.calc_bonuses(data, rules);
        if !rules.b("Character:HealOnLevel") {
            let max = self.max_hp;
            if self.combat_hp() > max {
                self.set_hp(max);
            }
        } else {
            self.set_hp(self.max_hp);
        }
        // World:PVPMinLevel: reaching it turns the PVP flag on (Client::SetPVP(true); the appearance goes out from the zone)
        let min = rules.i("World:PVPMinLevel");
        if min > 0 && i32::from(set_level) >= min && self.pp.pvp == 0 {
            self.pp.pvp = 1;
            self.pvp_announce = true;
            self.message_string(262, 552); // Chat::Shout, PVP_ON
        }
        self.send_hp_update(false);
        let max_mana = self.max_mana;
        self.set_mana(max_mana);
        out
    }
}

impl crate::Server {
    /// The zone-in's maximums come from the worn items and their worn effects before the saved hit points are set, as
    /// upstream's one `CalcBonuses` (client_packet.cpp:1655-1656, after `GetInventory` at :1360, before `SetHP` at :1667):
    /// the worn effects were resolved only after `set_hp`, which clamped saved hit points to the maximum without them.
    pub(crate) fn prime_zone_in_vitals(&mut self, id: u16) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.vitals.item = ItemBonuses::calc(c, &self.rules);
        }
        self.refresh_worn_fx(id);
    }

    /// What Client::SetEXP and Client::SetLevel do once the experience of a client is set, whatever set it
    /// (a kill alone, in a group or a raid, a script, a death, a resurrection): for a new level
    /// `client_level_changed` and EVENT_LEVEL_UP / EVENT_LEVEL_DOWN with the number of levels, then
    /// EVENT_EXP_GAIN with the change (the C++ subtracts two unsigned 64 bit numbers: a loss wraps).
    pub(crate) async fn client_exp_changed(&mut self, id: u16, old_level: u8, old_exp: u32) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (level, exp) = (c.level, c.pp.exp);
        if level != old_level {
            self.client_level_changed(id);
            // Client::SetLevel (exp.cpp:989): DoTributeUpdate, the tribute packets of every level change
            Box::pin(self.do_tribute_update(id)).await;
            let (event, by) = if level > old_level {
                (crate::quest::Event::LevelUp, level - old_level)
            } else {
                (crate::quest::Event::LevelDown, old_level - level)
            };
            self.quest_event_player(event, id, &by.to_string());
            // Client::SetEXP: the bots level with their owner (the glow when it is one level up)
            if self.rules.b("Bots:Enabled") && self.rules.b("Bots:BotLevelsWithOwner") {
                self.bot_level_with_client(id, level, old_level + 1 == level);
            }
        }
        if exp != old_exp {
            let change = u64::from(exp).wrapping_sub(u64::from(old_exp));
            self.quest_event_player(crate::quest::Event::ExpGain, id, &change.to_string());
        }
    }

    /// The start of `Client::DoManaRegen`: sitting, or on a horse that stands still, below full mana trains
    /// Meditate.
    pub(crate) fn meditate_skill_check(&mut self, id: u16) {
        let meditating = self
            .cl(id)
            .is_some_and(|c| !c.combat.dead && c.mana < c.max_mana && c.is_medding());
        if meditating && self.has_skill(id, MEDITATE) {
            self.check_increase_skill(id, MEDITATE, None, -5);
        }
    }

    /// The part of Client::SetLevel that needs the zone and world: the who-level appearance to the zone,
    /// the raid member's level (Raid::UpdateLevel), the member's level to the guild in every zone
    /// (ServerOP_GuildMemberLevelUpdate), world's who list.
    pub(crate) fn client_level_changed(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let level = u32::from(c.level);
        let name = String::from_utf8_lossy(&c.name).into_owned();
        self.send_appearance(id, APPEARANCE_WHO_LEVEL, level, true);
        self.raid_update_level(&name, level as u8);
        self.guild_member_level_update(id);
        self.client_update_who(id, 0);
        // UpdateMercLevel
        if let Some(c) = self.entity.clients.get_mut(&id)
            && c.merc_id != 0
        {
            c.merc_level_update = true;
        }
    }

    /// Client::IncrementAggroCount / DecrementAggroCount for every client: the count of NPCs whose
    /// hate list holds it, brought in line once per NPC process cycle (the C++ calls them as each
    /// hate list entry comes and goes).
    pub(crate) fn sync_aggro(&mut self) {
        let mut counts: std::collections::HashMap<u16, (u32, bool)> = Default::default();
        for n in self.entity.npcs.values() {
            for id in n.combat.hate.ids() {
                let e = counts.entry(id).or_default();
                e.0 += 1;
                e.1 |= n.npc_type.raid_target;
            }
        }
        let rules = &self.rules;
        for c in self.entity.clients.values_mut() {
            let (want, raid) = counts.get(&c.id).copied().unwrap_or_default();
            while c.vitals.aggro_count < want {
                c.increment_aggro(rules);
            }
            // IncrementAggroCount(IsRaidTarget()) (client.cpp:5417): a raid target among the haters
            // asks for the longer rest timer
            if raid && rules.b("Character:RestRegenEnabled") {
                let t = rules.i("Character:RestRegenRaidTimeToActivate") as u32;
                c.pp.RestTimer = c.pp.RestTimer.max(t);
            }
            while c.vitals.aggro_count > want {
                c.decrement_aggro(rules);
            }
        }
    }
}

/// The OP_MobHealth packet type, for callers that only have the body.
pub fn mob_health_op() -> eq_rof2::EmuOp {
    OP_MobHealth
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Client::CalcHPRegen`: a zone with no fast regen value (0) divides by 180 for the resting floor. Before, it
    /// divided by 1 and a resting player regenerated six times the maximum hit points a tic.
    #[test]
    fn a_zone_without_a_fast_regen_value_uses_180() {
        let rules = Rules::default();
        let data = CombatData::default();
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &rules);
        c.max_hp = 1800;
        c.combat.client_action(crate::npc::EA_SITTING);
        c.vitals.ooc_regen = true;
        c.vitals.fast_regen = [0; 3];
        let zero = c.calc_hp_regen(&data, &rules, false);
        c.vitals.fast_regen = [180; 3];
        let normal = c.calc_hp_regen(&data, &rules, false);
        assert_eq!(zero, normal);
        assert!(zero < 1800, "{zero}");
    }

    #[test]
    fn percent_handles_zero_max() {
        assert_eq!(percent(5, 0), 0);
        assert_eq!(percent(50, 100), 50);
    }
}
