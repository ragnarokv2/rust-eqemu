//! `Object` (lua_object.cpp, gate G7): a quest script makes a ground object from a model and one from an item
//! (`eq.create_ground_object_from_model`, `eq.create_ground_object`), reads what the object says (id, type, model,
//! item, position, `IsGroundSpawn`), changes it (`SetType`, `SetIcon`, `SetModelName`, `SetItemID`, `Save`,
//! `VarSave`, `StartDecay`, `ClearUser`, `Close`, `Repop`, `SetID`) and depops it; the scenario compares each answer
//! with what the C++ gives and the saved row with the object's data. Runs a real stack (scratch tables); skips
//! without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

#[test]
fn group7c_object_methods() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = (SELECT MIN(id) FROM (SELECT id FROM items WHERE id > 1000 AND id < 30000 AND itemclass = 0 AND stackable = 0 AND nodrop <> 0 AND loregroup <= 0) t)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let item: u32 = c
            .query_first(format!(
                "SELECT MIN(id) FROM {p}items WHERE id > 1000 AND id < 30000 AND itemclass = 0 AND stackable = 0 AND nodrop <> 0 AND loregroup <= 0"
            ))
            .await
            .unwrap()
            .expect("an item in the table");
        let script = format!(
            r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
local function f1(x) return string.format('%.1f', x) end
local function find(el)
  for o in el:GetObjectList().entries do
    if o:GetItemID() == {item} then return o end
  end
  return nil
end
function event_command(e)
  local el = eq.get_entity_list()
  if e.command == 'g7cos1' then
    local id = eq.create_ground_object_from_model('G7CMODEL', 11.5, 22.5, 3.5, 90, 2, 0)
    eq.set_data('g7c:noid', tostring(id))
    eq.create_ground_object({item}, 33.5, 44.5, 5.5, 0, 600000)
    eq.set_data('g7c:done1', '1')
  elseif e.command == 'g7cos2' then
    local oid = tonumber(eq.get_data('g7c:noid'))
    local o = el:GetObjectByID(oid)
    rec('valid', function() return tostring(o.valid) .. ',' .. tostring(o.null) end)
    rec('id', function() return o:GetID() end)
    rec('dbid', function() return o:GetDBID() end)
    rec('type', function() return o:GetType() end)
    rec('model', function() return o:GetModelName() end)
    rec('item', function() return o:GetItemID() end)
    rec('ground', function() return tostring(o:IsGroundSpawn()) end)
    rec('pos', function() return f1(o:GetX()) .. ',' .. f1(o:GetY()) .. ',' .. f1(o:GetZ()) .. ',' .. f1(o:GetHeading()) end)
    local io = find(el)
    rec('inull', function() return tostring(io ~= nil) end)
    if io then
      rec('iitem', function() return io:GetItemID() end)
      rec('ipos', function() return f1(io:GetX()) .. ',' .. f1(io:GetY()) .. ',' .. f1(io:GetZ()) end)
      rec('iground', function() return tostring(io:IsGroundSpawn()) end)
    end
    rec('bydb', function() return tostring(el:GetObjectByDBID(987654321).null) end)
    o:SetType(3)
    o:SetIcon(77)
    o:SetModelName('G7CNEWMODEL')
    o:SetItemID({item})
    rec('save', function() return tostring(o:Save()) end)
    rec('varsave0', function() return o:VarSave() end)
    eq.set_data('g7c:done2', '1')
  elseif e.command == 'g7cos3' then
    local oid = tonumber(eq.get_data('g7c:noid'))
    local o = el:GetObjectByID(oid)
    rec('type2', function() return o:GetType() end)
    rec('icon2', function() return o:GetIcon() end)
    rec('model2', function() return o:GetModelName() end)
    rec('item2', function() return o:GetItemID() end)
    rec('dbid2', function() return o:GetDBID() end)
    rec('varsave', function() return o:VarSave() end)
    rec('bydb2', function() return el:GetObjectByDBID(o:GetDBID()):GetID() end)
    rec('misc', function()
      o:StartDecay()
      o:ClearUser()
      o:Close()
      o:Repop()
      return 'ok'
    end)
    o:SetID(1234)
    eq.set_data('g7c:done3', '1')
  elseif e.command == 'g7cos4' then
    local oid = tonumber(eq.get_data('g7c:noid'))
    local o = el:GetObjectByID(oid)
    rec('id4', function() return o:GetID() end)
    rec('lookup4', function() return tostring(el:GetObjectByID(1234).null) end)
    o:Delete()
    eq.set_data('g7c:done4', '1')
  elseif e.command == 'g7cos5' then
    local oid = tonumber(eq.get_data('g7c:noid'))
    local o = el:GetObjectByID(oid)
    rec('kept', function() return tostring(o.null) .. ',' .. o:GetDBID() .. ',' .. o:GetModelName() end)
    o:Depop()
    eq.set_data('g7c:done5', '1')
  elseif e.command == 'g7cos6' then
    local oid = tonumber(eq.get_data('g7c:noid'))
    rec('gone', function() return tostring(el:GetObjectByID(oid).null) end)
    eq.set_data('g7c:done6', '1')
  end
end
"#
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("objbot", "Objbot").await;
        st.enter(&mut bot, "Objbot").await;
        let mut have: HashMap<String, String> = HashMap::new();
        let mut row: Option<(u32, String, u32, u32, u32)> = None;
        let mut after_delete: Option<u32> = None;
        for (n, cmd) in [
            "#g7cos1", "#g7cos2", "#g7cos3", "#g7cos4", "#g7cos5", "#g7cos6",
        ]
        .iter()
        .enumerate()
        {
            if n == 3 {
                // the saved row, before Delete
                row = c
                    .query_first(format!(
                        "SELECT id, objectname, itemid, `type`, icon FROM {p}object WHERE objectname = 'G7CNEWMODEL'"
                    ))
                    .await
                    .unwrap();
            }
            if n == 4 {
                after_delete = c
                    .query_first(format!(
                        "SELECT COUNT(*) FROM {p}object WHERE objectname = 'G7CNEWMODEL'"
                    ))
                    .await
                    .unwrap();
            }
            let round = format!("done{}", n + 1);
            bot.say(cmd);
            for _ in 0..100 {
                let rows: Vec<(String, String)> = c
                    .query(format!(
                        "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
                    ))
                    .await
                    .unwrap();
                have.extend(
                    rows.into_iter()
                        .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v)),
                );
                if have.contains_key(&round) {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(300)).await;
            }
            assert!(have.contains_key(&round), "{round} never answered");
            eq_bot::time::sleep(Duration::from_millis(2000)).await;
        }
        let oid = have["noid"].clone();
        let db_id = row.as_ref().map_or(0, |r| r.0);
        let a = |k: &str| have.get(&format!("n{k}")).cloned().unwrap_or_default();
        let want: Vec<(&str, String)> = vec![
            ("valid", "true,false".into()),
            ("id", oid.clone()),
            ("dbid", "0".into()),
            ("type", "2".into()),
            ("model", "G7CMODEL".into()),
            ("item", "0".into()),
            ("ground", "false".into()),
            ("pos", "11.5,22.5,3.5,90.0".into()),
            ("inull", "true".into()),
            ("iitem", item.to_string()),
            ("ipos", "33.5,44.5,5.5".into()),
            ("iground", "false".into()),
            ("bydb", "true".into()),
            ("save", "true".into()),
            ("varsave0", "0".into()),
            ("type2", "3".into()),
            ("icon2", "77".into()),
            ("model2", "G7CNEWMODEL".into()),
            ("item2", item.to_string()),
            ("dbid2", db_id.to_string()),
            ("varsave", db_id.to_string()),
            ("bydb2", oid.clone()),
            ("misc", "ok".into()),
            // SetID changes the object's id; the entity list keeps it under the first one
            ("id4", "1234".into()),
            ("lookup4", "true".into()),
            ("kept", format!("false,{db_id},G7CNEWMODEL")),
            ("gone", "true".into()),
        ];
        let mut bad: Vec<String> = Vec::new();
        for (k, w) in want {
            if a(k) != w {
                bad.push(format!("{k}: want {w:?} got {:?}", a(k)));
            }
        }
        // Delete removes the row and leaves the object in the zone
        if after_delete != Some(0) {
            bad.push(format!("Delete left {after_delete:?} rows"));
        }
        match row {
            Some((_, name, itemid, kind, icon)) => {
                if (name.as_str(), itemid, kind, icon) != ("G7CNEWMODEL", item, 3, 77) {
                    bad.push(format!("Save row: {name} {itemid} {kind} {icon}"));
                }
            }
            None => bad.push("Save left no row in object".to_string()),
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
