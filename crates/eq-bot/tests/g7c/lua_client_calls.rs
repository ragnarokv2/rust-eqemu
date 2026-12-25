//! Four `Client` calls of lua_client.cpp (gate G7) with what client.cpp (upstream 1d9cb5c) gives:
//! `CheckIncreaseSkill(skill, target, chance_mod)` (client.cpp:3038: a chance modifier of 100000 makes the skill-up
//! certain while the skill is below its cap), `SetBaseClass(class)` (client.h:534: the profile's class, which
//! `GetClassAbbreviation` reads, while `GetClass` stays), `SetPrimaryWeaponOrnamentation(model)` (client.cpp:9738: the
//! equipped weapon's `ornament_idfile` row is updated and "Your primary weapon appearance has been modified." is told)
//! and `SendOPTranslocateConfirm(caster, spell)` (client.cpp:4455: one OP_Translocate; a second one while the first is
//! pending sends nothing). Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// A droppable one-hand weapon the scenario puts in the primary slot
const WEAPON: u32 = 5001;

async fn wait_key(c: &mut mysql_async::Conn, p: &str, key: &str) -> HashMap<String, String> {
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
        if have.contains_key(key) {
            break;
        }
        eq_bot::time::sleep(Duration::from_millis(300)).await;
    }
    assert!(have.contains_key(key), "{key} never answered");
    have
}

#[test]
fn group7c_client_skill_class_ornament_translocate() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    // an augmentation sealer (a bag of type 53): the client keeps one in a general slot
    let tweaks =
        vec!["INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 66180".to_string()];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let script = format!(
            r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
function event_command(e)
  local me = e.self
  if e.command == 'g7cc1' then
    rec('class0', function() return me:GetClass() .. ',' .. me:GetClassAbbreviation() end)
    rec('skill0', function() return me:GetRawSkill(15) end)
    me:AddItem({{item_id = {WEAPON}, slot_id = 13}})
    me:AddItem({{item_id = {WEAPON}, slot_id = 14}})
    me:SetBaseClass(4)
    me:CheckIncreaseSkill(15, nil, 100000)
  elseif e.command == 'g7cc3' then
    me:AddItem({{item_id = 66180, slot_id = 31}})
  elseif e.command == 'g7cc4' then
    me:UseAugmentContainer(30)
    me:UseAugmentContainer(31)
  elseif e.command == 'g7cc2' then
    rec('class1', function() return me:GetClass() .. ',' .. me:GetClassAbbreviation() end)
    rec('skill1', function() return me:GetRawSkill(15) end)
    me:SetPrimaryWeaponOrnamentation(777)
    me:SetSecondaryWeaponOrnamentation(888)
    me:SendOPTranslocateConfirm(me, 1422)
    me:SendOPTranslocateConfirm(me, 1422)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("callbot", "Callbot").await;
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 20 WHERE name = 'Callbot'"
        ))
        .await
        .unwrap();
        st.enter(&mut bot, "Callbot").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        let translocates = bot.op_count(eq_rof2::ops::OP_Translocate);
        bot.say("#g7cc1");
        let mut have = wait_key(&mut c, &p, "doneg7cc1").await;
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        bot.say("#g7cc2");
        have.extend(wait_key(&mut c, &p, "doneg7cc2").await);
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        // UseAugmentContainer (client.cpp:12290, Object::HandleAugmentation): a slot with no sealer is "not a container",
        // a sealer with no items is "too few items"
        bot.say("#g7cc3");
        wait_key(&mut c, &p, "doneg7cc3").await;
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        bot.say("#g7cc4");
        wait_key(&mut c, &p, "doneg7cc4").await;
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        let mut bad: Vec<String> = Vec::new();
        for line in [
            "Error: This item is not a container!",
            "Error: Too few items in augmentation container.",
        ] {
            if !bot.with_model(|m| m.texts.iter().any(|x| x.contains(line))) {
                bad.push(format!("no '{line}' line arrived"));
            }
        }
        let got = |k: &str| have.get(&format!("n{k}")).cloned().unwrap_or_default();
        // the class the character was made with, then the base class of a ranger and the same class
        let class0 = got("class0");
        let (class, abbr0) = class0.split_once(',').unwrap_or(("", ""));
        let class1 = got("class1");
        if class1 != format!("{class},RNG") {
            bad.push(format!(
                "SetBaseClass(4): {class0:?} then {class1:?}, want GetClass kept and the abbreviation RNG"
            ));
        }
        if abbr0 == "RNG" {
            bad.push("the character was already a ranger".into());
        }
        let (s0, s1) = (got("skill0").parse::<i64>(), got("skill1").parse::<i64>());
        match (s0, s1) {
            (Ok(a), Ok(b)) if b == a + 1 => {}
            other => bad.push(format!(
                "CheckIncreaseSkill(15, nil, 100000): skill {other:?}, want one more"
            )),
        }
        let ornament: Option<u32> = c
            .query_first(format!(
                "SELECT ornament_idfile FROM {p}inventory WHERE slot_id = 13 AND character_id = (SELECT id FROM {p}character_data WHERE name = 'Callbot')"
            ))
            .await
            .unwrap();
        if ornament != Some(777) {
            bad.push(format!("ornament_idfile of the primary: {ornament:?}"));
        }
        let second: Option<u32> = c
            .query_first(format!(
                "SELECT ornament_idfile FROM {p}inventory WHERE slot_id = 14 AND character_id = (SELECT id FROM {p}character_data WHERE name = 'Callbot')"
            ))
            .await
            .unwrap();
        if second != Some(888) {
            bad.push(format!("ornament_idfile of the secondary: {second:?}"));
        }
        for which in ["primary", "secondary"] {
            if !bot.with_model(|m| {
                m.texts.iter().any(|x| {
                    x.contains(&format!(
                        "Your {which} weapon appearance has been modified."
                    ))
                })
            }) {
                bad.push(format!("no '{which} weapon appearance' line arrived"));
            }
        }
        let sent = bot.op_count(eq_rof2::ops::OP_Translocate) - translocates;
        if sent != 1 {
            bad.push(format!(
                "SendOPTranslocateConfirm twice sent {sent} OP_Translocate, want 1"
            ));
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
