//! The timer functions of `eq` on the connecting player (a player event runs with the player as its owner) against
//! `QuestManager::settimerMS` / `hastimer` / `getremainingtimeMS` / `gettimerdurationMS` / `pausetimer` /
//! `resumetimer` / `ispausedtimer` / `GetTimers` / `GetPausedTimers` / `stopalltimers` (zone/questmgr.cpp): the times
//! are in milliseconds, the lists hold the timer names, an unknown timer has no time and a paused timer does not
//! run down. The timers are set in the connect event and read in a later one. Runs a real stack; skips without
//! `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn timers_on_the_player() {
    run_with(vec![], |st| async move {
        let setup = [
            "eq.set_timer('oea', 300000) eq.set_timer('oeb', 600000) eq.pause_timer('oeb')",
            "eq.set_timer('oec', 90000, e.self) eq.set_timer('oed', 90000, e.self) eq.stop_timer('oed', e.self)",
        ];
        let sorted = "(function(t) table.sort(t) return table.concat(t, ',') end)";
        let cases: Vec<(String, String)> = [
            ("eq.has_timer('oea')".to_string(), "true"),
            ("eq.has_timer('oezz')".to_string(), "false"),
            ("eq.has_timer('oed')".to_string(), "false"),
            ("eq.get_timer_duration('oea')".to_string(), "300000"),
            // pausing takes the timer out of the running list (QTimerList) into the paused one
            ("eq.has_timer('oeb')".to_string(), "false"),
            ("eq.get_timer_duration('oeb')".to_string(), "0"),
            ("eq.get_timer_duration('oezz')".to_string(), "0"),
            ("eq.get_remaining_time('oezz')".to_string(), "0"),
            ("(function() local r = eq.get_remaining_time('oea') return r > 200000 and r <= 300000 end)()".to_string(), "true"),
            ("eq.is_paused_timer('oeb')".to_string(), "true"),
            ("eq.is_paused_timer('oea')".to_string(), "false"),
            (format!("{sorted}(eq.get_timers(e.self))"), "oea,oec"),
            (format!("{sorted}(eq.get_paused_timers(e.self))"), "oeb"),
            // a paused timer keeps its time
            ("(function() eq.resume_timer('oeb') return eq.is_paused_timer('oeb') end)()".to_string(), "false"),
            ("eq.has_timer('oeb')".to_string(), "true"),
            (format!("{sorted}(eq.get_timers(e.self))"), "oea,oeb,oec"),
            ("#eq.get_paused_timers(e.self)".to_string(), "0"),
            ("(function() eq.stop_all_timers() return eq.has_timer('oea') end)()".to_string(), "false"),
            ("#eq.get_timers(e.self)".to_string(), "0"),
        ]
        .into_iter()
        .map(|(e, w)| (e, w.to_string()))
        .collect();
        run_phased(&st, "Timerone", "", &setup, &cases).await;
    });
}
