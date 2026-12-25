//! The `Item` getters of lua_item.cpp (gate G7): the scenario puts four items of the `items` table in the
//! character's general slots (a stat piece, a weapon, a bag and an item with effects: the first rows of the
//! real table that have those fields), a player script reads every getter of `Lua_Item` on each
//! (`inv:GetItem(slot):GetItem():Name()`) and the scenario compares the answers with the item's row. Runs a
//! real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// The getters, as `:Name` (the call on a `Lua_Item`).
const GETTERS: &[&str] = &[
    ":AAgi",
    ":AC",
    ":ACha",
    ":ADex",
    ":AInt",
    ":ASta",
    ":AStr",
    ":AWis",
    ":Accuracy",
    ":ArtifactFlag",
    ":Attack",
    ":Attuneable",
    ":AugDistiller",
    ":AugRestrict",
    ":AugSlotType",
    ":AugSlotUnk2",
    ":AugSlotVisible",
    ":AugType",
    ":Avoidance",
    ":BackstabDmg",
    ":BagSize",
    ":BagSlots",
    ":BagType",
    ":BagWR",
    ":BaneDmgAmt",
    ":BaneDmgBody",
    ":BaneDmgRace",
    ":BaneDmgRaceAmt",
    ":BardType",
    ":BardValue",
    ":Bard_Effect",
    ":Bard_Level",
    ":Bard_Level2",
    ":Bard_Type",
    ":BenefitFlag",
    ":Book",
    ":BookType",
    ":CR",
    ":CastTime",
    ":CastTime_",
    ":CharmFile",
    ":CharmFileID",
    ":Clairvoyance",
    ":Classes",
    ":ClickName",
    ":Click_Effect",
    ":Click_Level",
    ":Click_Level2",
    ":Click_Type",
    ":Color",
    ":CombatEffects",
    ":Comment",
    ":DR",
    ":DSMitigation",
    ":Damage",
    ":DamageShield",
    ":Deity",
    ":Delay",
    ":DotShielding",
    ":ElemDmgAmt",
    ":ElemDmgType",
    ":EliteMaterial",
    ":Endur",
    ":EnduranceRegen",
    ":ExpendableArrow",
    ":ExtraDmgAmt",
    ":ExtraDmgSkill",
    ":FR",
    ":FVNoDrop",
    ":FactionAmt1",
    ":FactionAmt2",
    ":FactionAmt3",
    ":FactionAmt4",
    ":FactionMod1",
    ":FactionMod2",
    ":FactionMod3",
    ":FactionMod4",
    ":Favor",
    ":Filename",
    ":FocusName",
    ":Focus_Effect",
    ":Focus_Level",
    ":Focus_Level2",
    ":Focus_Type",
    ":Fulfilment",
    ":GuildFavor",
    ":HP",
    ":Haste",
    ":HealAmt",
    ":HeroicAgi",
    ":HeroicCR",
    ":HeroicCha",
    ":HeroicDR",
    ":HeroicDex",
    ":HeroicFR",
    ":HeroicInt",
    ":HeroicMR",
    ":HeroicPR",
    ":HeroicSVCorrup",
    ":HeroicSta",
    ":HeroicStr",
    ":HeroicWis",
    ":ID",
    ":IDFile",
    ":Icon",
    ":ItemClass",
    ":ItemType",
    ":LDoNPrice",
    ":LDoNSellBackRate",
    ":LDoNSold",
    ":LDoNTheme",
    ":Light",
    ":Lore",
    ":LoreFlag",
    ":LoreGroup",
    ":MR",
    ":Magic",
    ":Mana",
    ":ManaRegen",
    ":Material",
    ":MaxCharges",
    ":MinStatus",
    ":Name",
    ":NoDrop",
    ":NoPet",
    ":NoRent",
    ":NoTransfer",
    ":PR",
    ":PendingLoreFlag",
    ":PointType",
    ":PotionBelt",
    ":PotionBeltSlots",
    ":Price",
    ":ProcName",
    ":ProcRate",
    ":Proc_Effect",
    ":Proc_Level",
    ":Proc_Level2",
    ":Proc_Type",
    ":Purity",
    ":QuestItemFlag",
    ":Races",
    ":Range",
    ":RecLevel",
    ":RecSkill",
    ":RecastDelay",
    ":RecastType",
    ":Regen",
    ":ReqLevel",
    ":SVCorruption",
    ":ScriptFileID",
    ":ScrollName",
    ":Scroll_Effect",
    ":Scroll_Level",
    ":Scroll_Level2",
    ":Scroll_Type",
    ":SellRate",
    ":Shielding",
    ":Size",
    ":SkillModType",
    ":SkillModValue",
    ":Slots",
    ":SpellDmg",
    ":SpellShield",
    ":StackSize",
    ":Stackable",
    ":StrikeThrough",
    ":StunResist",
    ":SummonedFlag",
    ":Tradeskills",
    ":Weight",
    ":WornName",
    ":Worn_Effect",
    ":Worn_Level",
    ":Worn_Level2",
    ":Worn_Type",
];

