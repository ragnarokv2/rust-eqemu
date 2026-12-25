//! `Spawn` (lua_spawn.cpp, gate G7): a player script takes the first spawn point of the zone's list
//! (`EntityList:GetSpawnList`), reads it (id, position, group, variance, respawn timer, condition, enabled, kill
//! count, current NPC) and the scenario compares the answers with the `spawn2` row; then the script changes the
//! variance and the respawn timer, sets the current NPC id and disables the point, and a second round reads the
//! changes and enables it again. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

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
fn group7c_spawn_methods() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let script = r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
local function f1(x) return string.format('%.1f', x) end
local function first(el)
  for sp in el:GetSpawnList().entries do return sp end
end
function event_command(e)
  local el = eq.get_entity_list()
  local sp = first(el)
  if e.command == 'g7csp1' then
    eq.set_data('g7c:spid', tostring(sp:GetID()))
    rec('valid', function() return tostring(sp.valid) .. ',' .. tostring(sp.null) end)
    rec('pos', function() return f1(sp:GetX()) .. ',' .. f1(sp:GetY()) .. ',' .. f1(sp:GetZ()) .. ',' .. f1(sp:GetHeading()) end)
    rec('group', function() return sp:SpawnGroupID() end)
    rec('timers', function() return sp:RespawnTimer() .. ',' .. sp:GetVariance() end)
    rec('cond', function() return sp:GetSpawnCondition() end)
    rec('enabled', function() return tostring(sp:Enabled()) end)
    rec('kills', function() return sp:GetKillCount() end)
    rec('npcptr', function()
      local out = false
      for n in el:GetNPCList().entries do
        if n:GetSpawnPointID() == sp:GetID() then out = true end
      end
      return tostring(sp:NPCPointerValid() == out)
    end)
    sp:SetVariance(77)
    sp:SetRespawnTimer(12345)
    sp:SetCurrentNPCID(4242)
    sp:Disable()
  elseif e.command == 'g7csp2' then
    local id = tonumber(eq.get_data('g7c:spid'))
    sp = el:GetSpawnByID(id)
    rec('timers2', function() return sp:RespawnTimer() .. ',' .. sp:GetVariance() end)
    rec('cur', function() return sp:CurrentNPCID() end)
    rec('enabled2', function() return tostring(sp:Enabled()) end)
    sp:Enable()
  elseif e.command == 'g7csp3' then
    local id = tonumber(eq.get_data('g7c:spid'))
    sp = el:GetSpawnByID(id)
    rec('enabled3', function() return tostring(sp:Enabled()) end)
    rec('missing', function() return tostring(el:GetSpawnByID(2000000000).null) .. ',' .. el:GetSpawnByID(2000000000):RespawnTimer() end)
  elseif e.command == 'g7csp4' then
    -- the actions of an event apply after it: each step is read in the round after it
    el:GetSpawnByID(tonumber(eq.get_data('g7c:spid'))):Reset()
  elseif e.command == 'g7csp5' then
    sp = el:GetSpawnByID(tonumber(eq.get_data('g7c:spid')))
    rec('reset', function() return tostring(sp:NPCPointerValid()) .. ',' .. sp:CurrentNPCID() end)
    local npc
    for n in el:GetNPCList().entries do npc = n break end
    if npc then sp:SetNPCPointer(npc) end
  elseif e.command == 'g7csp6' then
    sp = el:GetSpawnByID(tonumber(eq.get_data('g7c:spid')))
    rec('setptr', function() return tostring(sp:NPCPointerValid()) end)
    -- the pointer set above is a live NPC the point did not spawn: reset it again before the other calls
    sp:Reset()
    sp:LoadGrid()
    sp:ForceDespawn()
    rec('guard', function() return 'ok' end)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("spawnbot", "Spawnbot").await;
        st.enter(&mut bot, "Spawnbot").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;

        bot.say("#g7csp1");
        let mut have = wait_key(&mut c, &p, "doneg7csp1").await;
        let spid: u32 = have["spid"].parse().expect("a spawn point id");
        let row: (u32, f32, f32, f32, f32, u32, u32) = c
            .query_first(format!(
                "SELECT spawngroupID, x, y, z, heading, respawntime, variance FROM {p}spawn2 WHERE id = {spid}"
            ))
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("a row for the spawn point {spid}"));
        let cond: u32 = c
            .query_first(format!(
                "SELECT _condition FROM {p}spawn2 WHERE id = {spid}"
            ))
            .await
            .unwrap()
            .unwrap();
        let mut bad: Vec<String> = Vec::new();
        let a = |have: &HashMap<String, String>, k: &str| {
            have.get(&format!("n{k}")).cloned().unwrap_or_default()
        };
        let mut check = |k: &str, got: String, want: String| {
            if got != want {
                bad.push(format!("{k}: want {want:?} got {got:?}"));
            }
        };
        check("valid", a(&have, "valid"), "true,false".into());
        check(
            "pos",
            a(&have, "pos"),
            format!("{:.1},{:.1},{:.1},{:.1}", row.1, row.2, row.3, row.4),
        );
        check("group", a(&have, "group"), row.0.to_string());
        check("timers", a(&have, "timers"), format!("{},{}", row.5, row.6));
        check("cond", a(&have, "cond"), cond.to_string());
        check("enabled", a(&have, "enabled"), "true".into());
        check("kills", a(&have, "kills"), "0".into());
        check("npcptr", a(&have, "npcptr"), "true".into());

        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        bot.say("#g7csp2");
        have.extend(wait_key(&mut c, &p, "doneg7csp2").await);
        check("timers2", a(&have, "timers2"), "12345,77".into());
        check("cur", a(&have, "cur"), "4242".into());
        check("enabled2", a(&have, "enabled2"), "false".into());

        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        bot.say("#g7csp3");
        have.extend(wait_key(&mut c, &p, "doneg7csp3").await);
        check("enabled3", a(&have, "enabled3"), "true".into());
        // a point the zone does not have is a null spawn that answers 0
        check("missing", a(&have, "missing"), "true,0".into());
        // Reset forgets the NPC: no pointer, no current id; SetNPCPointer makes the pointer valid again
        for n in 4..=6 {
            eq_bot::time::sleep(Duration::from_millis(2000)).await;
            bot.say(&format!("#g7csp{n}"));
            have.extend(wait_key(&mut c, &p, &format!("doneg7csp{n}")).await);
        }
        check("reset", a(&have, "reset"), "false,0".into());
        check("setptr", a(&have, "setptr"), "true".into());
        check("guard", a(&have, "guard"), "ok".into());
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
