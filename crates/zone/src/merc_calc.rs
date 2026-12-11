//! The `Calc*` family of `Merc` (zone/merc.cpp:107-790): `CalcBonuses`' stats, resists, `CalcMaxHP`,
//! `CalcMaxMana`, `CalcMaxEndurance`, the regeneration of the 6 second tic and `CalcRestState`, with the group
//! leadership AA helpers, `GetDefaultSize` and the skill checks (`HasSkill`, `CanHaveSkill`, `MaxSkill`).
//!
//! A merc has no AA bonuses (`aabonuses` stays zero) and its client version is Titanium (`Merc::Merc`,
//! `_OwnerClientVersion`; nothing calls `SetClientVersion`), so the endurance is always the pre-SoD formula.
//!
//! shortcuts: the stats are computed from the NPC type's values, the item bonuses and the buffs' bonuses and not
//! kept in fields (nothing reads a merc's `STR` but these formulas); `GetSkill(Meditate)` is the class's cap at
//! its level, as the bots' skills are (`LoadMercenary` gives a merc no skill values of its own); `SentPositionPacket`
//! and `BuffProcess` of the tic are the zone's.

use eq_formulas::StatBonuses;

use crate::Server;
use crate::npc::Npc;

/// `EQ::skills::SkillMeditate`
const SKILL_MEDITATE: usize = 31;

/// The group leadership AAs a merc's numbers take (`GroupLeadershipAA*`), 0 outside a group of 3.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Leadership {
    pub health: i32,
    pub mana: i32,
    pub regen: i32,
    pub offense: i32,
}

/// `Merc::GroupLeadershipAAHealthEnhancement` and `Merc::GroupLeadershipAAManaEnhancement` (merc.cpp:202, 224):
/// by the AA's rank.
fn enhancement(count: usize, rank: u32) -> i32 {
    if count < 3 {
        return 0;
    }
    match rank {
        1 => 30,
        2 => 60,
        3 => 100,
        _ => 0,
    }
}

/// `Merc::GroupLeadershipAAHealthRegeneration` (merc.cpp:246)
fn health_regeneration(count: usize, rank: u32) -> i32 {
    if count < 3 {
        return 0;
    }
    match rank {
        1 => 4,
        2 => 6,
        3 => 8,
        _ => 0,
    }
}

/// `Merc::GroupLeadershipAAOffenseEnhancement` (merc.cpp:268)
fn offense_enhancement(count: usize, rank: u32) -> i32 {
    if count < 3 {
        return 0;
    }
    match rank {
        1 => 10,
        2 => 19,
        3 => 28,
        4 => 34,
        5 => 40,
        _ => 0,
    }
}

impl Leadership {
    /// The four AAs of a group of `count` members whose leader has `ranks` (`Group::GetLeadershipAA`).
    pub fn of_group(count: usize, ranks: &[u32; 16]) -> Self {
        use crate::leadership as l;
        Self {
            health: enhancement(count, ranks[l::GROUP_AA_HEALTH_ENHANCEMENT]),
            mana: enhancement(count, ranks[l::GROUP_AA_MANA_ENHANCEMENT]),
            regen: health_regeneration(count, ranks[l::GROUP_AA_HEALTH_REGENERATION]),
            offense: offense_enhancement(count, ranks[l::GROUP_AA_OFFENSE_ENHANCEMENT]),
        }
    }
}

/// `Merc::GetDefaultSize` (merc.cpp:140): by race; `size` for none of them is not reachable (the default is 6).
pub fn default_size(race: u16) -> f32 {
    match race {
        1 => 6.0,
        2 => 7.0,
        3 => 6.0,
        4 => 5.0,
        5 => 6.0,
        6 => 5.0,
        7 => 5.5,
        8 => 4.0,
        9 => 8.0,
        10 => 9.0,
        11 => 3.5,
        12 => 3.0,
        128 => 6.0,
        130 => 7.0,
        330 => 5.0,
        522 => 5.0,
        _ => 6.0,
    }
}

