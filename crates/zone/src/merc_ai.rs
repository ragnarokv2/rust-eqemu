//! What a `Merc` keeps for its AI (zone/merc.h: `AIautocastspell_timer`, `endupkeep_timer`, `rest_timer`,
//! `confidence_timer`, `check_target_timer`, `_hatedCount`, `_check_confidence`, `_lost_confidence`, `timers`)
//! and the parts of the AI that need no server: the stance test, the cast chance by spell type, the
//! confidence rules and the area nuke thresholds. The AI itself is `merc_process.rs` (`Merc::Process`,
//! `AI_Process`), the spells `merc_cast.rs`.

use std::collections::HashMap;

use crate::timer::Timer;

/// `AIautocastspell_timer->GetSetAtTrigger()`: `NPC::AI_Start` and `Merc::AI_Start` (which runs before the spells
/// are loaded) leave the timer at 1000 ms, and `Start(ms, false)` never changes it.
pub const AUTOCAST_TRIGGER: u32 = 1000;
/// zone/merc.h `MercAISpellRange`
pub const MERC_AI_SPELL_RANGE: f32 = 100.0;
/// zone/merc.h `TANK`, `HEALER`, `MELEEDPS`, `CASTERDPS`
pub const TANK: u8 = 1;
pub const HEALER: u8 = 2;
pub const MELEEDPS: u8 = 9;
pub const CASTERDPS: u8 = 12;

/// common/emu_constants.h `Stance`
pub mod stance {
    pub const BALANCED: u32 = 2;
    pub const BURN: u32 = 7;
    pub const AE_BURN: u32 = 9;
}

/// common/spdat.h `SpellTypes` (the bits `merc_spell_list_entries.type` holds)
pub mod spell_type {
    pub const NUKE: u32 = 1 << 0;
    pub const HEAL: u32 = 1 << 1;
    pub const BUFF: u32 = 1 << 3;
    pub const ESCAPE: u32 = 1 << 4;
    pub const IN_COMBAT_BUFF: u32 = 1 << 10;
    pub const CURE: u32 = 1 << 15;
    pub const RESURRECT: u32 = 1 << 16;
}

/// `MercTimer::timertype`
pub const TIMER_SPELL: u8 = 1;
pub const TIMER_DISCIPLINE: u8 = 2;

/// The AI state of one merc.
#[derive(Clone, Debug)]
pub struct MercAi {
    /// `AIautocastspell_timer`: `NPC::AI_Start` makes it 1000 ms and disabled; `Merc::AI_Start` runs before the
    /// spells are loaded, so that stays its `GetSetAtTrigger`; `LoadMercenarySpells` triggers it.
    pub autocast: Timer,
    /// `endupkeep_timer(1000)`
    pub endupkeep: Timer,
    /// `rest_timer(1)`, disabled by the constructor
    pub rest: Timer,
    /// `confidence_timer(6000)`: a `Timer` starts enabled
    pub confidence: Timer,
    /// `check_target_timer(2000)`
    pub check_target: Timer,
    /// `send_hp_update_timer(2000)`
    pub hp_update: Timer,
    /// `last_hp_percent` of `SendHPUpdate`
    pub last_hp_percent: i32,
    /// `_hatedCount`, `_check_confidence`, `_lost_confidence`
    pub hated_count: i32,
    pub check_confidence: bool,
    pub lost_confidence: bool,
    /// `RestRegenHP`, `RestRegenMana`, `RestRegenEndurance`
    pub rest_regen: [i64; 3],
    /// `m_player_state` (`PlayerState::Aggressive` is the only bit the AI sets)
    pub player_state: u32,
    /// `hidden` (`Merc::TryHide`)
    pub hidden: bool,
    /// `evade_timer`: a rogue's, started by the constructor (`Start()`: due at once)
    pub evade: Timer,
    /// `timers`: recast timers by `timer_id` (type, spell id, the time the timer allows a cast)
    pub timers: HashMap<u16, (u8, u16, u64)>,
}

