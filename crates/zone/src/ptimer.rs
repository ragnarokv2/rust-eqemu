//! common/ptimer.cpp: the persistent timers of a character (`p_timers`), the `timers` table.
//!
//! A persistent timer follows the character through zoning: it is loaded at zone-in and stored at
//! every save. All durations are seconds; the clock is passed in (unix seconds). The C++ deletes a
//! timer's row at the moment it clears or finds it expired (`Clear`, `Expired`); here the deletes
//! are queued and go out with the next [`PTimers::store`], which keeps the methods synchronous.

use std::collections::BTreeMap;

use eq_db_repos::tables::timers::Timers;
use mysql_async::prelude::Queryable;

use crate::db::{Db, R, ok};

/// pTimerItemStart: item click recast timers are `ITEM_START + recast type`; items without a shared
/// recast type use `pTimerNegativeItemReuse * item id` (see `item_timer_id`)
pub const ITEM_START: u32 = 100;

/// The persistent timer of an item click: `recast_type` -1 (RECAST_TYPE_UNLINKED_ITEM) is per item.
/// `pTimerType` is a uint16 (common/ptimer.h), so `-1 * item_id` keeps its low 16 bits.
pub fn item_timer_id(recast_type: i32, item_id: u32) -> u32 {
    if recast_type == -1 {
        u32::from(item_id.wrapping_neg() as u16)
    } else {
        ITEM_START.wrapping_add(recast_type as u32)
    }
}

/// pTimerForaging, pTimerMend, pTimerLayHands, pTimerHarmTouch (the last two are the client's numbers too)
pub const FORAGING: u32 = 9;
pub const MEND: u32 = 10;
pub const LAY_HANDS: u32 = 87;
pub const HARM_TOUCH: u32 = 89;

/// pTimerLinkedSpellReuseStart: the reuse timers spells share (`spells_new.EndurTimerIndex`, 1 to 19)
pub const LINKED_SPELL_REUSE_START: u32 = 28;
/// pTimerSpellStart: the reuse timer of a spell is `SPELL_START + spell id`
pub const SPELL_START: u32 = 5000;

/// pTimerAAStart / pTimerAAEnd: the AA re-use timers
pub const AA_START: u32 = 1000;
pub const AA_END: u32 = 2999;

#[derive(Clone, Debug, PartialEq)]
struct Timer {
    start: u32,
    duration: u32,
    enabled: bool,
}

impl Timer {
    /// PersistentTimer::Expired without the database part
    fn is_expired(&self, now: u32) -> bool {
        now.wrapping_sub(self.start) >= self.duration
    }
}

#[derive(Clone, Debug, Default)]
pub struct PTimers {
    list: BTreeMap<u32, Timer>,
    /// types whose rows go at the next store
    clears: Vec<u32>,
}

