//! The LDoN win, loss and point functions of `eq` against `Client::UpdateLDoNWinLoss` and `UpdateLDoNPoints`
//! (zone/client.cpp), read back with `Client:GetLDoNWinsTheme` / `GetLDoNLossesTheme` / `GetLDoNPointsTheme`:
//! a theme 1..5 counts, any other theme changes nothing, a spend larger than the points available is refused and
//! theme 0 spreads points over the five themes (the first takes the remainder). Runs a real stack; skips without
//! `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn ldon_wins_losses_and_points() {
    run_with(vec![], |st| async move {
        // the calls run in the connect event, the reads in a later one (actions apply when an event ends)
        let setup = [
            "eq.add_ldon_win(1) eq.add_ldon_win(1) eq.remove_ldon_win(1)",
            "eq.add_ldon_loss(2) eq.add_ldon_loss(2) eq.remove_ldon_loss(2)",
            // themes outside 1..5 change nothing
            "eq.add_ldon_win(9) eq.add_ldon_loss(0)",
            // more than is available is refused (-80 of 50), then 20 are spent
            "eq.add_ldon_points(3, 50) eq.add_ldon_points(3, -80) eq.add_ldon_points(3, -20)",
            // no theme: 11 points are 3 + 2 + 2 + 2 + 2
            "eq.add_ldon_points(0, 11)",
        ];
        let cases: Vec<(String, String)> = [
            ("e.self:GetLDoNWinsTheme(1)", "1"),
            ("e.self:GetLDoNLossesTheme(2)", "1"),
            ("e.self:GetLDoNWins() .. ',' .. e.self:GetLDoNLosses()", "1,1"),
            ("(function() local t = {} for i = 1, 5 do t[i] = e.self:GetLDoNPointsTheme(i) end return table.concat(t, ',') end)()", "3,2,32,2,2"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Ldonone", "", &setup, &cases).await;
    });
}
