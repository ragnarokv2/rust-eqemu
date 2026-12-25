//! The `ItemInst` methods of lua_iteminst.cpp (gate G7): the character holds real items of the `items` table (a
//! weapon, a stack, an augmentable item with an augment socketed, a potion, a bag, an arrow); a player script reads
//! what the instance says (`inv:GetItem(slot)`: id, name, type checks, sockets, link ...) and the scenario compares
//! each answer with the item's row. A second round sets what the setters change (charges, color, attuned, price,
//! custom data, evolve amount and progression) and a third reads them from the inventory again. Runs a real
//! stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (key, slot, row of the real table): the item picked for each key
const PICKS: &[(&str, u32, &str)] = &[
    (
        "w",
        23,
        "itemclass = 0 AND damage > 0 AND delay > 0 AND itemtype IN (0, 1, 2, 3, 4, 5) AND slots > 0 AND stackable = 0",
    ),
    (
        "s",
        24,
        "itemclass = 0 AND stackable = 1 AND stacksize >= 20 AND itemtype NOT IN (7, 19, 27, 21)",
    ),
    (
        "a",
        25,
        "itemclass = 0 AND augslot1type > 0 AND augslot2type = 0 AND stackable = 0 AND slots > 0",
    ),
    ("p", 26, "itemtype = 21 AND itemclass = 0"),
    ("b", 27, "itemclass = 1 AND bagslots > 0"),
    ("r", 28, "itemtype = 27 AND itemclass = 0 AND stackable = 1"),
    ("g", 29, "itemclass = 0 AND itemtype = 54 AND augtype > 0"),
];

/// The columns of the item row the answers are compared with
const COLS: &[&str] = &[
    "name",
    "itemtype",
    "itemclass",
    "stackable",
    "damage",
    "delay",
    "clicktype",
    "augtype",
    "slots",
    "classes",
    "races",
    "scriptfileid",
    "evoitem",
    "evoid",
    "evolvinglevel",
    "evomax",
    "augslot1type",
    "augslot2type",
    "augslot3type",
    "augslot4type",
    "augslot5type",
    "augslot6type",
];

