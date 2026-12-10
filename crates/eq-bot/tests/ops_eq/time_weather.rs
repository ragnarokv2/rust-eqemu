//! `eq.set_time` and `eq.rain` against `QuestManager::settime` / `rain` (zone/questmgr.cpp), `Zone::SetTime` and
//! `lua_get_zone_time` (zone/zone.cpp, lua_general.cpp). `eq.set_time(hour, minute)` sends the time to world (the hour
//! plus one, as the clients count) and world's broadcast sets every zone's clock, `eq.set_time(hour, minute, false)`
//! sets this zone's own clock at once; `eq.get_zone_time()` gives the hour minus one back. A game minute is three real
//! seconds, so the minute read has moved on a little. `eq.rain(n)` sets the zone's weather to `n` (1 rain, 2 snow).
//! Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn set_time_goes_through_world() {
    run_with(vec![], |st| async move {
        let setup = ["eq.set_time(10, 30)"];
        let cases: Vec<(String, String)> = vec![
            ("eq.get_zone_time().zone_hour".into(), "10".into()),
            (
                "(function() local m = eq.get_zone_time().zone_minute return m >= 30 and m < 50 end)()"
                    .into(),
                "true".into(),
            ),
        ];
        run_phased(&st, "Timeworld", "", &setup, &cases).await;
    });
}

#[test]
fn set_time_without_world_is_local_and_at_once() {
    run_with(vec![], |st| async move {
        let setup = ["eq.set_time(20, 15, false)"];
        let cases: Vec<(String, String)> = vec![
            ("eq.get_zone_time().zone_hour".into(), "20".into()),
            (
                "(function() local m = eq.get_zone_time().zone_minute return m >= 15 and m < 40 end)()"
                    .into(),
                "true".into(),
            ),
        ];
        run_phased(&st, "Timelocal", "", &setup, &cases).await;
    });
}

#[test]
fn rain_sets_the_weather_number() {
    run_with(vec![], |st| async move {
        let setup = ["eq.rain(2)"];
        let cases: Vec<(String, String)> = vec![
            ("tostring(eq.is_snowing())".into(), "true".into()),
            ("tostring(eq.is_raining())".into(), "false".into()),
        ];
        run_phased(&st, "Weatherone", "", &setup, &cases).await;
    });
}
