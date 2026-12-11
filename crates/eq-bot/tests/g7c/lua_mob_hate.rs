//! The hate list calls of `Mob` on an NPC (gate G7): a GM bot spawns a harmless NPC; a global NPC script puts the GM
//! on its hate list (`AddToHateList`), reads the list back (amounts, counts, the top, random and closest picks, the
//! filtered lists), sets the amounts (`SetHate`), wipes the list (`WipeHateList`) and reads again, one step per
//! second (an action applies after the event that asked for it). Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900111;
/// a plain heal (effect 0 = current hp, base 10, no duration): the spell rows the scenario copies hold no real heal
const HEAL: u32 = 59992;
/// a self buff the NPC casts on itself with `CastSpell`: a real row (effect 1, a duration) copied under this id
const BUFF: u32 = 59994;
const BUFF_PICK: &str = "id < 30000 AND effectid1 = 1 AND buffduration > 0 AND goodEffect = 1 AND targettype = 6 AND effectid2 = 254";

/// (phase, statements, check expression, expected text): a phase sets (the statements) and a second later reads
const CASES: &[(u8, &str, &str, &str)] = &[
    (
        0,
        "e.self:AddToHateList(gm, 100); e.self:TarGlobal('g7ctg', 'v1', 'M5', 0, 0, 0)",
        "e.self:GetHateAmount(gm) .. ',' .. e.self:GetHateListCount() .. ',' .. e.self:GetHateListClientCount() .. ',' .. e.self:GetHateListNPCCount()",
        "100,1,1,0",
    ),
    (
        0,
        "",
        "e.self:GetHateTop():GetName() .. ',' .. e.self:GetHateTopClient():GetName() .. ',' .. e.self:GetHateRandom():GetName() .. ',' .. e.self:GetHateRandomClient():GetName()",
        "Hategm,Hategm,Hategm,Hategm",
    ),
    (
        0,
        "",
        "e.self:GetHateClosest():GetName() .. ',' .. e.self:GetHateClosestClient():GetName()",
        "Hategm,Hategm",
    ),
    (
        0,
        "",
        "tostring(e.self:GetHateTopNPC().null) .. ',' .. tostring(e.self:GetHateRandomNPC().null) .. ',' .. tostring(e.self:GetHateClosestNPC().null)",
        "true,true,true",
    ),
    (
        0,
        "",
        "#e.self:GetHateListClients().entries .. ',' .. #e.self:GetHateListNPCs().entries .. ',' .. #e.self:GetShuffledHateList().entries .. ',' .. #e.self:GetHateListByDistance().entries",
        "1,0,1,1",
    ),
    (0, "", "tostring(e.self:CheckAggro(gm))", "true"),
    // C++ 1d9cb5c: a level 1 warrior NPC with no weapon hits for the hand to hand damage 2 (nothing when the target is
    // nil); GetWeaponDamageBonus is a uint8 that wraps (1 + (1 - 28) / 3 = -8 = 248); AttackAnimation answers the skill
    // (1HBlunt 0 for an NPC); a caster-less ResistSpell and a RESIST_NONE spell resist nothing (100); no specialization
    // skill for an NPC with a plain spell
    (
        0,
        "",
        "e.self:GetWeaponDamage(gm, nil) .. ',' .. e.self:GetWeaponDamage(nil, nil) .. ',' .. e.self:GetWeaponDamageBonus(nil, false) .. ',' .. e.self:AttackAnimation(0, nil)",
        "2,0,248,0",
    ),
    (
        0,
        "",
        "math.floor(e.self:ResistSpell(0, 59992, nil)) .. ',' .. math.floor(e.self:ResistSpell(0, 59992, e.self)) .. ',' .. e.self:GetSpecializeSkillValue(59992)",
        "100,100,0",
    ),
    // the spell hate figures and the focus / mod reads of an NPC with no gear and no spells
    (
        0,
        "",
        "type(e.self:CheckAggroAmount(59992)) .. ',' .. e.self:CheckHealAggroAmount(59992)",
        "number,1",
    ),
    (
        0,
        "",
        "e.self:GetMeleeDamageMod_SE(1) .. ',' .. e.self:GetMeleeMinDamageMod_SE(1) .. ',' .. e.self:GetFcDamageAmtIncoming(gm, 59992)",
        "0,0,0",
    ),
    (
        0,
        "",
        "tostring(e.self:IsOnHatelist(gm)) .. ',' .. e.self:GetNPCHate(gm)",
        "true,100",
    ),
    (
        1,
        "e.self:SetHate(gm, 300, 50)",
        "e.self:GetHateAmount(gm) .. ',' .. e.self:GetHateAmount(gm, true) .. ',' .. e.self:GetDamageAmount(gm)",
        "300,50,50",
    ),
    (1, "", "e.self:GetNPCHate(gm)", "300"),
    (
        2,
        "e.self:WipeHateList()",
        "e.self:GetHateListCount() .. ',' .. tostring(e.self:CheckAggro(gm)) .. ',' .. e.self:GetHateAmount(gm)",
        "0,false,0",
    ),
    (
        2,
        "",
        "tostring(e.self:IsOnHatelist(gm)) .. ',' .. e.self:GetNPCHate(gm)",
        "false,0",
    ),
    // an NPC starts a cast of its own (`CastSpell(spell, target id, slot, cast time)`): it is casting a phase later
    (
        3,
        "e.self:CastSpell(59994, e.self:GetID(), 10, 4000)",
        "tostring(e.self:FindBuff(59994))",
        "false",
    ),
    (4, "", "tostring(e.self:IsCasting())", "true"),
    // no one on the list: no top damage dealer
    (2, "", "tostring(e.self:GetHateDamageTop(gm).null)", "true"),
];

