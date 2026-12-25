//! A bot's recast timers: `BotTimer` (bot_structs.h:100), `Bot::SetSpellRecastTimer` / `GetSpellRecastTimer` /
//! `GetSpellRecastRemainingTime` / `CheckSpellRecastTimer` / `ClearExpiredTimers` / `CalcSpellRecastTimer`
//! (bot.cpp:8896-9000, 9219, 9348). The functions take the current time (`Timer::GetCurrentTime`, ms) and the
//! spell's `timer_id`, so they stay pure; the caller gives `spells[spell_id].timer_id` and `recast_time`.

use eq_db_repos::tables::bot_timers::BotTimers as BotTimersRow;

use crate::Server;
use crate::db::Db;

/// `BotTimer`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotTimer {
    pub timer_id: u32,
    /// the time (ms) the timer ends
    pub timer_value: u64,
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
    pub fn clear_expired(&mut self, now: u64) {
        self.0.retain(|t| t.timer_value >= now);
    }

    /// `Bot::GetSpellRecastTimer` (bot.cpp:8941): the end time of the spell's timer (the first that is the spell's or
    /// shares its timer id); 0 for none. With `spell_id` 0 the first spell timer.
    pub fn get_spell_recast_timer(&self, spell_id: u16, spell_timer_id: u32) -> u64 {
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
        now: u64,
    ) -> u32 {
        self.get_spell_recast_timer(spell_id, spell_timer_id)
            .saturating_sub(now) as u32
    }

    /// `Bot::CheckSpellRecastTimer` (bot.cpp:9248 area, 8985): expired timers go first; true when the spell may be cast.
    pub fn check_spell_recast_timer(
        &mut self,
        spell_id: u16,
        spell_timer_id: u32,
        now: u64,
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
        now: u64,
    ) {
        let recast_delay = if recast_delay == 0 {
            calc_spell_recast_timer(recast_time, recovery_time)
        } else {
            recast_delay
        };
        if self.check_spell_recast_timer(spell_id, spell_timer_id, now) {
            self.0.push(BotTimer {
                timer_id: spell_timer_id,
                timer_value: now.wrapping_add(u64::from(recast_delay)),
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
            t.timer_value = now.wrapping_add(u64::from(recast_delay));
            t.recast_time = recast_delay;
        }
    }
}

impl BotTimers {
    fn disc_matches(t: &BotTimer, spell_id: u16, spell_timer_id: u32) -> bool {
        t.is_disc
            && (spell_id == 0
                || (spell_timer_id != 0 && spell_timer_id == t.timer_id)
                || t.spell_id == spell_id)
    }

    fn item_matches(t: &BotTimer, item_id: u32, recast_type: i32) -> bool {
        t.is_item
            && (item_id == 0
                || (recast_type != 0 && recast_type as u32 == t.timer_id)
                || t.item_id == item_id)
    }

    /// `Bot::GetDisciplineReuseTimer` (bot.cpp:9055): the end time of the discipline's timer (0 for none).
    pub fn get_disc_reuse_timer(&self, spell_id: u16, spell_timer_id: u32) -> u64 {
        self.0
            .iter()
            .find(|t| Self::disc_matches(t, spell_id, spell_timer_id))
            .map_or(0, |t| t.timer_value)
    }

    /// `Bot::GetDisciplineReuseRemainingTime`
    pub fn get_disc_reuse_remaining_time(
        &self,
        spell_id: u16,
        spell_timer_id: u32,
        now: u64,
    ) -> u32 {
        self.get_disc_reuse_timer(spell_id, spell_timer_id)
            .saturating_sub(now) as u32
    }

    /// `Bot::CheckDisciplineReuseTimer`: expired timers go first; true when the discipline may be used.
    pub fn check_disc_reuse_timer(&mut self, spell_id: u16, spell_timer_id: u32, now: u64) -> bool {
        self.clear_expired(now);
        self.get_disc_reuse_timer(spell_id, spell_timer_id) < now
    }

    /// `Bot::SetDisciplineReuseTimer` (bot.cpp:9000): a new timer, else the running one restarted. `reuse` 0 is
    /// `CalcSpellRecastTimer`.
    pub fn set_disc_reuse_timer(
        &mut self,
        spell_id: u16,
        spell_timer_id: u32,
        recast_time: u32,
        recovery_time: u32,
        reuse: u32,
        now: u64,
    ) {
        let reuse = if reuse == 0 {
            calc_spell_recast_timer(recast_time, recovery_time)
        } else {
            reuse
        };
        if self.check_disc_reuse_timer(spell_id, spell_timer_id, now) {
            self.0.push(BotTimer {
                timer_id: spell_timer_id,
                timer_value: now.wrapping_add(u64::from(reuse)),
                recast_time: reuse,
                is_spell: false,
                is_disc: true,
                spell_id,
                is_item: false,
                item_id: 0,
            });
        } else if let Some(t) = self.0.iter_mut().find(|t| {
            t.is_disc
                && ((spell_timer_id != 0 && spell_timer_id == t.timer_id) || t.spell_id == spell_id)
        }) {
            t.timer_value = now.wrapping_add(u64::from(reuse));
            t.recast_time = reuse;
        }
    }

    /// `Bot::ClearDisciplineReuseTimer` (bot.cpp:9248): the running timers of the discipline (all with 0) end.
    pub fn clear_disc_reuse_timer(&mut self, spell_id: u16, spell_timer_id: u32, now: u64) {
        for t in self.0.iter_mut() {
            if t.is_disc && t.timer_value >= now && Self::disc_matches(t, spell_id, spell_timer_id)
            {
                t.timer_value = 0;
            }
        }
        self.clear_expired(now);
    }

    /// `Bot::ClearSpellRecastTimer`
    pub fn clear_spell_recast_timer(&mut self, spell_id: u16, spell_timer_id: u32, now: u64) {
        for t in self.0.iter_mut() {
            if t.is_spell && t.timer_value >= now && Self::matches(t, spell_id, spell_timer_id) {
                t.timer_value = 0;
            }
        }
        self.clear_expired(now);
    }

    /// `Bot::GetItemReuseTimer` (bot.cpp:9157): the end time of the item's timer (0 for none).
    pub fn get_item_reuse_timer(&mut self, item_id: u32, recast_type: i32, now: u64) -> u64 {
        let r = self
            .0
            .iter()
            .find(|t| Self::item_matches(t, item_id, recast_type))
            .map_or(0, |t| t.timer_value);
        self.clear_expired(now);
        r
    }

    /// `Bot::CheckItemReuseTimer`
    pub fn check_item_reuse_timer(&mut self, item_id: u32, recast_type: i32, now: u64) -> bool {
        self.clear_expired(now);
        self.get_item_reuse_timer(item_id, recast_type, now) < now
    }

    /// `Bot::GetItemReuseRemainingTime`
    pub fn get_item_reuse_remaining_time(
        &mut self,
        item_id: u32,
        recast_type: i32,
        now: u64,
    ) -> u32 {
        self.get_item_reuse_timer(item_id, recast_type, now)
            .saturating_sub(now) as u32
    }

    /// `Bot::SetItemReuseTimer(item_id, reuse_timer)` (bot.cpp:9100) of an item with `recast_delay` seconds (0: none)
    /// and `recast_type` (-1: the item's own timer).
    pub fn set_item_reuse_timer(
        &mut self,
        item_id: u32,
        recast_delay: i32,
        recast_type: i32,
        reuse: u32,
        now: u64,
    ) {
        if recast_delay <= 0 {
            return;
        }
        let ms = if reuse != 0 {
            reuse
        } else {
            recast_delay as u32 * 1000
        };
        if self.check_item_reuse_timer(item_id, recast_type, now) {
            self.0.push(BotTimer {
                timer_id: if recast_type == -1 {
                    item_id
                } else {
                    recast_type as u32
                },
                timer_value: now.wrapping_add(u64::from(ms)),
                recast_time: ms,
                is_spell: false,
                is_disc: false,
                spell_id: 0,
                is_item: true,
                item_id,
            });
        } else if let Some(t) = self.0.iter_mut().find(|t| {
            t.is_item
                && ((recast_type != 0 && recast_type as u32 == t.timer_id) || t.item_id == item_id)
        }) {
            t.timer_value = now.wrapping_add(u64::from(ms));
            t.recast_time = ms;
        }
    }

    /// `Bot::ClearItemReuseTimer`
    pub fn clear_item_reuse_timer(&mut self, item_id: u32, recast_type: i32, now: u64) {
        for t in self.0.iter_mut() {
            if t.is_item && t.timer_value >= now && Self::item_matches(t, item_id, recast_type) {
                t.timer_value = 0;
            }
        }
        self.clear_expired(now);
    }
}

/// `BotDatabase::LoadTimers` (bot_database.cpp:837): the saved timers of the bot that have not run out (a row whose
/// value is below now + its recast time; the C++ compares against the server's clock, which restarts with the zone).
pub async fn load_timers(db: &Db, bot_id: u32, now: u64) -> Vec<BotTimer> {
    let Ok(mut c) = db.conn().await else {
        return Vec::new();
    };
    let rows = db
        .repo::<BotTimersRow>()
        .get_where(&mut c, &format!("`bot_id` = {bot_id}"))
        .await
        .unwrap_or_default();
    timers_from_rows(&rows, now)
}

/// A saved `timer_value` (the u32 clock) on the u64 clock: the time within 24.8 days of `now` that has those low bits
/// (the value itself when that would be before the clock started).
fn saved_time(value: u32, now: u64) -> u64 {
    now.checked_add_signed(i64::from(value.wrapping_sub(now as u32) as i32))
        .unwrap_or(u64::from(value))
}

/// The filter of `LoadTimers`.
pub fn timers_from_rows(rows: &[BotTimersRow], now: u64) -> Vec<BotTimer> {
    rows.iter()
        .map(|e| (e, saved_time(e.timer_value, now)))
        .filter(|&(e, value)| value < now.wrapping_add(u64::from(e.recast_time)))
        .map(|(e, value)| BotTimer {
            timer_id: e.timer_id,
            timer_value: value,
            recast_time: e.recast_time,
            is_spell: e.is_spell != 0,
            is_disc: e.is_disc != 0,
            spell_id: e.spell_id as u16,
            is_item: e.is_item != 0,
            item_id: e.item_id,
        })
        .collect()
}

impl BotTimers {
    /// The rows `BotDatabase::SaveTimers` writes (bot_database.cpp:877): the timers that have not ended.
    pub fn rows(&self, bot_id: u32, now: u64) -> Vec<BotTimersRow> {
        self.0
            .iter()
            .filter(|t| t.timer_value > now)
            .map(|t| BotTimersRow {
                bot_id,
                timer_id: t.timer_id,
                // the column is the u32 clock
                timer_value: t.timer_value as u32,
                recast_time: t.recast_time,
                is_spell: u8::from(t.is_spell),
                is_disc: u8::from(t.is_disc),
                spell_id: u32::from(t.spell_id),
                is_item: u8::from(t.is_item),
                item_id: t.item_id,
            })
            .collect()
    }
}

impl Server {
    /// `BotDatabase::SaveTimers` for a bot: the rows of the bot are deleted and the running timers written; false
    /// for bot id 0 or a failed insert (which removes the rows again, as the C++ does).
    pub async fn bot_save_timers(&mut self, bot: u16) -> bool {
        let Some((bot_id, timers)) = self.entity.npcs.get(&bot).and_then(|n| {
            n.bot
                .as_deref()
                .map(|b| (b.bot_id, b.spell_ai.timers.clone()))
        }) else {
            return false;
        };
        if bot_id == 0 {
            return false;
        }
        let Ok(mut c) = self.db.conn().await else {
            return false;
        };
        let repo = self.db.repo::<BotTimersRow>();
        let filter = format!("`bot_id` = {bot_id}");
        crate::db::ok(
            repo.delete_where(&mut c, &filter).await,
            "bot timers delete",
        );
        if timers.0.is_empty() {
            return true;
        }
        let rows = timers.rows(bot_id, crate::timer::current_time64());
        if rows.is_empty() {
            return true;
        }
        crate::db::ok(
            repo.delete_where(&mut c, &filter).await,
            "bot timers delete",
        );
        if crate::db::ok(repo.insert_many(&mut c, &rows).await, "bot timers insert") > 0 {
            true
        } else {
            crate::db::ok(
                repo.delete_where(&mut c, &filter).await,
                "bot timers delete",
            );
            false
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

    /// bot_database.cpp:837-935: a loaded row is kept while its value is below now + recast; a saved one only while it
    /// runs.
    #[test]
    fn timers_load_and_save_rows() {
        let row = |value: u32, recast: u32| BotTimersRow {
            bot_id: 7,
            timer_id: 3,
            timer_value: value,
            recast_time: recast,
            is_spell: 1,
            spell_id: 100,
            ..Default::default()
        };
        let got = timers_from_rows(&[row(5000, 6000), row(20_000, 6000)], 10_000);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].timer_value, got[0].spell_id, got[0].is_spell),
            (5000, 100, true)
        );
        let t = BotTimers(vec![
            BotTimer {
                timer_id: 3,
                timer_value: 20_000,
                recast_time: 6000,
                is_spell: true,
                is_disc: false,
                spell_id: 100,
                is_item: false,
                item_id: 0,
            },
            BotTimer {
                timer_id: 0,
                timer_value: 9000,
                recast_time: 1000,
                is_spell: true,
                is_disc: false,
                spell_id: 101,
                is_item: false,
                item_id: 0,
            },
        ]);
        let rows = t.rows(7, 10_000);
        assert_eq!(rows.len(), 1, "the ended timer is not saved");
        assert_eq!(
            (rows[0].bot_id, rows[0].spell_id, rows[0].is_spell),
            (7, 100, 1)
        );
    }

    /// bot.cpp:9000-9300: discipline and item reuse timers start, share a timer id, report the time left and clear.
    #[test]
    fn discipline_and_item_timers() {
        let mut t = BotTimers::default();
        assert!(t.check_disc_reuse_timer(50, 7, 1000));
        t.set_disc_reuse_timer(50, 7, 9000, 0, 0, 1000);
        assert!(
            !t.check_disc_reuse_timer(51, 7, 2000),
            "a discipline on the same timer id"
        );
        assert_eq!(t.get_disc_reuse_remaining_time(50, 7, 2000), 8000);
        // restarting while it runs changes the running timer
        t.set_disc_reuse_timer(50, 7, 0, 0, 3000, 2000);
        assert_eq!(t.get_disc_reuse_timer(50, 7), 5000);
        t.clear_disc_reuse_timer(0, 0, 2500);
        assert!(t.check_disc_reuse_timer(50, 7, 2500));
        // an item with a recast type shares the timer; a recast delay of 0 sets nothing
        t.set_item_reuse_timer(900, 0, 3, 0, 1000);
        assert!(t.check_item_reuse_timer(900, 3, 1000));
        t.set_item_reuse_timer(900, 10, 3, 0, 1000);
        assert!(!t.check_item_reuse_timer(901, 3, 5000));
        assert_eq!(t.get_item_reuse_remaining_time(900, 3, 5000), 6000);
        t.clear_item_reuse_timer(900, 3, 5000);
        assert!(t.check_item_reuse_timer(900, 3, 5000));
        // spell recast timers clear too
        t.set_spell_recast_timer(60, 0, 8000, 0, 0, 1000);
        assert!(!t.check_spell_recast_timer(60, 0, 2000));
        t.clear_spell_recast_timer(60, 0, 2000);
        assert!(t.check_spell_recast_timer(60, 0, 2000));
    }

    /// A recast that runs over the u32 clock's wrap (49.7 days) ends on time, also after a save and a load.
    #[test]
    fn a_recast_timer_runs_over_the_clock_wrap() {
        let start = u64::from(u32::MAX) - 1_000;
        let mut t = BotTimers::default();
        t.set_spell_recast_timer(100, 7, 6000, 0, 0, start);
        assert!(!t.check_spell_recast_timer(100, 7, start + 3000));
        let rows = t.rows(7, start + 3000);
        for now in [start + 1, start + 3000] {
            let loaded = timers_from_rows(&rows, now);
            assert_eq!(loaded[0].timer_value, start + 6000, "loaded at {now}");
        }
        assert!(t.check_spell_recast_timer(100, 7, start + 6001));
    }
}