/// What `CalcBonuses` leaves in the stat fields of a merc.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MercStats {
    pub str_: i32,
    pub sta: i32,
    pub agi: i32,
    pub dex: i32,
    pub int: i32,
    pub wis: i32,
    pub cha: i32,
    pub mr: i32,
    pub fr: i32,
    pub dr: i32,
    pub pr: i32,
    pub cr: i32,
    pub corrup: i32,
    pub atk: i32,
    pub ac: i32,
}

/// `Merc::CalcSTR`, `Merc::CalcSTA`, `Merc::CalcAGI`, `Merc::CalcDEX`, `Merc::CalcINT`, `Merc::CalcWIS`,
/// `Merc::CalcCHA`, `Merc::CalcMR`, `Merc::CalcFR`, `Merc::CalcDR`, `Merc::CalcPR`, `Merc::CalcCR`: the base plus
/// the item and spell bonuses, not under 1.
fn stat(base: i32, item: i32, spell: i32) -> i32 {
    (base + item + spell).max(1)
}

/// `Merc::CalcBonuses`' stats of `n` (merc.cpp:293-453), with `Merc::CalcCorrup`, `Merc::CalcATK` and
/// `Merc::CalcAC`: `leadership_offense` is `Merc::GroupLeadershipAAOffenseEnhancement`.
pub fn calc_stats(n: &Npc, leadership_offense: i32) -> MercStats {
    let c = &n.npc_type.combat;
    let zero = StatBonuses::default();
    let i = n.item_bonuses.as_deref().unwrap_or(&zero);
    let s = &n.mob.buffs.stats;
    MercStats {
        str_: stat(c.strength, i.str, s.str),
        sta: stat(c.stamina, i.sta, s.sta),
        agi: stat(c.agility, i.agi, s.agi),
        dex: stat(c.dexterity, i.dex, s.dex),
        int: stat(c.intelligence, i.int, s.int),
        wis: stat(c.wisdom, i.wis, s.wis),
        cha: stat(c.charisma, i.cha, s.cha),
        mr: stat(c.resists[0], i.mr, s.mr),
        fr: stat(c.resists[1], i.fr, s.fr),
        cr: stat(c.resists[2], i.cr, s.cr),
        pr: stat(c.resists[3], i.pr, s.pr),
        dr: stat(c.resists[4], i.dr, s.dr),
        // CalcCorrup is not held to 1
        corrup: c.resists[5] + i.corrup + s.corrup,
        atk: c.atk + i.atk + s.atk + leadership_offense,
        // spell AC bonuses are added directly to the natural total
        ac: c.ac + s.ac,
    }
}

/// The five `Character:` rates the regeneration reads.
#[derive(Clone, Copy, Debug)]
pub struct RegenRules {
    pub hp_mult: i64,
    pub mana_mult: i64,
    pub end_mult: i64,
    pub hp_cap: i64,
    pub mana_cap: i64,
    pub end_cap: i64,
}

/// `Merc::CalcHPRegen` (merc.cpp:456)
pub fn calc_hp_regen(n: &Npc, leadership_regen: i32, hp_mult: i64) -> i64 {
    let item = n.item_bonuses.as_deref().map_or(0, |b| b.hp_regen);
    let regen = n.npc_type.combat.hp_regen
        + item
        + n.mob.buffs.stats.hp_regen
        + i64::from(leadership_regen);
    regen * hp_mult / 100
}

/// `Merc::CalcHPRegenCap` (merc.cpp:464)
pub fn calc_hp_regen_cap(n: &Npc, item_cap_rule: i64, hp_mult: i64) -> i64 {
    let zero = StatBonuses::default();
    let i = n.item_bonuses.as_deref().unwrap_or(&zero);
    let mut cap = item_cap_rule + i64::from(i.more.heroic_sta / 25);
    cap += i64::from(n.mob.buffs.stats.more.item_hp_regen_cap + i.more.item_hp_regen_cap);
    cap * hp_mult / 100
}

/// `Merc::CalcBaseManaRegen` (merc.cpp:537): `sitting` is `IsSitting()`, `meditate` the `GetSkill` when it
/// `HasSkill`, else 0.
pub fn calc_base_mana_regen(level: i32, sitting: bool, meditate: i32) -> i64 {
    if sitting && meditate > 0 {
        i64::from(((meditate / 10) + (level - (level / 4))) / 4 + 4)
    } else {
        2
    }
}