#[test]
fn group7c_item_inst_methods() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let mut tweaks: Vec<String> = PICKS
        .iter()
        .map(|(_, _, w)| {
            format!(
                "INSERT IGNORE INTO {{p}}items SELECT * FROM items WHERE id = (SELECT MIN(id) FROM (SELECT id FROM items WHERE id < 30000 AND {w}) t)"
            )
        })
        .collect();
    // every item is for every class and race, the weapon for class 2 only (IsEquipable asks the class bit)
    tweaks.push("UPDATE {p}items SET classes = 65535, races = 65535 WHERE id < 30000".to_string());
    tweaks.push(format!(
        "UPDATE {{p}}items SET classes = 2 WHERE id = (SELECT MIN(id) FROM (SELECT id FROM items WHERE id < 30000 AND {}) t)",
        PICKS[0].2
    ));
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        // the picked rows: key -> (item id, column -> text)
        let mut rows: HashMap<&str, (u32, HashMap<&str, String>)> = HashMap::new();
        for (key, _, w) in PICKS {
            let id: u32 = c
                .query_first(format!(
                    "SELECT id FROM {p}items WHERE id < 30000 AND {w} ORDER BY id LIMIT 1"
                ))
                .await
                .unwrap()
                .unwrap_or_else(|| panic!("an item for {key} in the table"));
            let mut cols = HashMap::new();
            for col in COLS {
                let v: Option<String> = c
                    .query_first::<Option<String>, _>(format!(
                        "SELECT CAST(`{col}` AS CHAR) FROM {p}items WHERE id = {id}"
                    ))
                    .await
                    .unwrap()
                    .flatten();
                cols.insert(*col, v.unwrap_or_default());
            }
            rows.insert(*key, (id, cols));
        }
        let aug = rows["g"].0;
        let mut bot = st.new_character("itembot", "Itembot").await;
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = 'Itembot')"
        ))
        .await
        .unwrap();
        let mut script = String::from(
            "local function rec(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_command(e)\n  if e.command == 'g7cis' then\n",
        );
        for (key, slot, _) in PICKS {
            let id = rows[key].0;
            match *key {
                "s" => {
                    script += &format!(
                        "    e.self:AddItem({{item_id = {id}, slot_id = {slot}, charges = 5}})\n"
                    )
                }
                "a" => {
                    script += &format!(
                        "    e.self:AddItem({{item_id = {id}, slot_id = {slot}, augment_one = {aug}}})\n"
                    )
                }
                _ => {
                    script += &format!("    e.self:AddItem({{item_id = {id}, slot_id = {slot}}})\n")
                }
            }
        }
        // round 2: the getters of every kind of item, and the setters on the weapon
        script += "  elseif e.command == 'g7cig' then\n    local inv = e.self:GetInventory()\n";
        for (key, slot, _) in PICKS {
            script += &format!("    local {key} = inv:GetItem({slot})\n");
            for (name, call) in [
                ("id", ":GetID()"),
                ("iid", ":GetItemID()"),
                ("name", ":GetName()"),
                ("stack", ":IsStackable()"),
                ("c0", ":IsType(0)"),
                ("c1", ":IsType(1)"),
                ("weap", ":IsWeapon()"),
                ("ammo", ":IsAmmo()"),
                ("expend", ":IsExpendable()"),
                ("augm", ":IsAugmentable()"),
                ("isaug", ":IsAugmented()"),
                ("ity", ":GetItemType()"),
                ("aty", ":GetAugmentType()"),
                ("eq12", ":IsEquipable(1, 2)"),
                ("eq11", ":IsEquipable(1, 1)"),
                ("script", ":GetItemScriptID()"),
                ("evi", ":IsEvolving()"),
                ("evl", ":GetEvolveLevel()"),
                ("evm", ":GetMaxEvolveLvl()"),
                ("evlore", ":GetEvolveLoreID()"),
                ("total", ":GetTotalItemCount()"),
                ("tdc", ":GetTaskDeliveredCount()"),
                ("unscaled", ":GetUnscaledItem():ID()"),
                ("clone", ":Clone():GetID()"),
                ("price", ":GetPrice()"),
                ("chg", ":GetCharges()"),
                ("att", ":IsAttuned()"),
                ("nodrop", ":IsInstNoDrop()"),
                ("ecnt", ":GetEvolveAmount()"),
                ("eact", ":GetEvolveActivated()"),
                ("echar", ":GetEvolveCharacterID()"),
                ("eeq", ":GetEvolveEquipped()"),
                ("efin", ":GetEvolveFinalItemID()"),
                ("eitem", ":GetEvolveItemID()"),
                ("eprog", ":GetEvolveProgression()"),
                ("euid", ":GetEvolveUniqueID()"),
                ("serial", ":GetSerialNumber() >= 0"),
                ("cdata", ":GetCustomData('none')"),
                ("augevo", ":GetAugmentEvolveUniqueID(0)"),
                (
                    "link",
                    ":GetItemLink():sub(1, 1) == '\\18' and :GetItemLink():find(string.format('%05X', :GetID()), 1, true) ~= nil",
                ),
            ] {
                // a call on the instance; `link` names its own instance
                let expr = if name == "link" {
                    call.replace(":GetItemLink()", &format!("{key}:GetItemLink()"))
                        .replace(":GetID()", &format!("{key}:GetID()"))
                } else {
                    format!("{key}{call}")
                };
                script += &format!("    rec('{key}{name}', function() return {expr} end)\n");
            }
        }
        // the sockets of the augmentable item
        script += &format!(
            "    rec('aaug0', function() return a:GetAugmentItemID(0) end)\n    rec('aaug1', function() return a:GetAugmentItemID(1) end)\n    rec('aaugs', function() return a:GetAugment(0):GetID() end)\n    rec('aaugx', function() return a:GetAugment(1):GetID() end)\n    rec('aids', function() local t = a:GetAugmentIDs() return t[1] .. ',' .. t[2] end)\n    rec('acont', function() return tostring(a:ContainsAugmentByID({aug})) .. ',' .. tostring(a:ContainsAugmentByID(0)) .. ',' .. a:CountAugmentByID({aug}) end)\n    rec('ait', function() return a:GetItem(0):GetID() end)\n"
        );
        // local copies that change at once (the counters of the instance), and the inventory's setters
        script += "    rec('exp', function() local x = w:Clone() x:SetExp(7) x:AddExp(5) return x:GetExp() end)\n";
        script += "    rec('scale', function() local x = w:Clone() x:SetScale(1.5) return x:GetExp() end)\n";
        script += "    rec('ctl', function() local x = w:Clone() x:SetCharges(3) return x:GetCharges() end)\n";
        script += "    rec('rtdi', function() return w:RemoveTaskDeliveredItems() end)\n";
        script += "    rec('say', function() w:ItemSay('g7c-itemsay') return 'ok' end)\n";
        script += "    w:SetColor(0x00ff00aa)\n    w:SetAttuned(true)\n    w:SetPrice(1234)\n    w:SetCustomData('g7ckey', 42)\n    w:SetCustomData('g7cdel', 'x')\n    w:SetEvolveAmount(100)\n    w:AddEvolveAmount(23)\n    w:SetEvolveProgression(0.5)\n    s:SetCharges(9)\n    p:SetAttuned(true)\n    p:SetInstNoDrop(false)\n    w:SetScaling(false)\n    w:SetTimer('g7ctimer', 600000)\n    w:StopTimer('g7ctimer')\n    w:ClearTimers()\n";
        script += "    eq.set_data('g7c:done2', '1')\n";
        // round 3: the setters' results from the inventory
        script += "  elseif e.command == 'g7ciw' then\n    local w = e.self:GetInventory():GetItem(23)\n    local s = e.self:GetInventory():GetItem(24)\n    local p = e.self:GetInventory():GetItem(26)\n";
        for (name, expr) in [
            ("color", "w:GetColor()"),
            (
                "att",
                "tostring(w:IsAttuned()) .. tostring(w:IsInstNoDrop())",
            ),
            ("price", "w:GetPrice()"),
            ("cd", "w:GetCustomData('g7ckey')"),
            ("cdel", "w:GetCustomData('g7cdel')"),
            ("cds", "w:GetCustomDataString()"),
            ("eamt", "w:GetEvolveAmount()"),
            ("eprog", "w:GetEvolveProgression()"),
            ("scharges", "s:GetCharges()"),
            (
                "pnodrop",
                "tostring(p:IsAttuned()) .. tostring(p:IsInstNoDrop())",
            ),
        ] {
            script += &format!("    rec('w{name}', function() return {expr} end)\n");
        }
        // the delete comes after the reads: a setter changes the script's copy at once
        script += "    w:DeleteCustomData('g7cdel')\n    eq.set_data('g7c:done3', '1')\n";
        script += "  elseif e.command == 'g7cir' then\n    local w = e.self:GetInventory():GetItem(23)\n    rec('wcdel2', function() return w:GetCustomData('g7cdel') .. '|' .. w:GetCustomDataString() end)\n    eq.set_data('g7c:done4', '1')\n  end\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut bot, "Itembot").await;
        bot.say("#g7cis");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        bot.say("#g7cig");
        let (c2, have2) = poll(st.conn().await, &p, "done2").await;
        assert!(have2.contains_key("done2"), "round 2 never answered");
        bot.say("#g7ciw");
        let (c3, have3) = poll(c2, &p, "done3").await;
        assert!(have3.contains_key("done3"), "round 3 never answered");
        bot.say("#g7cir");
        let (_c4, have4) = poll(c3, &p, "done4").await;
        assert!(have4.contains_key("done4"), "round 4 never answered");

        let mut bad = Vec::new();
        let t = |b: bool| if b { "true" } else { "false" };
        let a = |k: &str| have2.get(&format!("n{k}")).cloned().unwrap_or_default();
        for (key, _, _) in PICKS {
            let (id, cols) = &rows[key];
            let n = |c: &str| cols[c].parse::<i64>().unwrap_or(0);
            let (class, ity) = (n("itemclass"), n("itemtype"));
            let augm = (1..=6).any(|k| n(&format!("augslot{k}type")) != 0);
            let eq12 = n("slots") > 0 && n("classes") & 2 != 0 && n("races") & 1 != 0;
            let eq11 = n("slots") > 0 && n("classes") & 1 != 0 && n("races") & 1 != 0;
            let checks: Vec<(&str, String)> = vec![
                ("id", id.to_string()),
                ("iid", id.to_string()),
                ("name", cols["name"].clone()),
                ("stack", t(n("stackable") != 0).into()),
                ("c0", t(class == 0).into()),
                ("c1", t(class == 1).into()),
                (
                    "weap",
                    t(class == 0
                        && ((ity == 27 && n("damage") != 0)
                            || (n("damage") != 0 && n("delay") != 0)))
                    .into(),
                ),
                ("isaug", t(*key == "a").into()),
                ("ammo", t(matches!(ity, 7 | 19 | 27)).into()),
                ("expend", t(n("clicktype") == 3 || ity == 21).into()),
                ("augm", t(augm).into()),
                ("ity", ity.to_string()),
                ("aty", cols["augtype"].clone()),
                ("eq12", t(eq12).into()),
                ("eq11", t(eq11).into()),
                ("script", cols["scriptfileid"].clone()),
                ("evi", t(n("evoitem") != 0).into()),
                ("evl", cols["evolvinglevel"].clone()),
                ("evm", cols["evomax"].clone()),
                ("evlore", cols["evoid"].clone()),
                ("unscaled", id.to_string()),
                ("clone", id.to_string()),
                ("price", "0".into()),
                ("tdc", "0".into()),
                ("ecnt", "0".into()),
                ("eact", "false".into()),
                ("echar", "0".into()),
                ("eeq", "false".into()),
                ("efin", "0".into()),
                ("eitem", "0".into()),
                ("euid", "0".into()),
                ("serial", "true".into()),
                ("cdata", "".into()),
                ("augevo", "0".into()),
                ("link", "true".into()),
                ("total", "1".into()),
            ];
            for (name, want) in checks {
                let got = a(&format!("{key}{name}"));
                // an empty custom value reads as nothing
                if got != want {
                    bad.push(format!(
                        "item {id} ({key}) {name}: want {want:?} got {got:?}"
                    ));
                }
            }
            // the weapon is attuned only after round 2, the potion starts not attuned
            if *key != "w" && *key != "p" && a(&format!("{key}att")) != "false" {
                bad.push(format!(
                    "item {id} ({key}) IsAttuned: {:?}",
                    a(&format!("{key}att"))
                ));
            }
        }
        // the stack keeps the charges it got
        if a("schg") != "5" {
            bad.push(format!("stack GetCharges: {:?}", a("schg")));
        }
        // the socketed augment
        for (k, want) in [
            ("aaug0", aug.to_string()),
            ("aaug1", "0".to_string()),
            ("aaugs", aug.to_string()),
            ("aaugx", "0".to_string()),
            ("aids", format!("{aug},0")),
            ("acont", "true,false,1".to_string()),
            ("ait", aug.to_string()),
        ] {
            if a(k) != want {
                bad.push(format!("augment {k}: want {want:?} got {:?}", a(k)));
            }
        }
        for (k, want) in [
            ("exp", "12"),
            ("scale", "15000"),
            ("ctl", "3"),
            ("say", "ok"),
            ("rtdi", "1"),
        ] {
            if a(k) != want {
                bad.push(format!("local copy {k}: want {want:?} got {:?}", a(k)));
            }
        }
        // the setters, read back from the inventory
        let w = |k: &str| have3.get(&format!("nw{k}")).cloned().unwrap_or_default();
        for (k, want) in [
            ("color", "16711850"),
            ("att", "truetrue"),
            ("price", "1234"),
            ("cd", "42"),
            ("cdel", "x"),
            ("eamt", "123"),
            ("eprog", "0.5"),
            ("scharges", "9"),
            ("pnodrop", "falsefalse"),
        ] {
            if w(k) != want {
                bad.push(format!("setter {k}: want {want:?} got {:?}", w(k)));
            }
        }
        let cds = w("cds");
        // ItemInstance::GetCustomDataString: "key^value^" and a "^" before every entry after the first
        if cds != "g7cdel^x^^g7ckey^42^" {
            bad.push(format!("GetCustomDataString: {cds:?}"));
        }
        // DeleteCustomData of round 3 is seen in round 4
        let gone = have4.get("nwcdel2").cloned().unwrap_or_default();
        if gone != "|g7ckey^42^" {
            bad.push(format!("DeleteCustomData: {gone:?}"));
        }
        // ItemSay: the item speaks in /say with its own name
        let say = bot.with_model(|m| m.chat.iter().any(|x| x.text == "g7c-itemsay"));
        if !say {
            bad.push("ItemSay: the client got no line 'g7c-itemsay'".to_string());
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}

/// Reads the script's buckets until `want` is among them.
async fn poll(
    mut c: mysql_async::Conn,
    p: &str,
    want: &str,
) -> (mysql_async::Conn, HashMap<String, String>) {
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
        if have.contains_key(want) {
            break;
        }
        eq_bot::time::sleep(Duration::from_millis(300)).await;
    }
    (c, have)
}