/// Rows that pick the four items: (predicate on `items`)
const PICKS: &[&str] = &[
    "id < 30000 AND ac > 0 AND hp > 0 AND mana > 0 AND astr > 0 AND aagi > 0 AND awis > 0 AND heroic_str > 0 AND reqlevel > 0 AND classes > 0 AND slots > 0 AND weight > 0 AND price > 0 AND cr > 0",
    "damage > 0 AND delay > 0 AND proceffect > 0 AND procrate > 0",
    "bagslots > 0 AND bagsize > 0 AND bagwr > 0",
    "clickeffect > 0 AND clicklevel > 0 AND clicktype > 0",
    "worneffect > 0 AND wornlevel > 0 AND worntype > 0",
    "focuseffect > 0 AND focuslevel > 0 AND focustype > 0",
    "scrolleffect > 0 AND scrolllevel > 0",
    "bardeffect > 0 AND bardtype > 0",
];

/// Names whose column is not their name without underscores, lower case
fn column(columns: &[String], name: &str) -> Option<String> {
    let norm = |s: &str| s.replace('_', "").to_lowercase();
    // `CastTime_` is the column `casttime_`, `CastTime` is `casttime`
    if name.ends_with('_') {
        return columns.iter().find(|c| **c == name.to_lowercase()).cloned();
    }
    let want = match name {
        "Range" => "range_".to_string(),
        n => norm(n),
    };
    columns
        .iter()
        .find(|c| **c == name.to_lowercase())
        .or_else(|| columns.iter().find(|c| norm(c) == want))
        .cloned()
}