/// `Merc::CalcManaRegen` (merc.cpp:554) without its side effects: `sitting`, the Meditate skill (0 for none)
/// and the final rate. Only a caster regenerates.
pub fn calc_mana_regen(n: &Npc, sitting: bool, meditate: i64, mana_mult: i64) -> i64 {
    let zero = StatBonuses::default();
    let i = n.item_bonuses.as_deref().unwrap_or(&zero);
    let bonus = n.mob.buffs.stats.more.mana_regen + i.more.mana_regen;
    let mut regen = n.npc_type.combat.mana_regen + bonus;
    if sitting && meditate > 0 {
        regen += meditate / 10;
    }
    match n.class_ {
        5 | 8 | 11..=14 => regen += i64::from(i.more.heroic_int / 25),
        2..=4 | 6 | 10 | 15 => regen += i64::from(i.more.heroic_wis / 25),
        _ => regen = 0,
    }
    regen * mana_mult / 100
}

/// `Merc::CalcManaRegenCap` (merc.cpp:587)
pub fn calc_mana_regen_cap(n: &Npc, item_cap_rule: i64, mana_mult: i64) -> i64 {
    let zero = StatBonuses::default();
    let i = n.item_bonuses.as_deref().unwrap_or(&zero);
    let mut cap = item_cap_rule;
    match n.class_ {
        5 | 8 | 11..=14 => cap += i64::from(i.more.heroic_int / 25),
        2..=4 | 6 | 10 | 15 => cap += i64::from(i.more.heroic_wis / 25),
        _ => {}
    }
    cap * mana_mult / 100
}

/// `Merc::CalcEnduranceRegen` (merc.cpp:692)
pub fn calc_endurance_regen(n: &Npc, end_mult: i64) -> i64 {
    let item = n.item_bonuses.as_deref().map_or(0, |b| b.endurance_regen);
    let regen =
        i64::from(i32::from(n.level) * 4 / 10) + 2 + n.mob.buffs.stats.endurance_regen + item;
    regen * end_mult / 100
}

/// `Merc::CalcEnduranceRegenCap` (merc.cpp:699)
pub fn calc_endurance_regen_cap(n: &Npc, item_cap_rule: i64, end_mult: i64) -> i64 {
    let zero = StatBonuses::default();
    let i = n.item_bonuses.as_deref().unwrap_or(&zero);
    let cap = item_cap_rule
        + i64::from(
            i.more.heroic_str / 25 + i.heroic_dex / 25 + i.heroic_agi / 25 + i.more.heroic_sta / 25,
        );
    cap * end_mult / 100
}

/// `Merc::SetEndurance` (merc.cpp:705): held between 0 and the maximum.
pub fn set_endurance(n: &mut Npc, new_end: i64) {
    n.mob.endurance = new_end.clamp(0, n.mob.max_end.max(0));
}

/// `Merc::CalcBaseEndurance` (merc.cpp:620), the pre-SoD branch (a merc's client version is Titanium).
pub fn calc_base_endurance(level: i32, stats: &MercStats) -> i64 {
    i64::from(crate::bot::vitals::base_endurance(
        level,
        [stats.str_, stats.sta, stats.dex, stats.agi],
        0,
        false,
    ))
}

