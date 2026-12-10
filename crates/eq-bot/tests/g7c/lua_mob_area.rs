//! The hate-list and area damage calls of `Mob` and `EntityList` (gate G7): a GM bot spawns a dummy NPC N (1000000 hp,
//! harmless); its script spawns a second NPC M and puts the GM and M on N's hate list, doubles and halves the hate
//! (`DoubleAggro`, `HalveAggro`), then hurts the haters and everything around N with the `DamageHateList*` and
//! `DamageArea*` calls (the plain, clients, NPCs and percentage forms) and reads the hit points of M and of the GM;
//! it removes the GM from the lists again (`RemoveFromHateLists`, `ClearFeignAggro`) and copies the list
//! (`CopyHateList`). One step per second (an action applies after the event that asked for it). Runs a real stack
//! (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900141;
const OTHER: u32 = 1900142;
const THIRD: u32 = 1900143;
/// a detrimental and a beneficial area spell row of the scenario's own
const HURT: u32 = 1900150;
const BOON: u32 = 1900151;

/// (phase, statements, check expression, expected text): a phase sets (the statements) and a second later reads
const CASES: &[(u8, &str, &str, &str)] = &[
    (
        0,
        "e.self:AddToHateList(gm, 100); eq.spawn2(1900142, 0, 0, e.self:GetX() + 2, e.self:GetY(), e.self:GetZ(), 0)",
        "tostring(eq.get_entity_list():GetNPCByNPCTypeID(1900142).valid)",
        "true",
    ),
    (
        1,
        "e.self:AddToHateList(m, 100)",
        "e.self:GetHateAmount(gm) .. ',' .. e.self:GetHateAmount(m) .. ',' .. e.self:GetHateListNPCCount()",
        "100,100,1",
    ),
    // Mob::DoubleAggro(other) doubles the entry of `other`, HalveAggro(other) halves it
    (
        2,
        "e.self:DoubleAggro(gm); e.self:DoubleAggro(m)",
        "e.self:GetHateAmount(gm) .. ',' .. e.self:GetHateAmount(m)",
        "200,200",
    ),
    (
        3,
        "e.self:HalveAggro(gm); e.self:HalveAggro(m)",
        "e.self:GetHateAmount(gm) .. ',' .. e.self:GetHateAmount(m)",
        "100,100",
    ),
    // DamageHateList*: every hater of the kind is hit for the damage (the percentage forms for that part of the
    // maximum hit points, integer division); an NPC takes the whole damage or a little less, the GM may lose less
    (
        4,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageHateListNPCs(25, 0)"
        ),
        "tostring(m:GetMaxHP() - m:GetHP() > 0 and m:GetMaxHP() - m:GetHP() <= 25) .. ',' .. (gm:GetMaxHP() - gm:GetHP())",
        "true,0",
    ),
    (
        5,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageHateListNPCsPercentage(10, 0)"
        ),
        "tostring(m:GetMaxHP() - m:GetHP() > 0 and m:GetMaxHP() - m:GetHP() <= math.floor(m:GetMaxHP() / 100) * 10)",
        "true",
    ),
    (
        6,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageHateListClients(5, 0)"
        ),
        "tostring(gm:GetMaxHP() - gm:GetHP() <= 5) .. ',' .. (m:GetMaxHP() - m:GetHP())",
        "true,0",
    ),
    (
        7,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageHateListClientsPercentage(10, 0)"
        ),
        "tostring(gm:GetMaxHP() - gm:GetHP() <= math.floor(gm:GetMaxHP() / 100) * 10)",
        "true",
    ),
    (
        8,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageHateList(25, 0)"
        ),
        "tostring(m:GetMaxHP() - m:GetHP() > 0 and m:GetMaxHP() - m:GetHP() <= 25) .. ',' .. tostring(gm:GetMaxHP() - gm:GetHP() <= 30)",
        "true,true",
    ),
    (
        9,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageHateListPercentage(10, 0)"
        ),
        "tostring(m:GetMaxHP() - m:GetHP() > 0 and m:GetMaxHP() - m:GetHP() <= math.floor(m:GetMaxHP() / 100) * 10)",
        "true",
    ),
    // DamageArea*: everything within the distance except the NPC itself (distance 0 is no limit)
    (
        10,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageAreaNPCs(15, 0)"
        ),
        "tostring(m:GetMaxHP() - m:GetHP() > 0 and m:GetMaxHP() - m:GetHP() <= 15) .. ',' .. (gm:GetMaxHP() - gm:GetHP())",
        "true,0",
    ),
    (
        11,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageAreaNPCsPercentage(10, 0)"
        ),
        "tostring(m:GetMaxHP() - m:GetHP() > 0 and m:GetMaxHP() - m:GetHP() <= math.floor(m:GetMaxHP() / 100) * 10)",
        "true",
    ),
    (
        12,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageAreaClients(5, 0)"
        ),
        "tostring(gm:GetMaxHP() - gm:GetHP() <= 5) .. ',' .. (m:GetMaxHP() - m:GetHP())",
        "true,0",
    ),
    (
        13,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageAreaClientsPercentage(10, 0)"
        ),
        "tostring(gm:GetMaxHP() - gm:GetHP() <= math.floor(gm:GetMaxHP() / 100) * 10)",
        "true",
    ),
    (
        14,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageArea(15, 0)"
        ),
        "tostring(m:GetMaxHP() - m:GetHP() > 0 and m:GetMaxHP() - m:GetHP() <= 15)",
        "true",
    ),
    (
        15,
        concat!(
            "m:SetHP(m:GetMaxHP()); gm:SetHP(gm:GetMaxHP()); ",
            "e.self:DamageAreaPercentage(10, 0)"
        ),
        "tostring(m:GetMaxHP() - m:GetHP() > 0 and m:GetMaxHP() - m:GetHP() <= math.floor(m:GetMaxHP() / 100) * 10)",
        "true",
    ),
    // RemoveFromHateLists takes the GM off every list (N is engaged: it has haters)
    (
        16,
        "eq.get_entity_list():RemoveFromHateLists(gm, false)",
        "tostring(e.self:CheckAggro(gm)) .. ',' .. tostring(e.self:CheckAggro(m))",
        "false,true",
    ),
    (
        17,
        "e.self:AddToHateList(gm, 100)",
        "tostring(e.self:CheckAggro(gm))",
        "true",
    ),
    // ClearFeignAggro(gm) drops the GM from N's list (a level 5 NPC has no memory roll)
    (
        18,
        "eq.get_entity_list():ClearFeignAggro(gm)",
        "tostring(e.self:CheckAggro(gm))",
        "false",
    ),
    // CanAddHateForMob: M is on one list (N's): true while it is on at most two
    (
        19,
        "",
        "tostring(eq.get_entity_list():CanAddHateForMob(m))",
        "true",
    ),
    // N copies its list to M: M then has what N hates
    (
        19,
        "e.self:AddToHateList(gm, 100); e.self:CopyHateList(m)",
        "tostring(m:CheckAggro(gm)) .. ',' .. tostring(m:GetHateAmount(gm) >= 100)",
        "true,true",
    ),
    // a third NPC T for the EntityList area calls (no aggro of its own, 2 units from N, no map: always in sight)
    (
        20,
        "eq.spawn2(1900143, 0, 0, e.self:GetX() + 3, e.self:GetY(), e.self:GetZ(), 0)",
        "tostring(t.valid)",
        "true",
    ),
    // AreaTaunt(client): AETaunt -> Mob::Taunt on every NPC in range; on an idle NPC each taunt is a 50% roll that
    // adds 12 hate (bonus_hate is not used there), so after 40 tries the hate is a non-zero multiple of 12
    (
        21,
        "for i = 1, 40 do eq.get_entity_list():AreaTaunt(gm, 40, 0) end",
        "tostring(t:GetHateAmount(gm) > 0 and t:GetHateAmount(gm) % 12 == 0)",
        "true",
    ),
    // AreaAttack(attacker, distance, slot, count, from_spell, rounds): every NPC in range is attacked, 20 rounds
    (
        22,
        "t:SetHP(t:GetMaxHP()); eq.get_entity_list():AreaAttack(gm, 40, 13, 0, false, 20)",
        "tostring(t:GetHP() < t:GetMaxHP())",
        "true",
    ),
    // AreaSpell(caster, center, spell, affect_caster): a detrimental area spell hurts the NPCs around the center
    (
        23,
        "t:SetHP(t:GetMaxHP()); eq.get_entity_list():AreaSpell(gm, m, 1900150, false)",
        "tostring(t:GetHP() < t:GetMaxHP())",
        "true",
    ),
    // MassGroupBuff skips the center and gives plain NPCs nothing (only client and bot pets get the buff)
    (
        24,
        "eq.get_entity_list():MassGroupBuff(gm, m, 1900151, true)",
        "tostring(t:FindBuff(1900151)) .. ',' .. tostring(m:FindBuff(1900151))",
        "false,false",
    ),
    // Marquee goes to every client (the bot counts the OP_Marquee); MessageGroup never reaches its sender
    (
        25,
        "eq.get_entity_list():Marquee(10, 'g7c-marquee'); eq.get_entity_list():MessageGroup(gm, false, 15, 'g7c-mg')",
        "'sent'",
        "sent",
    ),
];

