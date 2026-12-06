//! `NPC` / `Mob` state methods on an NPC (gate G7): a GM bot spawns an NPC type, a global NPC script sets state
//! on it when it spawns and, a second later (the zone has applied the statements), reads it back in a timer
//! event and leaves the answers in data buckets; the scenario compares them with what the C++ returns. Runs a
//! real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900031;

/// (statements, check expression, expected text)
const CASES: &[(&str, &str, &str)] = &[
    (
        "e.self:SetPlatinum(5); e.self:SetGold(6); e.self:SetSilver(7); e.self:SetCopper(8)",
        "e.self:GetPlatinum() .. ',' .. e.self:GetGold() .. ',' .. e.self:GetSilver() .. ',' .. e.self:GetCopper()",
        "5,6,7,8",
    ),
    (
        "e.self:AddCash(1, 2, 3, 4)",
        "e.self:GetPlatinum() .. ',' .. e.self:GetGold() .. ',' .. e.self:GetSilver() .. ',' .. e.self:GetCopper()",
        "9,9,9,9",
    ),
    ("e.self:SetInvul(true)", "e.self:GetInvul()", "true"),
    (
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
    // the first statements: all of them in order
    for (i, (setup, _, _)) in CASES.iter().enumerate() {
        script += &format!("  r({i}, function() {setup} end)\n");
    }
    script += "  eq.set_timer('g7c', 1000)\nend\nfunction event_timer(e)\n  if e.timer ~= 'g7c' then return end\n  eq.stop_timer('g7c')\n";
    for (i, (_, expr, _)) in CASES.iter().enumerate() {
        script += &format!("  g({i}, function() return {expr} end)\n");
    }
    script += "  eq.set_data('g7c:done', '1')\nend\n";
    let tweaks = vec![format!(
        "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype) VALUES ({TYPE}, 'State_Npc', 5, 1, 1, 100, 0, 1)"
    )];
    run_with(tweaks, |st| async move {
        std::fs::write(global.join("global_npc.lua"), script).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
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
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done"), "the NPC script never answered");
        let mut bad = Vec::new();
        for (i, (setup, expr, want)) in CASES.iter().enumerate() {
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