/// `Merc::CalcMaxHP`, `Merc::CalcBaseHP`, `Merc::CalcMaxMana`, `Merc::CalcBaseMana` and `Merc::CalcMaxEndurance`
/// (merc.cpp:473-620): the new maxima go into `n`, the
/// current values are held to them and to the percent caps of the buffs.
pub fn calc_max_vitals(n: &mut Npc, lead: Leadership) {
    let zero = StatBonuses::default();
    let item = n.item_bonuses.as_deref().unwrap_or(&zero).clone();
    let spell = n.mob.buffs.stats.clone();
    let stats = calc_stats(n, 0);
    // CalcMaxHP
    let mut hp = n.npc_type.max_hp + item.hp;
    let nd = 10000 + spell.percent_max_hp_change + item.percent_max_hp_change;
    hp = (hp as f32 * nd as f32 / 10000.0) as i64;
    hp += spell.flat_max_hp_change + item.flat_max_hp_change;
    hp += i64::from(lead.health);
    n.mob.max_hp = hp;
    n.mob.current_hp = n.mob.current_hp.min(hp);
    let cap = i64::from(spell.hp_perc_cap[0]);
    if cap != 0 {
        let hp_cap = hp * cap / 100;
        let amount = i64::from(spell.hp_perc_cap[1]);
        if n.mob.current_hp > hp_cap || (amount != 0 && n.mob.current_hp > amount) {
            n.mob.current_hp = hp_cap;
        }
    }
    // CalcMaxMana: the caster classes
    let mana = if matches!(n.class_, 5 | 8 | 11..=14 | 2..=4 | 6 | 10 | 15) {
        n.npc_type.combat.mana + item.mana + spell.mana + i64::from(lead.mana)
    } else {
        0
    };
    n.mob.max_mana = mana.max(0);
    n.mob.mana = n.mob.mana.min(n.mob.max_mana);
    let cap = i64::from(spell.mana_perc_cap[0]);
    if cap != 0 {
        let mana_cap = n.mob.max_mana * cap / 100;
        let amount = i64::from(spell.mana_perc_cap[1]);
        if n.mob.mana > mana_cap || (amount != 0 && n.mob.mana > amount) {
            n.mob.mana = mana_cap;
        }
    }
    // CalcMaxEndurance
    let end = calc_base_endurance(i32::from(n.level), &stats) + spell.endurance + item.endurance;
    n.mob.max_end = end.max(0);
    n.mob.endurance = n.mob.endurance.min(n.mob.max_end);
    let cap = i64::from(spell.end_perc_cap[0]);
    if cap != 0 {
        let end_cap = n.mob.max_end * cap / 100;
        let amount = i64::from(spell.end_perc_cap[1]);
        if n.mob.endurance > end_cap || (amount != 0 && n.mob.endurance > amount) {
            n.mob.endurance = end_cap;
        }
    }
}

impl Server {
    /// `Merc::HasSkill` / `Merc::CanHaveSkill` (merc.cpp:788-795): a skill the class has at the top level and a
    /// value of; `Merc::MaxSkill` (:797) is the class's cap at a level.
    pub fn merc_can_have_skill(&self, class: u8, skill: usize) -> bool {
        self.combat_data
            .cap(class, self.rules.i("Character:MaxLevel") as u8, skill)
            > 0
    }

    /// `Merc::MaxSkill`
    pub fn merc_max_skill(&self, skill: usize, class: u8, level: u8) -> u16 {
        self.combat_data.cap(class, level, skill)
    }

    /// `GetSkill(Meditate)` when `HasSkill`, else 0
    fn merc_meditate_skill(&self, n: &Npc) -> i64 {
        let skill = i64::from(self.merc_max_skill(SKILL_MEDITATE, n.class_, n.level));
        if skill > 0 && self.merc_can_have_skill(n.class_, SKILL_MEDITATE) {
            skill
        } else {
            0
        }
    }

    /// The leadership AAs of the group of the merc `id`: `Group::GroupCount` and the leader's ranks.
    pub(crate) fn merc_leadership(&self, id: u16) -> Leadership {
        let Some(name) = self.mob_latin1_name(id) else {
            return Leadership::default();
        };
        self.groups
            .get_group_by_client_name(&name)
            .map_or_else(Leadership::default, |g| {
                Leadership::of_group(g.count(), &g.leader_aas)
            })
    }