impl Default for MercAi {
    fn default() -> Self {
        let mut autocast = Timer::new(1000);
        autocast.disable();
        let mut rest = Timer::new(1);
        rest.disable();
        MercAi {
            autocast,
            endupkeep: Timer::new(1000),
            rest,
            confidence: Timer::new(6000),
            check_target: Timer::new(2000),
            hp_update: Timer::new(2000),
            last_hp_percent: 0,
            hated_count: 0,
            check_confidence: false,
            lost_confidence: false,
            rest_regen: [0; 3],
            player_state: 0,
            hidden: false,
            evade: Timer::disabled(),
            timers: HashMap::new(),
        }
    }
}

impl MercAi {
    /// The state `Merc::Merc` leaves: a rogue starts its `evade_timer`.
    pub fn new(class: u8) -> Self {
        let mut ai = Self::default();
        if class == 9 {
            ai.evade.start(0);
        }
        ai
    }

    /// `Merc::SetSpellRecastTimer` / `Merc::SetDisciplineRecastTimer`: a timer id of 0 sets nothing.
    pub fn set_timer(&mut self, kind: u8, timer_id: u16, spell_id: u16, delay: u32, now: u64) {
        if timer_id > 0 {
            self.timers.insert(
                timer_id,
                (kind, spell_id, now.wrapping_add(u64::from(delay))),
            );
        }
    }

    /// `Merc::GetSpellRecastTimer` / `Merc::GetDisciplineRecastTimer`: when the timer allows a cast, 0 for none.
    pub fn timer_time(&self, timer_id: u16) -> u64 {
        if timer_id == 0 {
            return 0;
        }
        self.timers.get(&timer_id).map_or(0, |t| t.2)
    }

    /// `Merc::GetDisciplineRemainingTime` (zone/merc.cpp:3653): the milliseconds left on the discipline's timer.
    pub fn discipline_remaining(&self, timer_id: u16, now: u64) -> u32 {
        let at = self.timer_time(timer_id);
        if timer_id > 0 && at > now {
            (at - now) as u32
        } else {
            0
        }
    }
}

/// `Merc::CheckStance` (zone/merc.cpp:2450): 0 is every stance, a positive one only that stance, a negative
/// one every stance but that.
pub fn check_stance(spell_stance: i16, merc_stance: u32) -> bool {
    let s = i32::from(spell_stance);
    s == 0 || (s > 0 && s as u32 == merc_stance) || (s < 0 && s.unsigned_abs() != merc_stance)
}

/// `Merc::GetChanceToCastBySpellType` (zone/merc.cpp:2319): the percent chance by class, 0 for the rest.
pub fn chance_to_cast(class: u8, spell_type: u32, engaged: bool) -> u8 {
    use spell_type::*;
    match (spell_type, class) {
        (NUKE, TANK | MELEEDPS | CASTERDPS) => 100,
        (HEAL, HEALER) => 100,
        (BUFF, HEALER) => {
            if engaged {
                0
            } else {
                100
            }
        }
        (IN_COMBAT_BUFF, TANK | MELEEDPS) => 50,
        (ESCAPE, MELEEDPS | CASTERDPS) => 100,
        _ => 0,
    }
}

/// `Merc::CheckConfidence`'s rating of one engaged mob by its con colour (`ConsiderColor`: gray 6, green 2,
/// light blue 18, dark blue 4, white 10, yellow 15, red 13); the other colours count 0.
pub fn con_rating(con: u32) -> f32 {
    match con {
        6 => 0.0,
        2 => 0.1,
        18 => 0.2,
        4 => 0.6,
        10 => 1.0,
        15 => 1.2,
        13 => 1.5,
        _ => 0.0,
    }
}

