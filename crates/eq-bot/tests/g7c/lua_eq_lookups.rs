//! `eq.*` lookups and predicates that need no zone state (gate G7): the names of the C++ tables
//! (`GetClassIDName`, `GetRaceIDName`, `GetDeityName`, ...), the class, race and deity bit masks, the expansion
//! predicates against the rule `Expansion:CurrentExpansion`, and the lookups of rows (items, spells, NPC types,
//! characters). A global player script calls each inside `pcall` and leaves the answer in a data bucket;
//! the scenario compares it with what the C++ gives. Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// The expansions in `EQ::expansions` order (their number is the position): `eq.is_current_expansion_x` and
/// `eq.is_x_enabled`. The zone runs with the rule `Expansion:CurrentExpansion` at `CURRENT`, so the first holds
/// for one expansion and the second for every expansion up to it.
const EXPANSIONS: &[(&str, &str)] = &[
    ("eq.is_current_expansion_classic", "eq.is_classic_enabled"),
    (
        "eq.is_current_expansion_the_ruins_of_kunark",
        "eq.is_the_ruins_of_kunark_enabled",
    ),
    (
        "eq.is_current_expansion_the_scars_of_velious",
        "eq.is_the_scars_of_velious_enabled",
    ),
    (
        "eq.is_current_expansion_the_shadows_of_luclin",
        "eq.is_the_shadows_of_luclin_enabled",
    ),
    (
        "eq.is_current_expansion_the_planes_of_power",
        "eq.is_the_planes_of_power_enabled",
    ),
    (
        "eq.is_current_expansion_the_legacy_of_ykesha",
        "eq.is_the_legacy_of_ykesha_enabled",
    ),
    (
        "eq.is_current_expansion_lost_dungeons_of_norrath",
        "eq.is_lost_dungeons_of_norrath_enabled",
    ),
    (
        "eq.is_current_expansion_gates_of_discord",
        "eq.is_gates_of_discord_enabled",
    ),
    (
        "eq.is_current_expansion_omens_of_war",
        "eq.is_omens_of_war_enabled",
    ),
    (
        "eq.is_current_expansion_dragons_of_norrath",
        "eq.is_dragons_of_norrath_enabled",
    ),
    (
        "eq.is_current_expansion_depths_of_darkhollow",
        "eq.is_depths_of_darkhollow_enabled",
    ),
    (
        "eq.is_current_expansion_prophecy_of_ro",
        "eq.is_prophecy_of_ro_enabled",
    ),
    (
        "eq.is_current_expansion_the_serpents_spine",
        "eq.is_the_serpents_spine_enabled",
    ),
    (
        "eq.is_current_expansion_the_buried_sea",
        "eq.is_the_buried_sea_enabled",
    ),
    (
        "eq.is_current_expansion_secrets_of_faydwer",
        "eq.is_secrets_of_faydwer_enabled",
    ),
    (
        "eq.is_current_expansion_seeds_of_destruction",
        "eq.is_seeds_of_destruction_enabled",
    ),
    (
        "eq.is_current_expansion_underfoot",
        "eq.is_underfoot_enabled",
    ),
    (
        "eq.is_current_expansion_house_of_thule",
        "eq.is_house_of_thule_enabled",
    ),
    (
        "eq.is_current_expansion_veil_of_alaris",
        "eq.is_veil_of_alaris_enabled",
    ),
    (
        "eq.is_current_expansion_rain_of_fear",
        "eq.is_rain_of_fear_enabled",
    ),
    (
        "eq.is_current_expansion_call_of_the_forsaken",
        "eq.is_call_of_the_forsaken_enabled",
    ),
    (
        "eq.is_current_expansion_the_darkened_sea",
        "eq.is_the_darkened_sea_enabled",
    ),
    (
        "eq.is_current_expansion_the_broken_mirror",
        "eq.is_the_broken_mirror_enabled",
    ),
    (
        "eq.is_current_expansion_empires_of_kunark",
        "eq.is_empires_of_kunark_enabled",
    ),
    (
        "eq.is_current_expansion_ring_of_scale",
        "eq.is_ring_of_scale_enabled",
    ),
    (
        "eq.is_current_expansion_the_burning_lands",
        "eq.is_the_burning_lands_enabled",
    ),
    (
        "eq.is_current_expansion_torment_of_velious",
        "eq.is_torment_of_velious_enabled",
    ),
];
const CURRENT: usize = 4;