    /// `Merc::CalcBonuses`' last three steps for the merc `id`: `CalcMaxHP`, `CalcMaxMana`, `CalcMaxEndurance`.
    pub(crate) fn merc_calc_vitals(&mut self, id: u16) {
        let lead = self.merc_leadership(id);
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            calc_max_vitals(n, lead);
        }
    }

    /// The `Character:` rates of the regeneration.
    fn merc_regen_rules(&self) -> RegenRules {
        RegenRules {
            hp_mult: i64::from(self.rules.i("Character:HPRegenMultiplier")),
            mana_mult: i64::from(self.rules.i("Character:ManaRegenMultiplier")),
            end_mult: i64::from(self.rules.i("Character:EnduranceRegenMultiplier")),
            hp_cap: i64::from(self.rules.i("Character:ItemHealthRegenCap")),
            mana_cap: i64::from(self.rules.i("Character:ItemManaRegenCap")),
            end_cap: i64::from(self.rules.i("Character:ItemEnduranceRegenCap")),
        }
    }

    /// The `tic_timer` block of `Merc::Process` (merc.cpp:873-905): the rest timer, `Merc::CalcRestState`, then the
    /// regeneration of hit points, mana and endurance.
    pub(crate) fn merc_tic(&mut self, id: u16) {
        // not engaged: the clients get the position (`SentPositionPacket`) before the rest timer starts
        if self.entity.npcs.get(&id).is_some_and(|n| !n.is_engaged()) {
            self.merc_sent_position_packet(id);
        }
        let rest_enabled = self.rules.b("Character:RestRegenEnabled");
        let rest_secs = self.rules.i("Character:RestRegenTimeToActivate");
        let r = self.merc_regen_rules();
        let fast = self.zone.as_ref().map_or([1; 3], |z| {
            [
                i64::from(z.newzone_data.fast_regen_hp).max(1),
                i64::from(z.newzone_data.fast_regen_mana).max(1),
                i64::from(z.newzone_data.fast_regen_endurance).max(1),
            ]
        });
        let lead = self.merc_leadership(id);
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let meditate = self.merc_meditate_skill(n);
        // a detrimental buff with tics left that does not allow rest (`IsRestAllowedSpell`)
        let blocked = n.mob.buffs.slots.iter().flatten().any(|b| {
            b.row.ticsremaining > 0
                && self
                    .spells
                    .get(b.row.spell_id)
                    .is_some_and(|s| !s.is_beneficial() && s.extra.ints.allow_rest == 0)
        });
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let engaged = n.is_engaged();
        let sitting = crate::merc_update::is_sitting(n);
        let Some(m) = n.merc.as_deref_mut() else {
            return;
        };
        // not engaged and no rest timer: start it
        if !engaged && !m.ai.rest.enabled() {
            m.ai.rest.start((rest_secs as u32).wrapping_mul(1000));
        }
        // CalcRestState
        if rest_enabled {
            m.ai.rest_regen = [0; 3];
            if !engaged && sitting && m.ai.rest.check_reset(false) && !blocked {
                m.ai.rest_regen = [
                    6 * (n.mob.max_hp / fast[0]),
                    6 * (n.mob.max_mana / fast[1]),
                    6 * (n.mob.max_end / fast[2]),
                ];
            }
        }
        let rest = m.ai.rest_regen;
        if n.mob.current_hp < n.mob.max_hp {
            let regen = calc_hp_regen(n, lead.regen, r.hp_mult);
            n.mob.current_hp = (n.mob.current_hp + regen + rest[0]).min(n.mob.max_hp);
        }
        if n.mob.mana < n.mob.max_mana {
            let regen = calc_mana_regen(n, sitting, meditate, r.mana_mult);
            n.mob.mana = (n.mob.mana + regen + rest[1]).clamp(0, n.mob.max_mana);
        }
        if n.mob.endurance < n.mob.max_end {
            let regen = calc_endurance_regen(n, r.end_mult);
            let end = n.mob.endurance + regen + rest[2];
            set_endurance(n, end);
        }
    }
}

impl Server {
    /// `Mob::SendHPUpdate` for a merc: the clients that target it, and its group, when the percent changed.
    pub(crate) fn merc_send_hp_update(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let (hp, max) = (n.current_hp, n.max_hp);
        let pct = (hp.max(0) * 100 / max.max(1)) as i32;
        let Some(m) = n.merc.as_deref_mut() else {
            return;
        };
        m.ai.hp_update.start(0);
        if pct == m.ai.last_hp_percent {
            return;
        }
        m.ai.last_hp_percent = pct;
        let packet = crate::combat::mob_health(id, hp, max);
        for c in self.entity.clients.values_mut() {
            if c.combat.target == Some(id) {
                c.queue(eq_rof2::ops::OP_MobHealth, packet.clone());
            }
        }
        self.send_hp_packets_from(id);
    }

