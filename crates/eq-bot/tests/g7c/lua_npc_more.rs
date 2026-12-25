//! More `NPC` methods (gate G7): a GM bot spawns an NPC type whose `npc_types` row holds known values; a global NPC
//! script reads the getters when the NPC spawns (what the row says) and, after setting state, a second later (what the
//! setters did); the answers go to data buckets and the scenario compares them with what the C++ gives. Runs a real
//! stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900091;

/// (phase, statements, check expression, expected text): phase 0 is read when the NPC spawns plus a second, phase 1 is
/// set after that and read a second later
const CASES: &[(u8, &str, &str, &str)] = &[
    (0, "", "e.self:GetLoottableID()", "777"),
    (0, "", "e.self:GetNPCFactionID()", "888"),
    (0, "", "e.self:GetNPCSpellsID()", "999"),
    (0, "", "e.self:GetNPCSpellsEffectsID()", "555"),
    (
        0,
        "",
        "e.self:GetPrimSkill() .. ',' .. e.self:GetSecSkill()",
        "1,3",
    ),
    (
        0,
        "",
        "e.self:GetMinDMG() .. ',' .. e.self:GetMaxDMG()",
        "11,22",
    ),
    (
        0,
        "",
        "string.format('%.0f,%.0f,%.0f', e.self:GetAccuracyRating(), e.self:GetAvoidanceRating(), e.self:GetRawAC())",
        "123,77,45",
    ),
    (
        0,
        "",
        "string.format('%.0f,%.0f', e.self:GetHealScale(), e.self:GetSpellScale())",
        "120,130",
    ),
    (0, "", "e.self:GetNPCTintIndex()", "9"),
    (
        0,
        "",
        "tostring(e.self:IsRareSpawn()) .. ',' .. tostring(e.self:IsUnderwaterOnly()) .. ',' .. tostring(e.self:IsAnimal())",
        "true,true,true",
    ),
    (0, "", "tostring(e.self:GetKeepsSoldItems())", "true"),
    (0, "", "tostring(e.self:IsMultiQuestEnabled())", "false"),
    (0, "", "e.self:GetSp2()", "0"),
    (
        0,
        "",
        "tostring(e.self:GetGuardPointX() == e.self:GetX()) .. tostring(e.self:GetGuardPointY() == e.self:GetY()) .. tostring(e.self:GetGuardPointZ() == e.self:GetZ())",
        "truetruetrue",
    ),
    (
        0,
        "",
        "tostring(e.self:GetSpawnPointX() == e.self:GetX()) .. tostring(e.self:GetSpawnPointY() == e.self:GetY()) .. tostring(e.self:GetSpawnPointZ() == e.self:GetZ())",
        "truetruetrue",
    ),
    (
        0,
        "",
        "tostring(e.self:GetSpawn().null) .. ',' .. e.self:GetSpawnKillCount() .. ',' .. e.self:CountLoot()",
        "true,0,0",
    ),
    // the row's attack_delay 30 is 3000 (tenths of a second times 100), the attack speed stays the raw 0; the max damage
    // of level 5 is 5 * 2 + 2 whatever the row says; the primary faction is the npc_faction row's
    (
        0,
        "",
        "e.self:GetAttackDelay() .. ',' .. string.format('%.0f', e.self:GetAttackSpeed()) .. ',' .. e.self:GetMaxDamage(5) .. ',' .. e.self:GetPrimaryFaction() .. ',' .. tostring(e.self:HasSpecialAbilities())",
        "3000,0,12,4242,false",
    ),
    // the score of a level 5 NPC of 100 hp and 22 max damage: 4 (level) + 2 (hp over the level's 75) + 3 (damage over
    // the level's 8) + 1 (a spell list id above 12 below level 16)
    (0, "", "string.format('%.0f', e.self:GetScore())", "10"),
    // AI_Start saves the guard spot at spawn; a plain NPC has no swarm owner or target and no waypoints
    (
        0,
        "",
        "tostring(e.self:IsGuarding()) .. ',' .. e.self:GetSwarmOwner() .. ',' .. e.self:GetSwarmTarget() .. ',' .. e.self:GetMaxWp() .. ',' .. e.self:GetWaypointMax()",
        "true,0,0,0,0",
    ),
    (
        0,
        "e.self:AddAISpellEffect(1, 5, 0, 0)",
        "tostring(e.self:HasAISpellEffect(1))",
        "true",
    ),
    (
        1,
        "e.self:RemoveAISpellEffect(1)",
        "tostring(e.self:HasAISpellEffect(1))",
        "false",
    ),
    // no swarm info: SetSwarmTarget changes nothing; SaveGuardSpot(true) clears the guard spot
    (
        1,
        "e.self:SetSwarmTarget(5); e.self:SaveGuardSpot(true)",
        "e.self:GetSwarmTarget() .. ',' .. tostring(e.self:IsGuarding()) .. ',' .. e.self:GetGuardPointX() .. ',' .. e.self:GetGuardPointY() .. ',' .. e.self:GetGuardPointZ()",
        "0,false,0,0,0",
    ),
    // an NPC is a mob and an NPC, not a client or a corpse; the cast to NPC is itself, the others are null
    (
        0,
        "",
        "tostring(e.self:IsNPC()) .. ',' .. tostring(e.self:IsMob()) .. ',' .. tostring(e.self:IsClient()) .. ',' .. tostring(e.self:IsCorpse()) .. ',' .. tostring(e.self:IsOfClientBot()) .. ',' .. e.self:CastToNPC():GetNPCTypeID() .. ',' .. tostring(e.self:CastToClient().null)",
        "true,true,false,false,false,1900091,true",
    ),
    // AddLootTable puts a loot table's items on the NPC, ClearItemList takes them all off
    (
        1,
        "e.self:AddLootTable(778)",
        "e.self:CountLoot() .. ',' .. tostring(e.self:HasItem(1425))",
        "1,true",
    ),
    (2, "e.self:ClearItemList()", "e.self:CountLoot()", "0"),
    (
        1,
        "e.self:SetNPCFactionID(901)",
        "e.self:GetNPCFactionID()",
        "901",
    ),
    // NPC::SetNPCTintIndex only sends the appearance packet; the stored index stays the type's
    (
        1,
        "e.self:SetNPCTintIndex(3)",
        "e.self:GetNPCTintIndex()",
        "9",
    ),
    (
        1,
        "e.self:SetPrimSkill(2); e.self:SetSecSkill(4)",
        "e.self:GetPrimSkill() .. ',' .. e.self:GetSecSkill()",
        "2,4",
    ),
    (1, "e.self:SetSp2(5)", "e.self:GetSp2()", "5"),
    (1, "e.self:SetGrid(6)", "e.self:GetGrid()", "6"),
    (
        1,
        "e.self:SetFollowID(77); e.self:SetFollowDistance(222); e.self:SetFollowCanRun(false)",
        "e.self:GetFollowID() .. ',' .. e.self:GetFollowDistance() .. ',' .. tostring(e.self:GetFollowCanRun())",
        "77,222,false",
    ),
    (
        1,
        "e.self:SetTaunting(true)",
        "tostring(e.self:IsTaunting())",
        "true",
    ),
    (
        1,
        "e.self:SetPetSpellID(55)",
        "e.self:GetPetSpellID()",
        "55",
    ),
    (
        1,
        "e.self:SetSpellFocusDMG(10); e.self:SetSpellFocusHeal(20)",
        "e.self:GetSpellFocusDMG() .. ',' .. e.self:GetSpellFocusHeal()",
        "10,20",
    ),
    (
        1,
        "e.self:SetLDoNLocked(true); e.self:SetLDoNLockedSkill(77); e.self:SetLDoNTrapType(2); e.self:SetLDoNTrapSpellID(33); e.self:SetLDoNTrapped(true); e.self:SetLDoNTrapDetected(true)",
        "tostring(e.self:IsLDoNLocked()) .. ',' .. e.self:GetLDoNLockedSkill() .. ',' .. e.self:GetLDoNTrapType() .. ',' .. e.self:GetLDoNTrapSpellID() .. ',' .. tostring(e.self:IsLDoNTrapped()) .. ',' .. tostring(e.self:IsLDoNTrapDetected())",
        "true,77,2,33,true,true",
    ),
    (
        1,
        "e.self:SetNPCAggro(true)",
        "tostring(e.self:GetNPCAggro())",
        "true",
    ),
    (
        1,
        "e.self:SetKeepsSoldItems(false)",
        "tostring(e.self:GetKeepsSoldItems())",
        "false",
    ),
    (
        1,
        "e.self:MultiQuestEnable()",
        "tostring(e.self:IsMultiQuestEnabled())",
        "true",
    ),
    (
        1,
        "e.self:ModifyNPCStat('ac', '500')",
        "string.format('%.0f', e.self:GetNPCStat('ac'))",
        "500",
    ),
];

