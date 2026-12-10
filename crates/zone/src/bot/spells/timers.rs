//! A bot's recast timers: `BotTimer` (bot_structs.h:100), `Bot::SetSpellRecastTimer` / `GetSpellRecastTimer` /
//! `GetSpellRecastRemainingTime` / `CheckSpellRecastTimer` / `ClearExpiredTimers` / `CalcSpellRecastTimer`
//! (bot.cpp:8896-9000, 9219, 9348). The functions take the current time (`Timer::GetCurrentTime`, ms) and the
//! spell's `timer_id`, so they stay pure; the caller gives `spells[spell_id].timer_id` and `recast_time`.

/// `BotTimer`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotTimer {
    pub timer_id: u32,
    /// the time (ms) the timer ends
    pub timer_value: u32,
    pub recast_time: u32,
    pub is_spell: bool,
    pub is_disc: bool,
    pub spell_id: u16,
    pub is_item: bool,
    pub item_id: u32,
}

/// `bot_timers`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotTimers(pub Vec<BotTimer>);

/// `Bot::CalcSpellRecastTimer` (bot.cpp:9219): the longer of the recast and recovery time, 0 for neither.
pub fn calc_spell_recast_timer(recast_time: u32, recovery_time: u32) -> u32 {
    if recast_time == 0 && recovery_time == 0 {
        0
    } else if recovery_time > recast_time {
        recovery_time
    } else {
        recast_time
    }
}

impl BotTimers {
    fn matches(t: &BotTimer, spell_id: u16, spell_timer_id: u32) -> bool {
        t.is_spell
            && (spell_id == 0
                || (spell_timer_id != 0 && spell_timer_id == t.timer_id)
                || t.spell_id == spell_id)
    }

    /// `Bot::ClearExpiredTimers` (bot.cpp:9348): the timers that ended are dropped.
    pub fn clear_expired(&mut self, now: u32) {
        self.0.retain(|t| t.timer_value >= now);
    }

    /// `Bot::GetSpellRecastTimer` (bot.cpp:8941): the end time of the spell's timer (the first that is the spell's or
    /// shares its timer id); 0 for none. With `spell_id` 0 the first spell timer.
    pub fn get_spell_recast_timer(&self, spell_id: u16, spell_timer_id: u32) -> u32 {
        self.0
            .iter()
            .find(|t| Self::matches(t, spell_id, spell_timer_id))
            .map_or(0, |t| t.timer_value)
    }

    /// `Bot::GetSpellRecastRemainingTime` (bot.cpp:8974)
    pub fn get_spell_recast_remaining_time(
        &self,
        spell_id: u16,
        spell_timer_id: u32,
        now: u32,
    ) -> u32 {
        self.get_spell_recast_timer(spell_id, spell_timer_id)
            .saturating_sub(now)
    }

    /// `Bot::CheckSpellRecastTimer` (bot.cpp:9248 area, 8985): expired timers go first; true when the spell may be cast.
    pub fn check_spell_recast_timer(
        &mut self,
        spell_id: u16,
        spell_timer_id: u32,
        now: u32,
    ) -> bool {
        self.clear_expired(now);
        self.get_spell_recast_timer(spell_id, spell_timer_id) < now
    }

    /// `Bot::SetSpellRecastTimer` (bot.cpp:8896): a new timer for a spell that has none running, else the running
    /// one (the spell's or one sharing its timer id) is restarted. `recast_delay` 0 is `CalcSpellRecastTimer`.
    pub fn set_spell_recast_timer(
        &mut self,
        spell_id: u16,
        spell_timer_id: u32,
        recast_time: u32,
        recovery_time: u32,
        recast_delay: u32,
        now: u32,
    ) {
        let recast_delay = if recast_delay == 0 {
            calc_spell_recast_timer(recast_time, recovery_time)
        } else {
            recast_delay
        };
        if self.check_spell_recast_timer(spell_id, spell_timer_id, now) {
            self.0.push(BotTimer {
                timer_id: spell_timer_id,
                timer_value: now.wrapping_add(recast_delay),
                recast_time: recast_delay,
                is_spell: true,
                is_disc: false,
                spell_id,
                is_item: false,
                item_id: 0,
            });
        } else if let Some(t) = self.0.iter_mut().find(|t| {
            t.is_spell
                && ((spell_timer_id != 0 && spell_timer_id == t.timer_id) || t.spell_id == spell_id)
        }) {
            t.timer_value = now.wrapping_add(recast_delay);
            t.recast_time = recast_delay;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// bot.cpp:9219: the longer of recast and recovery.
    #[test]
    fn the_recast_delay_is_the_longer_time() {
        assert_eq!(calc_spell_recast_timer(0, 0), 0);
        assert_eq!(calc_spell_recast_timer(6000, 1500), 6000);
        assert_eq!(calc_spell_recast_timer(500, 1500), 1500);
    }

    /// bot.cpp:8896-9000: a timer is made, found by spell id or shared timer id, restarted by a second set, and
    /// dropped once it ended (`CheckSpellRecastTimer` clears the expired first).
    #[test]
    fn spell_recast_timers_start_restart_and_expire() {
        let mut t = BotTimers::default();
        let now = 10_000;
        assert!(
            t.check_spell_recast_timer(100, 0, now),
            "no timer: castable"
        );
        t.set_spell_recast_timer(100, 7, 6000, 0, 0, now);
        assert_eq!(t.0.len(), 1);
        assert_eq!(t.get_spell_recast_timer(100, 7), 16_000);
        assert_eq!(t.get_spell_recast_remaining_time(100, 7, 12_000), 4000);
        assert!(!t.check_spell_recast_timer(100, 7, 12_000));
        // another spell that shares the timer id is held too; an unrelated one is not
        assert!(!t.check_spell_recast_timer(101, 7, 12_000));
        assert!(t.check_spell_recast_timer(102, 0, 12_000));
        // a second set restarts it (no second timer)
        t.set_spell_recast_timer(100, 7, 6000, 0, 3000, 12_000);
        assert_eq!(t.0.len(), 1);
        assert_eq!(t.get_spell_recast_timer(100, 7), 15_000);
        // it ended: castable again, and the timer is gone
        assert!(t.check_spell_recast_timer(100, 7, 15_001));
        assert!(t.0.is_empty());
    }
}