    /// `Merc::DoEnduranceUpkeep` (merc.cpp:717): the endurance each buff with an upkeep costs every second,
    /// less the reduction of the spell and item bonuses; a buff the merc cannot pay for fades.
    pub(crate) fn merc_do_endurance_upkeep(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if !n.mob.buffs.endur_upkeep {
            return;
        }
        let reduction = n.mob.buffs.stats.endurance_reduction
            + n.item_bonuses
                .as_deref()
                .map_or(0, |b| b.endurance_reduction);
        let endurance = n.mob.endurance;
        let upkeeps: Vec<(usize, i64)> = n
            .mob
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, b)| {
                let u = i64::from(
                    self.spells
                        .get(b.as_ref()?.row.spell_id)?
                        .formula
                        .endurance_upkeep,
                );
                (u > 0).then_some((slot, u))
            })
            .collect();
        let has_effect = !upkeeps.is_empty();
        let (mut sum, mut unpaid) = (0i64, vec![]);
        for (slot, mut upkeep) in upkeeps {
            if reduction > 0 {
                if upkeep <= reduction {
                    continue;
                }
                upkeep -= reduction;
            }
            if upkeep + sum > endurance {
                unpaid.push(slot);
            } else {
                sum += upkeep;
            }
        }
        for slot in unpaid {
            self.fade_spell_buff(id, slot);
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            if sum != 0 {
                let end = n.mob.endurance - sum;
                set_endurance(n, end);
            }
            if !has_effect {
                n.mob.buffs.endur_upkeep = false;
            }
        }
    }

    /// The `send_hp_update_timer` and `endupkeep_timer` blocks of `Merc::Process` (merc.cpp:913-921).
    pub(crate) fn merc_timers(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let alive = n.current_hp > 0;
        let Some(m) = n.merc.as_deref_mut() else {
            return;
        };
        let hp_due = m.ai.hp_update.check();
        let end_due = m.ai.endupkeep.check() && alive;
        if hp_due {
            self.merc_send_hp_update(id);
        }
        if end_due {
            self.merc_do_endurance_upkeep(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// merc.cpp:202-290: nothing under 3 members, then the rank's value; ranks past the table give 0.
    #[test]
    fn leadership_needs_three_members() {
        let mut ranks = [0u32; 16];
        ranks[crate::leadership::GROUP_AA_HEALTH_ENHANCEMENT] = 3;
        ranks[crate::leadership::GROUP_AA_MANA_ENHANCEMENT] = 2;
        ranks[crate::leadership::GROUP_AA_HEALTH_REGENERATION] = 1;
        ranks[crate::leadership::GROUP_AA_OFFENSE_ENHANCEMENT] = 5;
        assert_eq!(Leadership::of_group(2, &ranks), Leadership::default());
        assert_eq!(
            Leadership::of_group(3, &ranks),
            Leadership {
                health: 100,
                mana: 60,
                regen: 4,
                offense: 40
            }
        );
        ranks[crate::leadership::GROUP_AA_OFFENSE_ENHANCEMENT] = 6;
        assert_eq!(Leadership::of_group(6, &ranks).offense, 0);
    }

    /// merc.cpp:140: sizes by race, 6 for the rest.
    #[test]
    fn default_sizes() {
        assert_eq!(default_size(10), 9.0);
        assert_eq!(default_size(7), 5.5);
        assert_eq!(default_size(999), 6.0);
    }

    /// merc.cpp:537-552: 2 unless sitting with Meditate: `(skill/10 + level - level/4) / 4 + 4`.
    #[test]
    fn base_mana_regen_sits_with_meditate() {
        assert_eq!(calc_base_mana_regen(40, false, 100), 2);
        assert_eq!(calc_base_mana_regen(40, true, 0), 2);
        assert_eq!(calc_base_mana_regen(40, true, 100), (10 + 30) / 4 + 4);
    }

    /// merc.cpp:473-620: the maxima of a merc of 1000 type hit points in a group of three whose leader has the
    /// health enhancement AA at rank 3 (+100), and the pre-SoD endurance of four stats of 1 at level 20.
    #[test]
    fn the_maxima_take_the_group_leadership() {
        let (mut s, _o, m, _n) = crate::merc_process::tests::world(1, vec![]);
        s.groups
            .groups
            .get_mut(&5)
            .unwrap()
            .add_member("Third".into(), 11, false);
        s.groups.groups.get_mut(&5).unwrap().leader_aas
            [crate::leadership::GROUP_AA_HEALTH_ENHANCEMENT] = 3;
        s.merc_calc_vitals(m);
        let n = &s.entity.npcs[&m];
        assert_eq!(n.max_hp, 1100);
        assert_eq!(n.max_mana, 0, "a warrior has none");
        assert_eq!(n.max_end, 20 * 15 + 3 * 20 / 40);
        assert_eq!(calc_stats(n, 0).str_, 1, "a stat is not under 1");
    }

    /// A buff change (`Mob::CalcBonuses`) runs `Merc::CalcMaxHP` and the rest, with the group leadership: before, it ran
    /// the NPC's and the maximum fell back to the type's.
    #[test]
    fn a_buff_change_keeps_the_mercs_maxima() {
        let (mut s, _o, m, _n) = crate::merc_process::tests::world(1, vec![]);
        s.groups
            .groups
            .get_mut(&5)
            .unwrap()
            .add_member("Third".into(), 11, false);
        s.groups.groups.get_mut(&5).unwrap().leader_aas
            [crate::leadership::GROUP_AA_HEALTH_ENHANCEMENT] = 3;
        s.merc_calc_vitals(m);
        assert_eq!(s.entity.npcs[&m].max_hp, 1100);
        s.recalculate_buffs(m);
        let n = &s.entity.npcs[&m];
        assert_eq!(n.max_hp, 1100, "the leadership still counts");
        assert_eq!(
            n.max_end,
            20 * 15 + 3 * 20 / 40,
            "the endurance is the merc's"
        );
    }

    /// `GetSTR()` ... `GetCHA()` and the resists of a merc are what `Merc::CalcBonuses` left (the type, the items and
    /// the buffs, not under 1): before, combat read the NPC row's.
    #[test]
    fn a_mercs_combat_stats_are_the_calculated_ones() {
        let (mut s, _o, m, _n) = crate::merc_process::tests::world(1, vec![]);
        {
            let n = s.entity.npcs.get_mut(&m).unwrap();
            let t = &mut std::sync::Arc::make_mut(&mut n.npc_type).combat;
            t.strength = 80;
            t.resists[0] = 30;
            n.mob.buffs.stats.str = 10;
            n.mob.buffs.stats.mr = 2;
            n.item_bonuses = Some(Box::new(StatBonuses {
                str: 5,
                mr: 3,
                ..Default::default()
            }));
        }
        let n = &s.entity.npcs[&m];
        let mob = crate::combat::npc_mob(n, &s.combat_data, &s.rules);
        assert_eq!(mob.str, 95);
        assert_eq!(mob.mr, 35);
        assert_eq!(mob.sta, 1, "a stat is not under 1");
    }

    /// merc.cpp:873-905: after the tic a hurt merc regains its hit point regen, and its endurance
    /// `level * 4 / 10 + 2`.
    #[test]
    fn the_tic_regenerates() {
        let (mut s, _o, m, _n) = crate::merc_process::tests::world(1, vec![]);
        s.merc_calc_vitals(m);
        {
            let n = s.entity.npcs.get_mut(&m).unwrap();
            std::sync::Arc::make_mut(&mut n.npc_type).combat.hp_regen = 7;
            n.mob.current_hp = 500;
            n.mob.endurance = 0;
        }
        s.merc_tic(m);
        let n = &s.entity.npcs[&m];
        assert_eq!(n.mob.current_hp, 507);
        assert_eq!(n.mob.endurance, 10);
        assert_eq!(calc_endurance_regen_cap(n, 15, 100), 15);
    }
}
