//! `NPC` / `Mob` state methods on an NPC (gate G7): a GM bot spawns an NPC type, a global NPC script sets state
//! on it when it spawns and, a second later (the zone has applied the statements), reads it back in a timer
//! event and leaves the answers in data buckets; the scenario compares them with what the C++ returns. Runs a
//! real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900031;

/// (phase, statements, check expression, expected text): phase 0 runs when the NPC spawns and is read a second
/// later, where phase 1 runs; it is read a second after that
const CASES: &[(u8, &str, &str, &str)] = &[
    (
        0,
        "e.self:SetPlatinum(5); e.self:SetGold(6); e.self:SetSilver(7); e.self:SetCopper(8)",
        "e.self:GetPlatinum() .. ',' .. e.self:GetGold() .. ',' .. e.self:GetSilver() .. ',' .. e.self:GetCopper()",
        "5,6,7,8",
    ),
    (
        1,
        "e.self:AddCash(1, 2, 3, 4)",
        "e.self:GetPlatinum() .. ',' .. e.self:GetGold() .. ',' .. e.self:GetSilver() .. ',' .. e.self:GetCopper()",
        "4,3,2,1",
    ),
    // NPC::ChangeLastName only sends OP_GMLastName: the NPC keeps its type's (empty) last name
    (
        0,
        "e.self:ChangeLastName('Npclast')",
        "e.self:GetLastName()",
        "",
    ),
    (1, "e.self:ClearLastName()", "e.self:GetLastName()", ""),
    (0, "e.self:SetInvul(true)", "e.self:GetInvul()", "true"),
    (
        0,
        "e.self:SetTargetable(false)",
        "e.self:IsTargetable()",
        "false",
    ),
];

#[test]
fn group7c_npc_state_round_trips() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let mut script = format!(
        "local function r(k, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('g7c:e' .. k, tostring(v)) end\nend\nlocal function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:v' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_spawn(e)\n  if e.self:GetNPCTypeID() ~= {TYPE} then return end\n"
    );
    let setups = |phase: u8| {
        CASES
            .iter()
            .enumerate()
            .filter(|(_, c)| c.0 == phase)
            .map(|(i, (_, setup, _, _))| format!("  r({i}, function() {setup} end)\n"))
            .collect::<String>()
    };
    let checks = |phase: u8| {
        CASES
            .iter()
            .enumerate()
            .filter(|(_, c)| c.0 == phase)
            .map(|(i, (_, _, expr, _))| format!("  g({i}, function() return {expr} end)\n"))
            .collect::<String>()
    };
    script += &setups(0);
    script += "  eq.set_timer('g7c', 1000)\nend\nfunction event_timer(e)\n  if e.timer == 'g7c' then\n  eq.stop_timer('g7c')\n";
    script += &checks(0);
    script += &setups(1);
    script +=
        "  eq.set_timer('g7d', 1000)\n  elseif e.timer == 'g7d' then\n  eq.stop_timer('g7d')\n";
    script += &checks(1);
    script += "  eq.set_data('g7c:done', '1')\n  end\nend\n";
    let tweaks = vec![format!(
        "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype) VALUES ({TYPE}, 'State_Npc', 5, 1, 1, 100, 0, 1)"
    )];
    run_with(tweaks, |st| async move {
        std::fs::write(global.join("global_npc.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let p = st.prefix.clone();
        let gm = st.new_gm("npcstategm", "Npcstategm").await;
        let mut gm = gm;
        st.enter(&mut gm, "Npcstategm").await;
        gm.say(&format!("#npctypespawn {TYPE}"));
        let mut c = st.conn().await;
        let mut have: HashMap<String, String> = HashMap::new();
        for _ in 0..100 {
            let rows: Vec<(String, String)> = c
                .query(format!(
                    "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
                ))
                .await
                .unwrap();
            have = rows
                .into_iter()
                .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v))
                .collect();
            if have.contains_key("done") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done"), "the NPC script never answered");
        let mut bad = Vec::new();
        for (i, (_, setup, expr, want)) in CASES.iter().enumerate() {
            let got = have.get(&format!("v{i}")).cloned().unwrap_or_default();
            if got != *want {
                let err = have.get(&format!("e{i}")).cloned().unwrap_or_default();
                bad.push(format!(
                    "{setup} => {expr}: want {want:?} got {got:?} {err}"
                ));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
    });
}