impl PTimers {
    /// PTimerList::Load: the rows that have not expired yet
    pub fn from_rows(rows: &[Timers], now: u32) -> Self {
        let mut p = PTimers::default();
        for r in rows {
            let t = Timer {
                start: r.start,
                duration: r.duration,
                enabled: r.enable == 1,
            };
            if !t.is_expired(now) {
                p.list.insert(r.r#type, t);
            }
        }
        p
    }

    /// PTimerList::Load
    pub async fn load(db: &Db, char_id: u32, now: u32) -> Self {
        let rows = async {
            let mut c = db.conn().await?;
            db.repo::<Timers>()
                .get_where(&mut c, &format!("`char_id` = {char_id}"))
                .await
        }
        .await;
        match rows {
            Ok(rows) => Self::from_rows(&rows, now),
            Err(e) => {
                crate::log!(
                    Error,
                    "Unable to load ability timers from the database for [{char_id}]: {e}"
                );
                Self::default()
            }
        }
    }

    /// PTimerList::Start: restart a timer (a new duration when given) or create it
    pub fn start(&mut self, ty: u32, duration: u32, now: u32) {
        match self.list.get_mut(&ty) {
            Some(t) => {
                t.start = now;
                t.enabled = true;
                if duration != 0 {
                    t.duration = duration;
                }
            }
            None => {
                self.list.insert(
                    ty,
                    Timer {
                        start: now,
                        duration,
                        enabled: duration != 0,
                    },
                );
            }
        }
    }

    /// whether a timer of this type is in the list (`PTimerList::_list.count(type)`)
    pub fn has(&self, ty: u32) -> bool {
        self.list.contains_key(&ty)
    }

    /// PTimerList::Clear(type)
    pub fn clear(&mut self, ty: u32) {
        if self.list.remove(&ty).is_some() {
            self.clears.push(ty);
        }
    }

    /// PTimerList::Expired: an unknown timer counts as expired; an enabled one that has run out
    /// restarts when `reset` and is otherwise cleared
    pub fn expired(&mut self, ty: u32, reset: bool, now: u32) -> bool {
        let Some(t) = self.list.get_mut(&ty) else {
            return true;
        };
        if !t.is_expired(now) {
            return false;
        }
        if t.enabled && reset {
            t.start = now;
        } else if t.enabled {
            self.list.remove(&ty);
            self.clears.push(ty);
        }
        true
    }

    /// PTimerList::GetRemainingTime: 0 for an unknown timer, 0xFFFFFFFF for a disabled one
    pub fn remaining(&self, ty: u32, now: u32) -> u32 {
        match self.list.get(&ty) {
            None => 0,
            Some(t) if !t.enabled => u32::MAX,
            Some(t) if now.wrapping_sub(t.start) > t.duration => 0,
            Some(t) => (t.start + t.duration).wrapping_sub(now),
        }
    }

    /// The timers of a type range: (type, start time), for the OP_AAAction timer list
    pub fn range(&self, from: u32, to: u32) -> Vec<(u32, u32)> {
        self.list
            .range(from..=to)
            .map(|(&ty, t)| (ty, t.start))
            .collect()
    }

    /// PTimerList::Store: every timer that has not expired is written (REPLACE), the cleared ones
    /// are deleted
    pub async fn store(&mut self, db: &Db, char_id: u32, now: u32) {
        let (stale, rows) = self.take_store(char_id, now);
        Self::write_store(db, char_id, stale, rows).await;
    }

    /// The synchronous half of `store`: the rows to write and the types to delete (the
    /// write-behind queue runs `write_store` later).
    pub fn take_store(&mut self, char_id: u32, now: u32) -> (Vec<u32>, Vec<Timers>) {
        let mut stale = std::mem::take(&mut self.clears);
        let mut rows = vec![];
        for (&ty, t) in &self.list {
            if t.is_expired(now) {
                // Expired(db, false) clears an enabled timer's row
                if t.enabled {
                    stale.push(ty);
                }
            } else {
                rows.push(Timers {
                    char_id: char_id as i32,
                    r#type: ty,
                    start: t.start,
                    duration: t.duration,
                    enable: i8::from(t.enabled),
                });
            }
        }
        (stale, rows)
    }

    /// The database half of `store`, a job of the save queue: all of it or nothing, and a failure is
    /// counted so the job runs again (the timers' dirty flags are cleared already).
    pub async fn write_store(db: &Db, char_id: u32, stale: Vec<u32>, rows: Vec<Timers>) {
        let r: R<()> = async {
            let mut c = db.conn().await?;
            // READ COMMITTED: the deletes take no gap locks
            let mut opts = mysql_async::TxOpts::default();
            opts.with_isolation_level(mysql_async::IsolationLevel::ReadCommitted);
            let mut tx = c.start_transaction(opts).await?;
            for ty in stale {
                tx.query_drop(format!(
                    "DELETE FROM {} WHERE char_id = {char_id} AND type = {ty}",
                    db.t("timers")
                ))
                .await?;
            }
            let repo = db.repo::<Timers>();
            for r in rows {
                repo.replace_one(&mut tx, &r).await?;
            }
            tx.commit().await
        }
        .await;
        ok(r, "PTimerList::Store");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_remaining_expired_and_clear_follow_the_cpp() {
        let mut p = PTimers::default();
        assert!(p.expired(1000, false, 50), "an unknown timer is expired");
        assert_eq!(p.remaining(1000, 50), 0);
        p.start(1000, 30, 100);
        assert_eq!(p.remaining(1000, 110), 20);
        assert!(!p.expired(1000, false, 129));
        // run out: expired, and (not reset) cleared
        assert!(p.expired(1000, false, 130));
        assert_eq!(p.clears, vec![1000]);
        assert!(p.expired(1000, false, 130), "gone");
        // a timer with no duration is disabled
        p.start(1001, 0, 5);
        assert_eq!(p.remaining(1001, 6), u32::MAX);
        // restarting keeps the old duration when none is given
        p.start(1002, 10, 0);
        p.start(1002, 0, 4);
        assert_eq!(p.remaining(1002, 5), 9);
        p.clear(1002);
        assert_eq!(p.remaining(1002, 5), 0);
    }

    #[test]
    fn loading_drops_the_expired_rows() {
        let row = |ty, start| Timers {
            char_id: 1,
            r#type: ty,
            start,
            duration: 100,
            enable: 1,
        };
        let p = PTimers::from_rows(&[row(1000, 0), row(1001, 950)], 1000);
        assert_eq!(p.range(AA_START, AA_END), vec![(1001, 950)]);
    }
}