/// `Merc::CheckConfidence`: the percent chance to lose confidence given the total rating of the mobs
/// fighting it, by proficiency and tier: `25 - 5 * (tier - 1)` when `2 * proficiency` is below the rating.
pub fn confidence_loss_chance(proficiency: u8, tier: u8, rating: f32) -> i32 {
    if (2 * i32::from(proficiency)) as f32 > rating || (2 * i32::from(proficiency)) as f32 == rating
    {
        return 0;
    }
    25 - 5 * (i32::from(tier) - 1)
}

/// `GetBestMercSpellForAENuke` (zone/merc.cpp:3195): the chance to look for an area nuke at all, by stance.
pub fn ae_nuke_initial_chance(merc_stance: u32) -> i32 {
    match merc_stance {
        stance::AE_BURN => 50,
        stance::BALANCED => 25,
        _ => 0,
    }
}

/// The minimum number of targets of the targeted, point blank and rain area nukes by stance
/// (`GetBestMercSpellForTargetedAENuke`, `...PBAENuke`, `...AERainNuke`): (targeted, point blank, rain).
pub fn ae_nuke_min_targets(merc_stance: u32) -> (u8, u8, u8) {
    match merc_stance {
        stance::AE_BURN => (1, 2, 1),
        stance::BALANCED | stance::BURN => (2, 3, 2),
        // the other stances keep the initial values
        _ => (1, 1, 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// merc.cpp:3599-3670: a timer id of 0 holds nothing; a set timer allows a cast at its time and reports what is
    /// left of it.
    #[test]
    fn the_recast_timers_hold_their_time() {
        let mut ai = MercAi::default();
        ai.set_timer(TIMER_DISCIPLINE, 0, 5, 1000, 100);
        assert!(ai.timers.is_empty());
        ai.set_timer(TIMER_DISCIPLINE, 7, 5, 1000, 100);
        assert_eq!(ai.timer_time(7), 1100);
        assert_eq!(ai.discipline_remaining(7, 600), 500);
        assert_eq!(ai.discipline_remaining(7, 1100), 0);
        assert_eq!(ai.discipline_remaining(8, 600), 0);
    }

    /// merc.cpp:2450: stance 0 is every stance, +n only n, -n all but n.
    #[test]
    fn stances_match_the_spell_rows() {
        assert!(check_stance(0, 5));
        assert!(check_stance(2, 2));
        assert!(!check_stance(2, 3));
        assert!(!check_stance(-2, 2));
        assert!(check_stance(-2, 3));
    }

    /// merc.cpp:2319: nukes are 100 for the three fighting classes, heals for the healer, the healer's buffs
    /// only out of combat, in-combat buffs 50 for the tank and rogue, escapes 100 for rogue and wizard.
    #[test]
    fn the_cast_chance_is_by_class_and_type() {
        use spell_type::*;
        assert_eq!(chance_to_cast(TANK, NUKE, true), 100);
        assert_eq!(chance_to_cast(HEALER, NUKE, true), 0);
        assert_eq!(chance_to_cast(HEALER, HEAL, true), 100);
        assert_eq!(chance_to_cast(HEALER, BUFF, true), 0);
        assert_eq!(chance_to_cast(HEALER, BUFF, false), 100);
        assert_eq!(chance_to_cast(MELEEDPS, IN_COMBAT_BUFF, true), 50);
        assert_eq!(chance_to_cast(CASTERDPS, IN_COMBAT_BUFF, true), 0);
        assert_eq!(chance_to_cast(CASTERDPS, ESCAPE, true), 100);
        assert_eq!(chance_to_cast(TANK, CURE, true), 0);
    }

    /// merc.cpp:3780: confidence is lost with 25% less 5% per tier above the first, only when the mobs
    /// rate above twice the proficiency.
    #[test]
    fn confidence_follows_the_rating() {
        assert_eq!(confidence_loss_chance(2, 1, 4.0), 0);
        assert_eq!(confidence_loss_chance(2, 1, 4.2), 25);
        assert_eq!(confidence_loss_chance(2, 3, 5.0), 15);
        assert_eq!(con_rating(13), 1.5);
        assert_eq!(con_rating(6), 0.0);
    }
}
