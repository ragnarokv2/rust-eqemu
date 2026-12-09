//! The look and move calls (`GMMove`, `SendTo`) of `Mob` on an NPC (gate G7): a global NPC script changes race, gender, textures, size and
//! appearance of a spawned NPC (`ChangeRace`, `ChangeGender`, `ChangeTexture`, `ChangeHelmTexture`, `ChangeSize`,
//! `SetAppearance`, `SendIllusionPacket`) and reads them back a second later; an illusion changes what the mob
//! shows, not what it is (`GetBaseRace`, `GetBaseGender`, `GetBaseSize` stay). Runs a real stack (scratch tables);
//! skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900121;

/// (phase, statements, check expression, expected text): a phase sets (the statements) and a second later reads;
/// an expected text of "=N" says the answer is the one of case N
const CASES: &[(u8, &str, &str, &str)] = &[
    (0, "", "e.self:GetBaseSize()", ""),
    (
        0,
        "e.self:ChangeRace(2); e.self:ChangeGender(0)",
        "e.self:GetRace() .. ',' .. e.self:GetGender() .. ',' .. e.self:GetBaseRace() .. ',' .. e.self:GetBaseGender()",
        "2,0,1,1",
    ),
    (
        1,
        "e.self:ChangeTexture(9); e.self:ChangeHelmTexture(8)",
        "e.self:GetTexture() .. ',' .. e.self:GetHelmTexture()",
        "9,8",
    ),
    (
        2,
        "e.self:ChangeSize(9)",
        "e.self:GetSize() .. ',' .. e.self:GetBaseSize()",
        "",
    ),
    (3, "e.self:SetAppearance(1)", "e.self:GetAppearance()", "1"),
    (
        4,
        "e.self:SendIllusionPacket({race = 3, gender = 1, texture = 4})",
        "e.self:GetRace() .. ',' .. e.self:GetGender() .. ',' .. e.self:GetTexture() .. ',' .. e.self:GetBaseRace()",
        "3,1,4,1",
    ),
    // GMMove puts the NPC where it is told at once, SendTo does too (and changes z)
    (
        5,
        "e.self:GMMove(100, 200, 30)",
        "string.format('%.0f,%.0f,%.0f', e.self:GetX(), e.self:GetY(), e.self:GetZ())",
        "100,200,30",
    ),
    (
        6,
        "e.self:SendTo(110, 210, 31)",
        "string.format('%.0f,%.0f,%.0f', e.self:GetX(), e.self:GetY(), e.self:GetZ())",
        "110,210,31",
    ),
];

#[test]
fn group7c_mob_look_calls() {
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
            .filter(|(_, c)| c.0 == phase && !c.1.is_empty())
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
    let last = CASES.iter().map(|c| c.0).max().unwrap();
    script += &setups(0);
    script += "  eq.set_timer('t0', 1000)\nend\nfunction event_timer(e)\n";
    for p in 0..=last {
        script += &format!("  if e.timer == 't{p}' then\n  eq.stop_timer('t{p}')\n");
        script += &checks(p);
        if p < last {
            script += &setups(p + 1);
            script += &format!("  eq.set_timer('t{}', 1000)\n", p + 1);
        } else {
            script += "  eq.set_data('g7c:done', '1')\n";
        }
        script += "  end\n";
    }
    script += "end\n";
    // a human warrior
    let tweaks = vec![format!(
        "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg) \
         VALUES ({TYPE}, 'LookNpc', 1, 1, 1, 100000, 1, 1, 0, 1)"
    )];
    run_with(tweaks, |st| async move {
        std::fs::write(global.join("global_npc.lua"), script).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let p = st.prefix.clone();
        let mut gm = st.new_gm("lookgm", "Lookgm").await;
        st.enter(&mut gm, "Lookgm").await;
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
        for (i, (_, setup, expr, want)) in CASES.iter().enumerate() {
            let got = have.get(&format!("v{i}")).cloned().unwrap_or_default();
            // case 0 only records the base size; ChangeSize(9) shows 9 and leaves the base size as it was
            let base = have.get("v0").cloned().unwrap_or_default();
            let want = if want.is_empty() && i > 0 {
                format!("9,{base}")
            } else {
                want.to_string()
            };
            if i == 0 {
                assert!(
                    !got.is_empty() && !got.starts_with("ERR"),
                    "GetBaseSize: {got:?}"
                );
                continue;
            }
            if got != want {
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