/// (expression, expected text) of the answers that do not depend on the database
const FIXED: &[(&str, &str)] = &[
    ("eq.get_class_name(1)", "Warrior"),
    ("eq.get_class_name(2)", "Cleric"),
    ("eq.get_class_name(3)", "Paladin"),
    ("eq.get_class_name(4)", "Ranger"),
    ("eq.get_class_name(5)", "Shadowknight"),
    ("eq.get_class_name(6)", "Druid"),
    ("eq.get_class_name(7)", "Monk"),
    ("eq.get_class_name(8)", "Bard"),
    ("eq.get_class_name(9)", "Rogue"),
    ("eq.get_class_name(10)", "Shaman"),
    ("eq.get_class_name(11)", "Necromancer"),
    ("eq.get_class_name(12)", "Wizard"),
    ("eq.get_class_name(13)", "Magician"),
    ("eq.get_class_name(14)", "Enchanter"),
    ("eq.get_class_name(15)", "Beastlord"),
    ("eq.get_class_name(16)", "Berserker"),
    ("eq.get_class_bitmask(1)", "1"),
    ("eq.get_class_bitmask(8)", "128"),
    ("eq.get_class_bitmask(16)", "32768"),
    ("eq.get_class_bitmask(17)", "0"),
    ("eq.get_race_name(1)", "Human"),
    ("eq.get_race_name(2)", "Barbarian"),
    ("eq.get_race_name(3)", "Erudite"),
    ("eq.get_race_name(4)", "Wood Elf"),
    ("eq.get_race_name(5)", "High Elf"),
    ("eq.get_race_name(6)", "Dark Elf"),
    ("eq.get_race_name(7)", "Half Elf"),
    ("eq.get_race_name(8)", "Dwarf"),
    ("eq.get_race_name(9)", "Troll"),
    ("eq.get_race_name(10)", "Ogre"),
    ("eq.get_race_name(11)", "Halfling"),
    ("eq.get_race_name(12)", "Gnome"),
    ("eq.get_race_name(128)", "Iksar"),
    ("eq.get_race_name(130)", "Vah Shir"),
    ("eq.get_race_name(330)", "Froglok"),
    ("eq.get_race_name(522)", "Drakkin"),
    ("eq.get_race_bitmask(1)", "1"),
    ("eq.get_race_bitmask(8)", "128"),
    ("eq.get_race_bitmask(128)", "4096"),
    ("eq.get_race_bitmask(130)", "8192"),
    ("eq.get_race_bitmask(330)", "16384"),
    ("eq.get_race_bitmask(522)", "32768"),
    ("eq.get_gender_name(0)", "Male"),
    ("eq.get_gender_name(1)", "Female"),
    ("eq.get_gender_name(2)", "Neuter"),
    ("eq.get_deity_name(201)", "Bertoxxulous"),
    ("eq.get_deity_name(202)", "Brell Serilis"),
    ("eq.get_deity_name(203)", "Cazic-Thule"),
    ("eq.get_deity_name(204)", "Erollisi Marr"),
    ("eq.get_deity_name(207)", "Karana"),
    ("eq.get_deity_name(214)", "The Tribunal"),
    ("eq.get_deity_name(216)", "Veeshan"),
    ("eq.get_deity_name(396)", "Agnostic"),
    ("eq.get_deity_bitmask(201)", "2"),
    ("eq.get_deity_bitmask(207)", "128"),
    ("eq.get_deity_bitmask(216)", "65536"),
    ("eq.get_deity_bitmask(396)", "1"),
    ("eq.get_deity_bitmask(5)", "4294967295"),
    ("eq.get_skill_name(0)", "1H Blunt"),
    ("eq.get_skill_name(7)", "Archery"),
    ("eq.get_skill_name(8)", "Backstab"),
    ("eq.get_skill_name(41)", "Singing"),
    ("eq.get_skill_name(77)", "2H Piercing"),
    ("eq.get_body_type_name(1)", "Humanoid"),
    ("eq.get_body_type_name(3)", "Undead"),
    ("eq.get_body_type_name(21)", "Animal"),
    ("eq.get_body_type_name(26)", "Dragon"),
    ("eq.get_language_name(0)", "Common Tongue"),
    ("eq.get_language_name(1)", "Barbarian"),
    ("eq.get_language_name(3)", "Elvish"),
    ("eq.get_language_name(10)", "Thieves Cant"),
    ("eq.get_inventory_slot_name(0)", "Charm"),
    ("eq.get_inventory_slot_name(2)", "Head"),
    ("eq.get_inventory_slot_name(13)", "Primary"),
    ("eq.get_inventory_slot_name(14)", "Secondary"),
    ("eq.get_inventory_slot_name(22)", "Ammo"),
    ("eq.get_inventory_slot_name(33)", "Cursor"),
    ("eq.commify(1234567)", "1,234,567"),
    ("eq.commify(999)", "999"),
    ("eq.check_name_filter(\"Xqzvbnm\")", "true"),
    ("eq.check_name_filter(\"Ab\")", "false"),
    ("eq.is_raining()", "false"),
    ("eq.is_snowing()", "false"),
    ("eq.is_npc_spawned({1, 2, 3})", "false"),
    ("eq.get_group_id_by_char_id(1)", "0"),
    ("eq.get_raid_id_by_char_id(1)", "0"),
    ("eq.get_guild_id_by_char_id(1)", "0"),
    ("eq.get_player_corpse_count(1)", "0"),
    ("eq.get_player_buried_corpse_count(1)", "0"),
    ("eq.get_exp_modifier_by_char_id(1, 1)", "1"),
    ("eq.get_aa_exp_modifier_by_char_id(1, 1)", "1"),
];

