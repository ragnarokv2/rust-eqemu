//! The getters of `Client` / `Mob` that answer a field of the character's profile (gate G7): the scenario
//! gives the character row distinctive values, the bot enters, a global player script calls each getter on
//! `e.self` (inside `pcall`) and leaves the answer in a data bucket, and the scenario compares it with the
//! value the C++ reads from `m_pp` (`Client::Get*`). Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (method call on `e.self` with its colon (the ledger names a method by its `:Name` in the source), column of `character_data` that holds the answer)
const COLUMN: &[(&str, &str)] = &[
    (":GetName()", "name"),
    (":GetCleanName()", "name"),
    (":GetLastName()", "last_name"),
    (":GetLevel()", "level"),
    (":GetRace()", "race"),
    (":GetBaseRace()", "race"),
    (":GetGender()", "gender"),
    (":GetBaseGender()", "gender"),
    (":GetClass()", "`class`"),
    (":GetDeity()", "deity"),
    (":GetFace()", "face"),
    (":GetLuclinFace()", "face"),
    (":GetBaseFace()", "face"),
    (":GetHairColor()", "hair_color"),
    (":GetHairStyle()", "hair_style"),
    (":GetBeard()", "beard"),
    (":GetBeardColor()", "beard_color"),
    (":GetEyeColor1()", "eye_color_1"),
    (":GetEyeColor2()", "eye_color_2"),
    (":GetDrakkinHeritage()", "drakkin_heritage"),
    (":GetDrakkinTattoo()", "drakkin_tattoo"),
    (":GetDrakkinDetails()", "drakkin_details"),
    (":GetSTR()", "str"),
    (":GetSTA()", "sta"),
    (":GetCHA()", "cha"),
    (":GetDEX()", "dex"),
    (":GetINT()", "`int`"),
    (":GetAGI()", "agi"),
    (":GetWIS()", "wis"),
    (":GetBaseSTR()", "str"),
    (":GetBaseSTA()", "sta"),
    (":GetBaseCHA()", "cha"),
    (":GetBaseDEX()", "dex"),
    (":GetBaseINT()", "`int`"),
    (":GetBaseAGI()", "agi"),
    (":GetBaseWIS()", "wis"),
    (":GetEXP()", "exp"),
    (":GetAAExp()", "aa_exp"),
    (":GetAAPoints()", "aa_points"),
    (":GetSpentAA()", "aa_points_spent"),
    (":GetSkillPoints()", "points"),
    (":GetAnon()", "anon"),
    (":GetIntoxication()", "intoxication"),
];

/// (method call, column of `character_currency`)
const CURRENCY: &[(&str, &str)] = &[
    (":GetMoney(3, 0)", "platinum"),
    (":GetMoney(2, 0)", "gold"),
    (":GetMoney(1, 0)", "silver"),
    (":GetMoney(0, 0)", "copper"),
    (":GetMoney(3, 1)", "platinum_bank"),
    (":GetMoney(2, 1)", "gold_bank"),
    (":GetEbonCrystals()", "ebon_crystals"),
    (":GetRadiantCrystals()", "radiant_crystals"),
];

