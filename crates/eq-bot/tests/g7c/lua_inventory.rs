//! `Inventory` (lua_inventory.cpp) and `InventoryWhere` (gate G7): the character holds real items of the `items` table
//! (an equipped item with an augment, a lore no-drop item, a bag, a small and a giant item); a player script asks the
//! inventory what it has (`HasItemEquippedByID`, `HasItemByLoreGroup`, `HasItemByUse`, `CheckNoDrop`,
//! `CanItemFitInContainer`, `FindFreeSlot` ...), the static slot arithmetic is compared with the constants of the
//! client's slot table, and `PopItem`, `PutItem`, `SwapItem`, `PushCursor` and `DeleteItem` change the live inventory
//! (seen by reading it again). Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (key, predicate on the real table): the item picked for each key
const PICKS: &[(&str, &str)] = &[
    (
        "e",
        "itemclass = 0 AND slots > 0 AND (slots & 2097152) = 0 AND stackable = 0 AND augslot1type > 0 AND loregroup = 0",
    ),
    ("g", "itemclass = 0 AND itemtype = 54 AND augtype > 0"),
    (
        "l",
        "itemclass = 0 AND loregroup > 0 AND stackable = 0 AND nodrop = 0",
    ),
    (
        "b",
        "itemclass = 1 AND bagtype IN (0, 1) AND bagsize BETWEEN 1 AND 2 AND bagwr = 0 AND bagslots > 0",
    ),
    (
        "u",
        "itemclass = 0 AND size = 0 AND stackable = 0 AND nodrop <> 0 AND loregroup <= 0",
    ),
    (
        "x",
        "itemclass = 0 AND size >= 3 AND stackable = 0 AND nodrop <> 0 AND loregroup <= 0",
    ),
];

