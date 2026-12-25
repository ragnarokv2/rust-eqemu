//! A quest script kills an NPC (gate G7): a player's script spawns an NPC that carries a ration (`eq.spawn2`) and
//! kills it with `Mob:Damage(me, ...)`. `Mob::CommonDamage` puts the attacker on the NPC's hate list before the hit
//! lands, so `NPC::Death` credits the kill to the player: the NPC leaves a corpse with its loot and the player
//! gets experience. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900081;
const LOOT: u32 = 1900081;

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
fn group7c_a_script_kill_leaves_a_corpse_and_pays_exp() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string(),
        format!(
            "INSERT INTO {{p}}loottable (id, name, mincash, maxcash, avgcoin) VALUES ({LOOT}, 'g7c kill loot', 0, 0, 0)"
        ),
        format!(
            "INSERT INTO {{p}}loottable_entries (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES ({LOOT}, {LOOT}, 1, 0, 0, 100)"
        ),
        format!("INSERT INTO {{p}}lootdrop (id, name) VALUES ({LOOT}, 'g7c kill drop')"),
        format!(
            "INSERT INTO {{p}}lootdrop_entries (lootdrop_id, item_id, item_charges, equip_item, chance, multiplier) VALUES ({LOOT}, 1425, 1, 0, 100, 1)"
        ),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, loottable_id) VALUES ({TYPE}, 'Kill_Npc', 5, 1, 1, 100, 0, 1, {LOOT})"
        ),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let script = format!(
            r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
function event_command(e)
  local el = eq.get_entity_list()
  local me = e.self
  if e.command == 'g7ck1' then
    rec('exp0', function() return me:GetEXP() end)
    eq.spawn2({TYPE}, 0, 0, me:GetX() + 5, me:GetY(), me:GetZ(), 0)
  elseif e.command == 'g7ck2' then
    el:GetNPCByNPCTypeID({TYPE}):Damage(me, 999999, 0, 1)
  elseif e.command == 'g7ck3' then
    rec('exp1', function() return me:GetEXP() end)
    rec('gone', function() return tostring(el:GetNPCByNPCTypeID({TYPE}).null) end)
    rec('corpse', function()
      for _, x in ipairs(el:GetCorpseList().entries) do
        if x:HasItem(1425) then return 'with the ration' end
      end
      return 'none'
    end)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("killbot", "Killbot").await;
        st.enter(&mut bot, "Killbot").await;
        let known: std::collections::HashSet<u16> =
            bot.with_model(|m| m.spawns.keys().copied().collect());
        bot.say("#g7ck1");
        bot.wait_until(
            |m| m.spawns.keys().any(|k| !known.contains(k)),
            Duration::from_secs(10),
        )
        .await
        .expect("the NPC spawns");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        bot.say("#g7ck2");
        let _ = wait_key(&mut c, &p, "doneg7ck2").await;
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        bot.say("#g7ck3");
        let have = wait_key(&mut c, &p, "doneg7ck3").await;
        let a = |k: &str| have.get(&format!("n{k}")).cloned().unwrap_or_default();
        let mut bad: Vec<String> = Vec::new();
        if a("gone") != "true" {
            bad.push(format!("the NPC is still there: {:?}", a("gone")));
        }
        if a("corpse") != "with the ration" {
            bad.push(format!("the corpse: {:?}", a("corpse")));
        }
        match (a("exp0").parse::<i64>(), a("exp1").parse::<i64>()) {
            (Ok(before), Ok(after)) if after > before => {}
            (before, after) => bad.push(format!(
                "the killer's experience: {before:?} then {after:?}"
            )),
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