#[test]
fn group7c_client_profile_getters() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run(|st| async move {
        let p = st.prefix.clone();
        let mut bot = st.new_character("profbot", "Profbot").await;
        let mut c = st.conn().await;
        let me = format!("(SELECT id FROM {p}character_data WHERE name = 'Profbot')");
        c.query_drop(format!(
            "UPDATE {p}character_data SET last_name = 'Testlast', level = 20, face = 5, hair_color = 6, \
             hair_style = 7, beard = 2, beard_color = 3, eye_color_1 = 4, eye_color_2 = 9, \
             drakkin_heritage = 1, drakkin_tattoo = 2, drakkin_details = 3, str = 101, sta = 102, cha = 103, \
             dex = 104, `int` = 105, agi = 106, wis = 107, exp = 4321, aa_exp = 77, aa_points = 7, \
             aa_points_spent = 3, points = 11, anon = 0, intoxication = 0 WHERE name = 'Profbot'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = {me}"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}character_currency (id, platinum, gold, silver, copper, platinum_bank, gold_bank, \
             ebon_crystals, radiant_crystals) SELECT id, 12, 3, 4, 5, 6, 7, 11, 12 FROM {p}character_data \
             WHERE name = 'Profbot'"
        ))
        .await
        .unwrap();
        let mut cases: Vec<(String, String)> = Vec::new();
        for (call, col) in COLUMN {
            let v: Option<String> = c
                .query_first(format!(
                    "SELECT CAST({col} AS CHAR) FROM {p}character_data WHERE name = 'Profbot'"
                ))
                .await
                .unwrap()
                .flatten();
            cases.push((format!("e.self{call}"), v.unwrap_or_default()));
        }
        for (call, col) in CURRENCY {
            let v: String = c
                .query_first(format!(
                    "SELECT CAST({col} AS CHAR) FROM {p}character_currency WHERE id = {me}"
                ))
                .await
                .unwrap()
                .unwrap();
            cases.push((format!("e.self{call}"), v));
        }
        let class: u32 = c
            .query_first(format!(
                "SELECT `class` FROM {p}character_data WHERE name = 'Profbot'"
            ))
            .await
            .unwrap()
            .unwrap();
        cases.push((
            "e.self:GetClassBitmask()".into(),
            (1u32 << (class - 1)).to_string(),
        ));
        cases.push(("e.self:GetClientVersion()".into(), "7".into()));
        cases.push(("e.self:GetClientVersionBit()".into(), "64".into()));
        cases.push(("e.self:GetGM()".into(), "false".into()));
        cases.push(("e.self:GetGMStatus()".into(), "0".into()));
        cases.push(("e.self:IsGrouped()".into(), "false".into()));
        cases.push(("e.self:IsRaidGrouped()".into(), "false".into()));
        cases.push(("e.self:IsSitting()".into(), "false".into()));
        cases.push(("e.self:IsStanding()".into(), "true".into()));
        cases.push(("e.self:IsDead()".into(), "false".into()));
        cases.push(("e.self:IsFeared()".into(), "false".into()));
        cases.push(("e.self:IsStunned()".into(), "false".into()));
        cases.push(("e.self:IsMezzed()".into(), "false".into()));
        cases.push(("e.self:IsCharmed()".into(), "false".into()));
        cases.push(("e.self:IsInvisible()".into(), "false".into()));
        cases.push(("e.self:IsCasting()".into(), "false".into()));
        cases.push(("e.self:IsEngaged()".into(), "false".into()));
        cases.push(("e.self:IsPet()".into(), "false".into()));
        cases.push(("e.self:HasPet()".into(), "false".into()));
        cases.push(("e.self:IsInAGuild()".into(), "false".into()));
        cases.push(("e.self:GetPVP()".into(), "false".into()));

        let mut script = String::from(
            "local function r(i, f)\n  local ok, v = pcall(f)\n  eq.set_data(\"g7c:p\" .. i, ok and tostring(v) or (\"ERR \" .. tostring(v)))\nend\nfunction event_connect(e)\n",
        );
        for (i, (e, _)) in cases.iter().enumerate() {
            script += &format!("  r({i}, function() return {e} end)\n");
        }
        script += "  eq.set_data(\"g7c:done\", \"1\")\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut bot, "Profbot").await;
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
        assert!(have.contains_key("done"), "the script never finished");
        let mut bad = Vec::new();
        for (i, (e, want)) in cases.iter().enumerate() {
            let got = have.get(&format!("p{i}")).cloned().unwrap_or_default();
            if &got != want {
                bad.push(format!("{e}: want {want:?} got {got:?}"));
            }
        }
        assert!(
            bad.is_empty(),
            "{} wrong: {:#?}",
            bad.len(),
            &bad[..bad.len().min(40)]
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