#[test]
fn group7c_npc_row_getters_and_setters() {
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
    // bodytype 21 is an animal; the row holds known values for the getters
    let tweaks = vec![format!(
        "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, loottable_id, npc_faction_id, npc_spells_id, npc_spells_effects_id, prim_melee_type, sec_melee_type, mindmg, maxdmg, Accuracy, Avoidance, AC, healscale, spellscale, npc_tint_id, rare_spawn, underwater, keeps_sold_items, multiquest_enabled, attack_delay) \
         VALUES ({TYPE}, 'More_Npc', 5, 1, 1, 100, 0, 21, 777, 888, 999, 555, 1, 3, 11, 22, 123, 77, 45, 120, 130, 9, 1, 1, 1, 0, 30)"
    ), "REPLACE INTO {p}npc_faction (id, name, primaryfaction, ignore_primary_assist) VALUES (888, 'g7c', 4242, 0)".to_string(),
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string(),
        "INSERT INTO {p}loottable (id, name, mincash, maxcash, avgcoin) VALUES (778, 'g7c more loot', 0, 0, 0)".to_string(),
        "INSERT INTO {p}loottable_entries (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES (778, 778, 1, 0, 0, 100)".to_string(),
        "INSERT INTO {p}lootdrop (id, name) VALUES (778, 'g7c more drop')".to_string(),
        "INSERT INTO {p}lootdrop_entries (lootdrop_id, item_id, item_charges, equip_item, chance, multiplier) VALUES (778, 1425, 1, 0, 100, 1)".to_string(),
    ];
    run_with(tweaks, |st| async move {
        std::fs::write(global.join("global_npc.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let p = st.prefix.clone();
        let mut gm = st.new_gm("npcmoregm", "Npcmoregm").await;
        st.enter(&mut gm, "Npcmoregm").await;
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