#[test]
fn group7c_inventory_methods() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let mut tweaks: Vec<String> = PICKS
        .iter()
        .map(|(_, w)| {
            format!(
                "INSERT IGNORE INTO {{p}}items SELECT * FROM items WHERE id = (SELECT MIN(id) FROM (SELECT id FROM items WHERE id < 30000 AND {w}) t)"
            )
        })
        .collect();
    // every item is for every class and race and the character is level 70 (the worn item counts)
    tweaks.push(
        "UPDATE {p}items SET classes = 65535, races = 65535, reqlevel = 1, reclevel = 0 WHERE id < 30000"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut ids: HashMap<&str, u32> = HashMap::new();
        for (key, w) in PICKS {
            let id: u32 = c
                .query_first(format!(
                    "SELECT id FROM {p}items WHERE id < 30000 AND {w} ORDER BY id LIMIT 1"
                ))
                .await
                .unwrap()
                .unwrap_or_else(|| panic!("an item for {key} in the table"));
            ids.insert(*key, id);
        }
        let col = |c: &'static str, id: u32| {
            format!("SELECT CAST(`{c}` AS CHAR) FROM {p}items WHERE id = {id}")
        };
        let slots: i64 = c
            .query_first::<String, _>(col("slots", ids["e"]))
            .await
            .unwrap()
            .unwrap()
            .parse()
            .unwrap();
        let eslot = slots.trailing_zeros();
        let lore: i64 = c
            .query_first::<String, _>(col("loregroup", ids["l"]))
            .await
            .unwrap()
            .unwrap()
            .parse()
            .unwrap();
        let itemtype: i64 = c
            .query_first::<String, _>(col("itemtype", ids["e"]))
            .await
            .unwrap()
            .unwrap()
            .parse()
            .unwrap();
        let bagsize: i64 = c
            .query_first::<String, _>(col("bagsize", ids["b"]))
            .await
            .unwrap()
            .unwrap()
            .parse()
            .unwrap();
        let mut bot = st.new_character("invbot", "Invbot").await;
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 70 WHERE name = 'Invbot'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = 'Invbot')"
        ))
        .await
        .unwrap();
        let (e, g, l, b, u, x) = (ids["e"], ids["g"], ids["l"], ids["b"], ids["u"], ids["x"]);
        let script = format!(
            r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
local function id(inv, slot) return inv:GetItem(slot):GetID() end
function event_command(e)
  local inv = e.self:GetInventory()
  if e.command == 'g7cns' then
    e.self:AddItem({{item_id = {e}, slot_id = {eslot}, augment_one = {g}}})
    e.self:AddItem({{item_id = {l}, slot_id = 23}})
    e.self:AddItem({{item_id = {b}, slot_id = 24}})
    e.self:AddItem({{item_id = {u}, slot_id = 25}})
    e.self:AddItem({{item_id = {x}, slot_id = 26}})
  elseif e.command == 'g7cng' then
    rec('slotid', function() return inv:CalcSlotId(23, 0) .. ',' .. inv:CalcSlotId(24, 3) end)
    rec('bagidx', function() return inv:CalcBagIdx(4213) end)
    rec('mat', function()
      local t = {{}}
      for _, s in ipairs({{2, 17, 7, 9, 12, 18, 19, 13, 14, 1}}) do t[#t + 1] = inv:CalcMaterialFromSlot(s) end
      return table.concat(t, ',')
    end)
    rec('fromMat', function()
      local t = {{}}
      for m = 0, 9 do t[#t + 1] = inv:CalcSlotFromMaterial(m) end
      return table.concat(t, ',')
    end)
    rec('where', function()
      return InventoryWhere.Personal .. ',' .. InventoryWhere.Bank .. ',' .. InventoryWhere.SharedBank .. ',' .. InventoryWhere.Trading .. ',' .. InventoryWhere.Cursor
    end)
    rec('eqid', function() return tostring(inv:HasItemEquippedByID({e})) .. ',' .. inv:CountItemEquippedByID({e}) .. ',' .. tostring(inv:HasItemEquippedByID({l})) .. ',' .. inv:CountItemEquippedByID({l}) end)
    rec('eqaug', function() return tostring(inv:HasAugmentEquippedByID({g})) .. ',' .. inv:CountAugmentEquippedByID({g}) .. ',' .. tostring(inv:HasAugmentEquippedByID(0)) end)
    rec('augids', function() local t = inv:GetAugmentIDsBySlotID({eslot}) return t[1] .. ',' .. t[2] end)
    rec('lore', function() return inv:HasItemByLoreGroup({lore}) .. ',' .. inv:HasItemByLoreGroup(2000000000) end)
    rec('use', function() return inv:HasItemByUse({itemtype}) .. ',' .. inv:HasItemByUse(255) end)
    rec('has', function() return inv:HasItem({l}) .. ',' .. inv:HasItem({l}, 1, InventoryWhere.Personal) .. ',' .. inv:HasItem({l}, 1, InventoryWhere.Bank) end)
    rec('nodrop', function() return tostring(inv:CheckNoDrop(23)) .. ',' .. tostring(inv:CheckNoDrop(25)) end)
    rec('support', function() return tostring(inv:SupportsContainers(23)) .. ',' .. tostring(inv:SupportsContainers(2)) .. ',' .. tostring(inv:SupportsContainers(33)) end)
    rec('free', function() return inv:FindFreeSlot(false, false) end)
    rec('space', function() return tostring(inv:HasSpaceForItem(inv:GetItem(25):GetItem(), 1)) end)
    rec('fit', function() return tostring(inv:CanItemFitInContainer(inv:GetItem(25):GetItem(), inv:GetItem(24):GetItem())) .. ',' .. tostring(inv:CanItemFitInContainer(inv:GetItem(26):GetItem(), inv:GetItem(24):GetItem())) end)
    rec('byinst', function() return inv:GetSlotByItemInst(inv:GetItem(23)) .. ',' .. inv:GetSlotByItemInst(inv:GetItem(30)) end)
    rec('slots', function() return id(inv, {eslot}) .. ',' .. id(inv, 23) .. ',' .. id(inv, 24) .. ',' .. id(inv, 25) .. ',' .. id(inv, 26) end)
    eq.set_data('g7c:done2', '1')
  elseif e.command == 'g7cnw' then
    local u = inv:PopItem(25)
    rec('pop', function() return u:GetID() end)
    rec('put', function() return inv:PutItem(27, u) end)
    rec('swap', function() return tostring(inv:SwapItem(23, 26)) end)
    rec('push', function() return inv:PushCursor(inv:GetItem(24)) end)
    eq.set_data('g7c:done3', '1')
  elseif e.command == 'g7cnr' then
    rec('after', function() return id(inv, 23) .. ',' .. id(inv, 24) .. ',' .. id(inv, 25) .. ',' .. id(inv, 26) .. ',' .. id(inv, 27) .. ',' .. id(inv, 33) end)
    rec('del', function() return tostring(inv:DeleteItem(26)) end)
    eq.set_data('g7c:done4', '1')
  elseif e.command == 'g7cnz' then
    rec('gone', function() return id(inv, 26) end)
    eq.set_data('g7c:done5', '1')
  end
end
"#
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut bot, "Invbot").await;
        let mut have: HashMap<String, String> = HashMap::new();
        for (round, cmd) in [
            ("done1", "#g7cns"),
            ("done2", "#g7cng"),
            ("done3", "#g7cnw"),
            ("done4", "#g7cnr"),
            ("done5", "#g7cnz"),
        ] {
            bot.say(cmd);
            if round == "done1" {
                eq_bot::time::sleep(Duration::from_millis(4000)).await;
                continue;
            }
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
                if have.contains_key(round) {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(300)).await;
            }
            assert!(have.contains_key(round), "{round} never answered");
            eq_bot::time::sleep(Duration::from_millis(1500)).await;
        }
        // item sizes for the container check
        let usize_: i64 = c
            .query_first::<String, _>(col("size", u))
            .await
            .unwrap()
            .unwrap()
            .parse()
            .unwrap();
        let xsize: i64 = c
            .query_first::<String, _>(col("size", x))
            .await
            .unwrap()
            .unwrap()
            .parse()
            .unwrap();
        let a = |k: &str| have.get(&format!("n{k}")).cloned().unwrap_or_default();
        let want: Vec<(&str, String)> = vec![
            ("slotid", "4010,4213".into()),
            ("bagidx", "3".into()),
            ("mat", "0,1,2,3,4,5,6,7,8,255".into()),
            ("fromMat", "2,17,7,9,12,18,19,13,14,-1".into()),
            ("where", "2,4,8,16,32".into()),
            ("eqid", "true,1,false,0".into()),
            ("eqaug", "true,1,false".into()),
            ("augids", format!("{g},0")),
            ("lore", "23,-1".into()),
            ("use", format!("{eslot},-1")),
            ("has", "23,23,-1".into()),
            ("nodrop", "true,false".into()),
            ("support", "true,false,true".into()),
            ("free", "27".into()),
            ("space", "true".into()),
            ("fit", format!("{},{}", usize_ <= bagsize, xsize <= bagsize)),
            ("byinst", "23,-1".into()),
            ("slots", format!("{e},{l},{b},{u},{x}")),
            ("pop", u.to_string()),
            ("put", "27".into()),
            ("swap", "true".into()),
            ("push", "33".into()),
            // the bags hold 200 slots (invbag::SLOT_COUNT); 23 and 26 swapped, 25 popped, 27 holds the popped item, the cursor the bag
            ("after", format!("{x},{b},0,{l},{u},{b}")),
            ("del", "true".into()),
            ("gone", "0".into()),
        ];
        let bad: Vec<String> = want
            .iter()
            .filter(|(k, w)| a(k) != *w)
            .map(|(k, w)| format!("{k}: want {w:?} got {:?}", a(k)))
            .collect();
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