#[test]
fn group7c_item_getters() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks: Vec<String> = PICKS
        .iter()
        .map(|w| {
            format!(
                "INSERT IGNORE INTO {{p}}items SELECT * FROM items WHERE id = (SELECT MIN(id) FROM (SELECT id FROM items WHERE {w}) t)"
            )
        })
        .collect();
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut ids = Vec::new();
        for w in PICKS {
            let id: Option<u32> = c
                .query_first(format!("SELECT MIN(id) FROM {p}items WHERE {w}"))
                .await
                .unwrap()
                .flatten();
            // a pick the table has no row for is left out
            ids.extend(id);
        }
        assert!(
            ids.len() >= 3,
            "the table has too few of the picked items: {ids:?}"
        );
        let columns: Vec<String> = c
            .query(format!("SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = '{p}items'"))
            .await
            .unwrap();
        let columns: Vec<String> = columns.into_iter().map(|c| c.to_lowercase()).collect();
        let mut bot = st.new_character("itembot", "Itembot").await;
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = 'Itembot')"
        ))
        .await
        .unwrap();
        let mut script = String::from(
            "local function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:i' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_command(e)\n  if e.command == 'g7cis' then\n",
        );
        for (k, id) in ids.iter().enumerate() {
            script += &format!(
                "    e.self:AddItem({{item_id = {id}, slot_id = {}}})\n",
                23 + k
            );
        }
        script += "  elseif e.command == 'g7cig' then\n";
        for k in 0..ids.len() {
            script += &format!(
                "    local it{k} = e.self:GetInventory():GetItem({}):GetItem()\n",
                23 + k
            );
            for (i, n) in GETTERS.iter().enumerate() {
                let m = &n[1..];
                // the augment slot getters take the slot, counted from 0 (`item->AugSlotType[slot_num]`)
                let call = if m.starts_with("AugSlot") {
                    (0..6)
                        .map(|s| format!("it{k}:{m}({s})"))
                        .collect::<Vec<_>>()
                        .join(" .. ',' .. ")
                } else {
                    format!("it{k}:{m}()")
                };
                script += &format!("    g('{k}_{i}', function() return {call} end)\n");
            }
        }
        script += "    eq.set_data('g7c:done', '1')\n  end\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut bot, "Itembot").await;
        bot.say("#g7cis");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        bot.say("#g7cig");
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
        assert!(have.contains_key("done"), "the script never finished");
        let mut bad = Vec::new();
        for (k, id) in ids.iter().enumerate() {
            for (i, n) in GETTERS.iter().enumerate() {
                let m = &n[1..];
                let got = have.get(&format!("i{k}_{i}")).cloned().unwrap_or_default();
                let cols: Vec<Option<String>> = if let Some(tail) = m.strip_prefix("AugSlot") {
                    (1..=6)
                        .map(|s| {
                            Some(match tail {
                                "Type" => format!("augslot{s}type"),
                                "Visible" => format!("augslot{s}visible"),
                                _ => format!("augslot{s}unk2"),
                            })
                        })
                        .collect()
                } else {
                    vec![column(&columns, m)]
                };
                let mut want = Vec::new();
                for col in &cols {
                    let Some(col) = col else {
                        want.push("<no column>".to_string());
                        continue;
                    };
                    let v: Option<Option<String>> = c
                        .query_first(format!(
                            "SELECT CAST(`{col}` AS CHAR) FROM {p}items WHERE id = {id}"
                        ))
                        .await
                        .unwrap();
                    want.push(v.flatten().unwrap_or_default());
                }
                let mut want = want.join(",");
                // `Fulfilment` has no column (0); `LoreFlag` is set when the item has a lore group
                if m == "Fulfilment" {
                    want = "0".into();
                }
                if m == "LoreFlag" {
                    let g: Option<i64> = c
                        .query_first(format!("SELECT loregroup FROM {p}items WHERE id = {id}"))
                        .await
                        .unwrap();
                    want = (g.unwrap_or(0) != 0).to_string();
                }
                // bool getters answer true/false for a 0/1 column, a float may print without its zeros
                let norm = |s: &str| -> String {
                    let s = match s {
                        "true" => "1",
                        "false" => "0",
                        s => s,
                    };
                    match s.parse::<f64>() {
                        // the C++ field is unsigned: a column of -1 reads 4294967295
                        Ok(f) if f < 0.0 && m == "SkillModType" => {
                            format!("{:.3}", f + 4294967296.0)
                        }
                        Ok(f) => format!("{f:.3}"),
                        Err(_) => s.to_string(),
                    }
                };
                let same = |a: &str, b: &str| {
                    a.split(',').map(norm).collect::<Vec<_>>()
                        == b.split(',').map(norm).collect::<Vec<_>>()
                };
                if !same(&got, &want) {
                    bad.push(format!("item {id} {m}: want {want:?} got {got:?}"));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} wrong: {:#?}",
            bad.len(),
            &bad[..bad.len().min(120)]
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
