//! `Corpse` (lua_corpse.cpp, gate G7): a player script spawns an NPC that carries two items and some coin, kills it
//! (`Mob:Damage`) and works on the corpse it leaves (the corpse keeps the NPC's entity id): the loot list and the
//! coin the NPC carried, `SetCash` and `RemoveCash`, `RemoveItemByID`, `Lock` and `UnLock`, the looters
//! (`AddLooter`, `CanMobLoot`, `ResetLooter`), the decay timer (`SetDecayTimer`, `ResetDecayTimer`) and `Bury`.
//! Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900071;
const LOOT: u32 = 1900071;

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
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    assert!(have.contains_key(key), "{key} never answered");
    have
}

#[test]
fn group7c_corpse_methods() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    // the NPC carries a ration and one more item, and 1234 copper (1 platinum, 2 gold, 3 silver, 4 copper)
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string(),
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = (SELECT MIN(id) FROM (SELECT id FROM items WHERE id > 1425 AND id < 30000 AND stackable = 0 AND itemclass = 0 AND nodrop <> 0) t)".to_string(),
        format!(
            "INSERT INTO {{p}}loottable (id, name, mincash, maxcash, avgcoin) VALUES ({LOOT}, 'g7c corpse loot', 1234, 1234, 0)"
        ),
        format!(
            "INSERT INTO {{p}}loottable_entries (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES ({LOOT}, {LOOT}, 1, 0, 0, 100)"
        ),
        format!("INSERT INTO {{p}}lootdrop (id, name) VALUES ({LOOT}, 'g7c corpse drop')"),
        format!(
            "INSERT INTO {{p}}lootdrop_entries (lootdrop_id, item_id, item_charges, equip_item, chance, multiplier) VALUES ({LOOT}, 1425, 1, 0, 100, 1)"
        ),
        format!(
            "INSERT INTO {{p}}lootdrop_entries (lootdrop_id, item_id, item_charges, equip_item, chance, multiplier) SELECT {LOOT}, MIN(id), 1, 0, 100, 1 FROM items WHERE id > 1425 AND id < 30000 AND stackable = 0 AND itemclass = 0 AND nodrop <> 0"
        ),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, loottable_id) VALUES ({TYPE}, 'Corpse_Npc', 5, 1, 1, 100, 0, 1, {LOOT})"
        ),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let other: u32 = c
            .query_first(format!(
                "SELECT MIN(id) FROM {p}items WHERE id > 1425 AND id < 30000 AND stackable = 0 AND itemclass = 0 AND nodrop <> 0"
            ))
            .await
            .unwrap()
            .expect("a second item");
        let script = format!(
            r#"local NM = ''
local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
local function coin(c) return c:GetCopper() .. ',' .. c:GetSilver() .. ',' .. c:GetGold() .. ',' .. c:GetPlatinum() end
local function items(c)
  local t = {{}}
  for _, id in ipairs(c:GetLootList().entries) do t[#t + 1] = id end
  table.sort(t)
  return table.concat(t, ',')
end
local function find(el)
  for _, x in ipairs(el:GetCorpseList().entries) do
    if x:HasItem({other}) then return x end
  end
  return el:GetCorpseByID(0)
end
function event_command(e)
  local el = eq.get_entity_list()
  local me = e.self
  local n = el:GetNPCByNPCTypeID({TYPE})
  local c = find(el)
  if e.command == 'g7cc1' then
    eq.spawn2({TYPE}, 0, 0, me:GetX() + 5, me:GetY(), me:GetZ(), 0)
  elseif e.command == 'g7cc2' then
    n:Damage(me, 999999, 0, 1)
  elseif e.command == 'g7cc3' then
    rec('alive', function() return tostring(n.valid) .. ',' .. #el:GetCorpseList().entries end)
    rec('valid', function() return tostring(c.valid) end)
    rec('kind', function() return tostring(c:IsCorpse()) .. ',' .. tostring(c:IsNPCCorpse()) .. ',' .. tostring(c:IsPlayerCorpse()) .. ',' .. tostring(c:IsNPC()) .. ',' .. tostring(c:IsClient()) .. ',' .. tostring(c:CastToCorpse().valid) end)
    rec('items', function() return items(c) end)
    rec('count', function() return c:CountItems() end)
    rec('worn', function() return c:GetWornItem(0) end)
    rec('coin0', function() return coin(c) end)
    rec('canloot', function() return tostring(c:CanMobLoot(me:CharacterID())) .. ',' .. tostring(c:CanMobLoot(99999)) end)
    rec('locked0', function() return tostring(c:IsLocked()) end)
    c:SetCash(9, 8, 7, 6)
    c:RemoveItemByID(1425)
    c:Lock()
    c:AddLooter(me)
    c:SetDecayTimer(30000)
  elseif e.command == 'g7cc4' then
    rec('coin1', function() return coin(c) end)
    rec('count1', function() return c:CountItems() .. ',' .. items(c) end)
    rec('locked1', function() return tostring(c:IsLocked()) end)
    rec('canloot1', function() return tostring(c:CanMobLoot(me:CharacterID())) .. ',' .. tostring(c:CanMobLoot(99999)) end)
    rec('decay1', function() return c:GetDecayTime() end)
    c:RemoveCash()
    c:UnLock()
    c:ResetLooter()
    c:ResetDecayTimer()
    -- Summon without a spell: an NPC corpse has no owner (char id 0), so a client is refused
    rec('pos0', function() return c:GetX() .. ',' .. c:GetY() end)
    rec('owner', function() return c:GetOwnerName() end)
    c:Summon(me, false, false)
  elseif e.command == 'g7cc5' then
    rec('coin2', function() return coin(c) end)
    rec('locked2', function() return tostring(c:IsLocked()) end)
    rec('canloot2', function() return tostring(c:CanMobLoot(99999)) end)
    -- AllowMobLoot gives a second client the loot right (slot 1)
    local o = el:GetClientByName('Corbotb')
    rec('allow0', function() return tostring(c:CanMobLoot(o:CharacterID())) end)
    c:AllowMobLoot(o, 1)
    rec('decay2', function() return c:GetDecayTime() end)
    rec('pos1', function() return c:GetX() .. ',' .. c:GetY() end)
    rec('me', function() return me:GetX() .. ',' .. me:GetY() end)
    c:Summon(me, true, false)
  elseif e.command == 'g7cc6' then
    rec('pos2', function() return c:GetX() .. ',' .. c:GetY() end)
    local o = el:GetClientByName('Corbotb')
    rec('allow1', function() return tostring(c:CanMobLoot(o:CharacterID())) end)
    c:Bury()
  elseif e.command == 'g7cc7' then
    rec('buried', function() return tostring(find(el).null) end)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
        // a GM spawns the NPC and kills it (the path the EntityList scenario proved), the script works on its corpse
        let mut bot = st.new_gm("corgm", "Corgm").await;
        st.enter(&mut bot, "Corgm").await;
        let mut second = st.new_character("corbotb", "Corbotb").await;
        st.enter(&mut second, "Corbotb").await;
        bot.say(&format!("#npctypespawn {TYPE}"));
        // by name, not "the new spawn": the second client's own spawn can still be on its way to the first
        let spawned = |m: &eq_bot::model::Model| {
            m.spawns
                .iter()
                .find(|(_, s)| s.info.name.starts_with("Corpse_Npc"))
                .map(|(k, _)| *k)
        };
        bot.wait_until(|m| spawned(m).is_some(), Duration::from_secs(10))
            .await
            .expect("the NPC spawns");
        let npc = bot.with_model(|m| spawned(m).unwrap());
        bot.target_id(npc);
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let deaths = bot.op_count(eq_rof2::ops::OP_Death);
        bot.say("#damage 99999");
        assert!(
            bot.wait_op(eq_rof2::ops::OP_Death, deaths, Duration::from_secs(10))
                .await,
            "the NPC dies"
        );
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let mut have = HashMap::new();
        for r in 3..=7 {
            bot.say(&format!("#g7cc{r}"));
            have.extend(wait_key(&mut c, &p, &format!("doneg7cc{r}")).await);
            tokio::time::sleep(Duration::from_millis(3000)).await;
        }
        let a = |k: &str| have.get(&format!("n{k}")).cloned().unwrap_or_default();
        let mut bad: Vec<String> = Vec::new();
        let want: Vec<(&str, String)> = vec![
            ("valid", "true".into()),
            // an NPC's corpse: a corpse, not a player's, no NPC or client any more
            ("kind", "true,true,false,false,false,true".into()),
            ("items", format!("1425,{other}")),
            ("count", "2".into()),
            ("worn", "0".into()),
            ("coin0", "4,3,2,1".into()),
            // the killer (a client) holds the loot rights of the NPC corpse from the start, a stranger does not
            ("canloot", "true,false".into()),
            ("locked0", "false".into()),
            ("coin1", "9,8,7,6".into()),
            ("count1", format!("1,{other}")),
            ("locked1", "true".into()),
            ("canloot1", "true,false".into()),
            ("coin2", "0,0,0,0".into()),
            ("locked2", "false".into()),
            // ResetLooter clears who is looting now, not who may loot
            ("canloot2", "false".into()),
            ("allow0", "false".into()),
            ("allow1", "true".into()),
            ("buried", "true".into()),
        ];
        for (k, w) in want {
            if a(k) != w {
                bad.push(format!("{k}: want {w:?} got {:?}", a(k)));
            }
        }
        // Summon: refused for a client without a spell (pos stays), a spell moves the corpse to the client
        if a("pos0") != a("pos1") {
            bad.push(format!(
                "Summon(false) moved the corpse: {} -> {}",
                a("pos0"),
                a("pos1")
            ));
        }
        if a("pos2") != a("me") {
            bad.push(format!(
                "Summon(spell): corpse {} client {}",
                a("pos2"),
                a("me")
            ));
        }
        // the NPC's own name with the instance number, not the clean name
        let owner = a("owner");
        if !owner.starts_with("Corpse_Npc") || owner.contains(' ') {
            bad.push(format!("GetOwnerName: {owner:?}"));
        }
        // SetCash(9, 8, 7, 6) is copper 9, silver 8, gold 7, platinum 6; the NPC carried 1234 copper
        // the decay timer was set to 30 seconds, then reset to the corpse's own
        match (a("decay1").parse::<i64>(), a("decay2").parse::<i64>()) {
            (Ok(set), Ok(reset)) if (1..=30000).contains(&set) && reset > 30000 => {}
            (set, reset) => bad.push(format!(
                "decay timer: after SetDecayTimer(30000) {set:?}, after ResetDecayTimer {reset:?}"
            )),
        }
        if !bad.is_empty() {
            bad.push(format!(
                "(the NPC is there, corpses in the zone: {})",
                a("alive")
            ));
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