#[test]
fn group7c_eq_lookups_and_predicates() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks = vec![
        format!(
            "REPLACE INTO {{p}}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Expansion:CurrentExpansion', '{CURRENT}')"
        ),
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string(),
        "UPDATE {p}items SET name = 'G7c Ration', lore = 'G7c lore', comment = 'G7c comment' WHERE id = 1425"
            .to_string(),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 200".to_string(),
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype) VALUES (1900021, 'Test_Npc', 5, 1, 1, 10, 0, 1)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        // the spell row (any spell: the answers are read back from the row)
        let sp: Vec<Option<i64>> = c
            .query_first(format!(
                "SELECT classes1, classes2, classes3, classes4, classes5, classes6, classes7, classes8, \
                 classes9, classes10, classes11, classes12, classes13, classes14, classes15, classes16, \
                 targettype, resisttype FROM {p}spells_new WHERE id = 200"
            ))
            .await
            .unwrap()
            .map(|r: mysql_async::Row| (0..r.len()).map(|i| r.get(i)).collect())
            .expect("spell 200 in the scratch table");
        let sp_name: String = c
            .query_first(format!("SELECT name FROM {p}spells_new WHERE id = 200"))
            .await
            .unwrap()
            .unwrap();
        let mut cases: Vec<(String, String)> = FIXED
            .iter()
            .map(|(e, w)| (e.to_string(), w.to_string()))
            .collect();
        let mut add = |e: String, w: String| cases.push((e, w));
        add("eq.get_item_name(1425)".into(), "G7c Ration".into());
        add("eq.get_item_lore(1425)".into(), "G7c lore".into());
        add("eq.get_item_comment(1425)".into(), "G7c comment".into());
        add(
            "eq.get_item_name(2000000000)".into(),
            "INVALID ITEM ID IN GETITEMNAME".into(),
        );
        add("eq.get_spell_name(200)".into(), sp_name);
        add(
            "eq.get_spell_name(2000000000)".into(),
            "INVALID SPELL ID IN GETSPELLNAME".into(),
        );
        for class in 1..=16usize {
            add(
                format!("eq.get_spell_level(200, {class})"),
                sp[class - 1].unwrap().to_string(),
            );
        }
        let min = sp[..16].iter().map(|v| v.unwrap()).min().unwrap();
        add("eq.get_spell_minimum_level(200)".into(), min.to_string());
        add(
            "eq.get_spell_target_type(200)".into(),
            sp[16].unwrap().to_string(),
        );
        add(
            "eq.get_spell_resist_type(200)".into(),
            sp[17].unwrap().to_string(),
        );
        add("eq.get_npc_name_by_id(1900021)".into(), "Test_Npc".into());
        add(
            "eq.get_clean_npc_name_by_id(1900021)".into(),
            "Test Npc".into(),
        );
        let mut bot = st.new_character("lookbot", "Lookbot").await;
        let cid: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}character_data WHERE name = 'Lookbot'"
            ))
            .await
            .unwrap()
            .unwrap();
        add(
            "eq.get_char_id_by_name(\"Lookbot\")".to_string(),
            cid.to_string(),
        );
        add(format!("eq.get_char_name_by_id({cid})"), "Lookbot".into());
        for (i, (current, enabled)) in EXPANSIONS.iter().enumerate() {
            add(format!("{current}()"), (i == CURRENT).to_string());
            add(format!("{enabled}()"), (i <= CURRENT).to_string());
        }

        let mut script = String::from(
            "local function r(i, f)\n  local ok, v = pcall(f)\n  eq.set_data(\"g7c:q\" .. i, ok and tostring(v) or (\"ERR \" .. tostring(v)))\nend\nfunction event_connect(e)\n",
        );
        for (i, (e, _)) in cases.iter().enumerate() {
            script += &format!("  r({i}, function() return {e} end)\n");
        }
        script += "  eq.set_data(\"g7c:done\", \"1\")\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut bot, "Lookbot").await;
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
        for (i, (e, want)) in cases.iter().enumerate() {
            let got = have.get(&format!("q{i}")).cloned().unwrap_or_default();
            if &got != want {
                bad.push(format!("{e}: want {want:?} got {got:?}"));
            }
        }
        assert!(
            bad.is_empty(),
            "{} wrong: {:#?}",
            bad.len(),
            &bad[..bad.len().min(40)]
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