#[test]
fn group7c_mob_hate_list_calls() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let mut script = format!(
        "local function r(k, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('g7c:e' .. k, tostring(v)) end\nend\nlocal function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:v' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_spawn(e)\n  if e.self:GetNPCTypeID() ~= {TYPE} then return end\n  local gm = eq.get_entity_list():GetClientByName('Hategm')\n"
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
    script += "  eq.set_timer('t0', 1000)\nend\nfunction event_timer(e)\n  local gm = eq.get_entity_list():GetClientByName('Hategm')\n";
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
    // a level 1 NPC that hits for at most 1 and does not aggro on its own
    let tweaks = vec![
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg) \
         VALUES ({TYPE}, 'HateNpc', 1, 1, 1, 100000, 0, 1, 0, 1)"
        ),
        format!(
            "INSERT INTO {{p}}spells_new (id,name,player_1,`range`,aoerange,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,skill,resisttype,effectid1,effect_base_value1,formula1) VALUES \
             ({HEAL},'G7c Heal','PLAYER_1',100,0,0,0,0,0,1,5,0,0,24,0,0,10,100)"
        ),
        // a real self buff of the spell table, taken under the id of BUFF
        format!(
            "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM (SELECT id FROM spells_new WHERE {BUFF_PICK}) t)"
        ),
        format!(
            "UPDATE {{p}}spells_new SET id = {BUFF} WHERE id = (SELECT m FROM (SELECT MIN(id) AS m FROM {{p}}spells_new WHERE {BUFF_PICK}) t)"
        ),
    ];
    run_with(tweaks, |st| async move {
        std::fs::write(global.join("global_npc.lua"), script).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let p = st.prefix.clone();
        let mut gm = st.new_gm("hategm", "Hategm").await;
        st.enter(&mut gm, "Hategm").await;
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
            if got != *want {
                let err = have.get(&format!("e{i}")).cloned().unwrap_or_default();
                bad.push(format!(
                    "{setup} => {expr}: want {want:?} got {got:?} {err}"
                ));
            }
        }
        // TarGlobal writes the quest_globals row at once, valid for 5 minutes
        let row: Option<(String, i64)> = c
            .query_first(format!(
                "SELECT value, expdate - UNIX_TIMESTAMP() FROM {p}quest_globals WHERE name = 'g7ctg'"
            ))
            .await
            .unwrap();
        match row {
            Some((v, left)) if v == "v1" && (200..=300).contains(&left) => {}
            other => bad.push(format!("TarGlobal row: {other:?}")),
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
    });
}
