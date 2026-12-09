//! Calls of `eq` that put something in front of the players or change the zone's weather: `eq.message` (the
//! player's chat line), `eq.zone_emote` and `eq.world_emote` (every client of the zone / world), and the
//! weather. `lua_snow` of upstream calls `quest_manager.rain` (zone/lua_general.cpp:464), so `eq.snow(1)` sets the
//! weather to 1, which is rain, and `IsSnowing` stays false. `eq.marquee`, `zone_marquee`, `popup`, the log
//! calls and `debug` are called inside `pcall` and must not raise an error. Runs a real stack; skips without
//! `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased_texts;

#[test]
fn messages_emotes_weather_and_logs() {
    run_with(vec![], |st| async move {
        let prelude = "local bad = ''\nlocal function ck(name, f) local ok, err = pcall(f) if not ok then bad = bad .. name .. ': ' .. tostring(err) .. ' ' end end";
        let setup = [
            "eq.message(15, 'oe message')",
            "eq.zone_emote(15, 'oe zone emote')",
            "eq.world_emote(15, 'oe world emote')",
            "eq.snow(1)",
            "ck('marquee', function() eq.marquee(15, 'oe marquee', 3000) end)",
            "ck('marquee6', function() eq.marquee(15, 510, 1, 1, 3000, 'oe marquee six') end)",
            "ck('zone_marquee', function() eq.zone_marquee(15, 510, 1, 1, 3000, 'oe zone marquee') end)",
            "ck('popup', function() eq.popup('oe title', 'oe popup text') end)",
            "ck('log', function() eq.log(1, 'oe log') end)",
            "ck('log_combat', function() eq.log_combat('oe combat log') end)",
            "ck('log_spells', function() eq.log_spells('oe spell log') end)",
            "ck('debug', function() eq.debug('oe debug', 1) end)",
            "eq.set_data('oe:cerr', bad)",
        ];
        let cases: Vec<(String, String)> = [
            ("eq.get_data('oe:cerr')", ""),
            ("eq.is_raining()", "true"),
            ("eq.is_snowing()", "false"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased_texts(
            &st,
            "Effectone",
            prelude,
            &setup,
            &cases,
            &["oe message", "oe zone emote", "oe world emote"],
        )
        .await;
    });
}