#[test]
fn group7c_mob_area_damage_calls() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let mut script = format!(
        "local function r(k, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('g7c:e' .. k, tostring(v)) end\nend\nlocal function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:v' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_spawn(e)\n  if e.self:GetNPCTypeID() ~= {TYPE} then return end\n  local gm = eq.get_entity_list():GetClientByName('Hategm')\n  local m = eq.get_entity_list():GetNPCByNPCTypeID({OTHER})\n  local t = eq.get_entity_list():GetNPCByNPCTypeID({THIRD})\n"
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
    script += &format!(
        "  eq.set_timer('t0', 1000)\nend\nfunction event_timer(e)\n  local gm = eq.get_entity_list():GetClientByName('Hategm')\n  local m = eq.get_entity_list():GetNPCByNPCTypeID({OTHER})\n  local t = eq.get_entity_list():GetNPCByNPCTypeID({THIRD})\n"
    );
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
    // two level 1 NPCs that hit for at most 1; the first is an npc_aggro one, which keeps NPCs on its hate list (the
    // others lose them to the AI's target check)
    let tweaks = vec![
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, npc_aggro) \
             VALUES ({TYPE}, 'AreaNpc', 1, 1, 1, 1000000, 0, 1, 0, 1, 1)"
        ),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg) \
             VALUES ({OTHER}, 'AreaOther', 1, 1, 1, 100000, 0, 1, 0, 1)"
        ),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg) \
             VALUES ({THIRD}, 'AreaThird', 1, 1, 1, 100000, 0, 1, 0, 1)"
        ),
        format!(
            "INSERT INTO {{p}}spells_new (id,name,player_1,`range`,aoerange,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,skill,resisttype,effectid1,effect_base_value1,formula1) VALUES \
             ({HURT},'G7c Hurt','PLAYER_1',100,100,0,0,0,0,0,8,0,0,24,0,0,-50,100)"
        ),
        format!(
            "INSERT INTO {{p}}spells_new (id,name,player_1,`range`,aoerange,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,skill,resisttype,effectid1,effect_base_value1,formula1) VALUES \
             ({BOON},'G7c Boon','PLAYER_1',100,100,0,0,0,0,1,8,3,10,24,0,1,10,100)"
        ),
    ];
    run_with(tweaks, |st| async move {
        std::fs::write(global.join("global_npc.lua"), script).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let p = st.prefix.clone();
        let mut gm = st.new_gm("areagm", "Hategm").await;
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
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        // Marquee reached the client; MessageGroup did not reach its own sender
        assert!(
            gm.op_count(eq_rof2::ops::OP_Marquee) >= 1,
            "no OP_Marquee arrived"
        );
        assert!(
            !gm.with_model(|m| m.texts.iter().any(|t| t.contains("g7c-mg"))),
            "MessageGroup reached its sender"
        );
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
    });
}
