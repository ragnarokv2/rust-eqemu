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
             dex = 104, `int` = 105, agi = 106, wis = 107, exp = 6973100, aa_exp = 77, aa_points = 7, \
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
        c.query_drop(format!(
            "INSERT IGNORE INTO {p}character_bind (id, slot, zone_id, instance_id, x, y, z, heading) \
             VALUES ({me}, 0, 45, 0, 0, 0, 0, 77)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "UPDATE {p}character_bind SET heading = 77 WHERE id = {me} AND slot = 0"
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
        // what kind of entity the client is: a client and a mob, nothing else; the casts to another kind are null
        cases.push((
            "tostring(e.self:IsClient()) .. ',' .. tostring(e.self:IsMob()) .. ',' .. tostring(e.self:IsNPC()) .. ',' .. tostring(e.self:IsOfClientBot()) .. ',' .. tostring(e.self:IsOfClientBotMerc())".into(),
            "true,true,false,true,true".into(),
        ));
        cases.push((
            "tostring(e.self:IsBot()) .. ',' .. tostring(e.self:IsMerc()) .. ',' .. tostring(e.self:IsAura()) .. ',' .. tostring(e.self:IsBeacon()) .. ',' .. tostring(e.self:IsEncounter()) .. ',' .. tostring(e.self:IsTrap()) .. ',' .. tostring(e.self:IsCorpse()) .. ',' .. tostring(e.self:IsDoor()) .. ',' .. tostring(e.self:IsObject()) .. ',' .. tostring(e.self:IsNPCCorpse()) .. ',' .. tostring(e.self:IsPlayerCorpse())".into(),
            "false,false,false,false,false,false,false,false,false,false,false".into(),
        ));
        cases.push((
            "e.self:CastToClient():GetName() .. ',' .. e.self:CastToMob():GetName() .. ',' .. tostring(e.self:CastToNPC().null) .. ',' .. tostring(e.self:CastToCorpse().null) .. ',' .. tostring(e.self:CastToDoor().null) .. ',' .. tostring(e.self:CastToObject().null)".into(),
            "Profbot,Profbot,true,true,true,true".into(),
        ));
        // money: the carried coins and the bank, in copper (12345 + 6700); the carried platinum is 12
        cases.push(("e.self:GetAllMoney()".into(), "19045".into()));
        cases.push(("e.self:GetCarriedPlatinum()".into(), "12".into()));
        // no guild: GUILD_NONE, rank 0, no note
        cases.push(("e.self:GuildID()".into(), "4294967295".into()));
        cases.push(("e.self:GuildRank()".into(), "0".into()));
        cases.push(("e.self:GetGuildPublicNote()".into(), "".into()));
        cases.push(("e.self:GetClassAbbreviation()".into(), "WAR".into()));
        cases.push(("e.self:GetRaceAbbreviation()".into(), "HUM".into()));
        cases.push(("e.self:GetRaceBitmask()".into(), "1".into()));
        // deity 201 is the second bit
        cases.push(("e.self:GetDeityBitmask()".into(), "2".into()));
        // coins weigh nothing for RoF2, the inventory is empty
        cases.push(("e.self:CalcCurrentWeight()".into(), "0".into()));
        cases.push(("e.self:GetWeight()".into(), "0".into()));
        // (21 - 1) ^ 3 * 1000; exp 6973100 is 114100 into the level 20 band of 1141000: a tenth
        cases.push(("e.self:GetEXPForLevel(21)".into(), "8000000".into()));
        cases.push(("e.self:GetEXPPercentage()".into(), "10".into()));
        cases.push(("e.self:GetAAEXPPercentage()".into(), "0".into()));
        cases.push(("e.self:GetAAPercent()".into(), "0".into()));
        cases.push((
            "tostring(e.self:GetMaxEndurance() > 0)".into(),
            "true".into(),
        ));
        cases.push(("e.self:GetIP()".into(), "16777343".into()));
        cases.push(("e.self:GetIPString()".into(), "127.0.0.1".into()));
        cases.push((
            "tostring(e.self:GetTotalSecondsPlayed() < 120)".into(),
            "true".into(),
        ));
        cases.push(("tostring(e.self:AutoSplitEnabled())".into(), "false".into()));
        cases.push((
            "e.self:GetRecipeMadeCount(1) .. ',' .. tostring(e.self:HasRecipeLearned(1))".into(),
            "0,false".into(),
        ));
        // the account row's name and status
        let (account_name, account_status): (String, i64) = c
            .query_first(format!(
                "SELECT name, status FROM {p}account WHERE id = (SELECT account_id FROM {p}character_data WHERE name = 'Profbot')"
            ))
            .await
            .unwrap()
            .unwrap();
        cases.push(("e.self:AccountName()".into(), account_name));
        cases.push(("e.self:Admin()".into(), account_status.to_string()));
        // skills come from the skill_caps rows of the class: warrior (1), level 20; MaxSkill is the cap at the level,
        // CanHaveSkill asks for any cap, the train level is the first level with a cap
        for skill in [0u32, 40] {
            let at_level: Option<u32> = c
                .query_first(format!(
                    "SELECT cap FROM skill_caps WHERE class_id = 1 AND skill_id = {skill} AND level <= 20 ORDER BY level DESC LIMIT 1"
                ))
                .await
                .unwrap();
            let top: Option<u32> = c
                .query_first(format!(
                    "SELECT cap FROM skill_caps WHERE class_id = 1 AND skill_id = {skill} ORDER BY level DESC LIMIT 1"
                ))
                .await
                .unwrap();
            let train: Option<u32> = c
                .query_first(format!(
                    "SELECT MIN(level) FROM skill_caps WHERE class_id = 1 AND skill_id = {skill} AND cap > 0"
                ))
                .await
                .unwrap()
                .flatten();
            cases.push((
                format!("e.self:MaxSkill({skill})"),
                at_level.unwrap_or(0).to_string(),
            ));
            cases.push((
                format!("tostring(e.self:CanHaveSkill({skill}))"),
                (top.unwrap_or(0) > 0).to_string(),
            ));
            cases.push((
                format!("e.self:GetSkillTrainLevel({skill}, 1)"),
                train.unwrap_or(0).to_string(),
            ));
        }
        // the bind point's heading is not scaled
        cases.push(("e.self:GetBindHeading()".into(), "77".into()));

        let mut script = String::from(
            "local function r(i, f)\n  local ok, v = pcall(f)\n  eq.set_data(\"g7c:p\" .. i, ok and tostring(v) or (\"ERR \" .. tostring(v)))\nend\nfunction event_connect(e)\n",
        );
        for (i, (e, _)) in cases.iter().enumerate() {
            script += &format!("  r({i}, function() return {e} end)\n");
        }
        script += "  eq.set_data(\"g7c:done\", \"1\")\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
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
            eq_bot::time::sleep(Duration::from_millis(300)).await;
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
