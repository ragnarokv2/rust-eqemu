//! The Lua calls that name bots, with `Bots:Enabled` false and no bot in `bot_data` (docs/replacement-plan.md
//! S1): the C++ answers a null object, an empty list or table, the "no row" value of `BotDatabase`, and the
//! `Client` limits from the rules and the character's data buckets. A global player script calls each inside
//! `pcall` and leaves the answer in a data bucket. Skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (expression, expected text); `e.self` is the player, whose account is no GM.
const CASES: &[(&str, &str)] = &[
    ("eq.get_bot_class_by_id(1)", "0"),
    ("eq.get_bot_gender_by_id(1)", "2"),
    ("eq.get_bot_level_by_id(1)", "0"),
    ("eq.get_bot_race_by_id(1)", "0"),
    ("eq.get_bot_name_by_id(1)", ""),
    ("#eq.get_bot_ids_by_character_id(1)", "0"),
    ("#eq.get_bot_ids_by_character_id(1, 3)", "0"),
    ("eq.get_entity_list():GetBotByID(1).null", "true"),
    ("eq.get_entity_list():GetBotByName(\"x\").null", "true"),
    ("#eq.get_entity_list():GetBotList().entries", "0"),
    (
        "#eq.get_entity_list():GetBotListByCharacterID(1).entries",
        "0",
    ),
    (
        "#eq.get_entity_list():GetBotListByCharacterID(1, 2).entries",
        "0",
    ),
    (
        "#eq.get_entity_list():GetBotListByClientName(\"x\").entries",
        "0",
    ),
    (
        "#eq.get_entity_list():GetBotListByClientName(\"x\", 2).entries",
        "0",
    ),
    (
        "eq.get_entity_list():GetBotOwnerByBotEntityID(1).null",
        "true",
    ),
    ("eq.get_entity_list():GetBotOwnerByBotID(1).null", "true"),
    ("eq.get_entity_list():GetRandomBot().null", "true"),
    (
        "eq.get_entity_list():GetRandomBot(0, 0, 0, 50).null",
        "true",
    ),
    (
        "eq.get_entity_list():SignalAllBotsByOwnerCharacterID(1, 2)",
        "nil",
    ),
    (
        "eq.get_entity_list():SignalAllBotsByOwnerName(\"x\", 2)",
        "nil",
    ),
    ("eq.get_entity_list():SignalBotByBotID(1, 2)", "nil"),
    ("eq.get_entity_list():SignalBotByBotName(\"x\", 2)", "nil"),
    ("e.self:CastToBot().null", "true"),
    ("e.self:CastToMerc().null", "true"),
    ("e.self:CampAllBots()", "nil"),
    ("e.self:CampAllBots(2)", "nil"),
    // Bots:CreationLimit 150, BotCharacterLevel 0, SpawnLimit 71; a class with no bucket has no limit (-1)
    ("e.self:GetBotCreationLimit()", "150"),
    ("e.self:GetBotRequiredLevel()", "0"),
    ("e.self:GetBotSpawnLimit()", "71"),
    ("e.self:GetBotCreationLimit(2)", "4294967295"),
    ("e.self:GetBotRequiredLevel(2)", "-1"),
    ("e.self:GetBotSpawnLimit(2)", "-1"),
    // the setters write the buckets the getters read
    ("e.self:SetBotCreationLimit(7)", "nil"),
    ("e.self:GetBotCreationLimit()", "7"),
    ("e.self:SetBotRequiredLevel(9, 11)", "nil"),
    ("e.self:GetBotRequiredLevel(11)", "9"),
    ("e.self:GetBotRequiredLevel()", "0"),
    ("e.self:SetBotSpawnLimit(5, 5)", "nil"),
    ("e.self:GetBotSpawnLimit(5)", "5"),
    ("e.self:GetBucket(\"bot_spawn_limit_shadow knight\")", "5"),
    ("e.self:GetBucket(\"bot_creation_limit\")", "7"),
    ("Event.bot_create", "113"),
    ("Event.equip_item_bot", "116"),
    ("Event.unequip_item_bot", "117"),
];

#[test]
fn lua_bot_calls_with_bots_off() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut script = String::from(
            "local function r(i, f)\n  local ok, v = pcall(f)\n  eq.set_data(\"bo:q\" .. i, ok and tostring(v) or (\"ERR \" .. tostring(v)))\nend\nfunction event_connect(e)\n",
        );
        for (i, (e, _)) in CASES.iter().enumerate() {
            script += &format!("  r({i}, function() return {e} end)\n");
        }
        script += "  eq.set_data(\"bo:done\", \"1\")\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("botoffbot", "Botoffbot").await;
        st.enter(&mut bot, "Botoffbot").await;
        let mut have: HashMap<String, String> = HashMap::new();
        for _ in 0..100 {
            let rows: Vec<(String, String)> = c
                .query(format!(
                    "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%bo:%'"
                ))
                .await
                .unwrap();
            have = rows
                .into_iter()
                .map(|(k, v)| (k.rsplit("bo:").next().unwrap().to_string(), v))
                .collect();
            if have.contains_key("done") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done"), "the script never finished");
        let bad: Vec<String> = CASES
            .iter()
            .enumerate()
            .filter_map(|(i, (e, want))| {
                let got = have.get(&format!("q{i}")).cloned().unwrap_or_default();
                (got != *want).then(|| format!("{e}: want {want:?} got {got:?}"))
            })
            .collect();
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
