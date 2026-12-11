//! B8 of docs/bots-mercs-plan.md: a bot script (`global/global_bot.lua`, `QuestParserCollection::GetQIByBotQuest`)
//! hears EVENT_SPAWN (`EntityList::AddBot`, zone/bot.cpp:7554) and EVENT_SAY (client.cpp:1628, `EventBotMercNPC`),
//! and answers its owner with `Bot:OwnerMessage`. In this crate "bot" is the test client: the EQEmu bot is Botone.
//! Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;

const SCRIPT: &str = r#"
function event_spawn(e)
  e.self:OwnerMessage("script saw spawn")
end
function event_say(e)
  e.self:OwnerMessage("script heard " .. e.message)
end
"#;

#[test]
fn a_bot_script_hears_the_spawn_and_a_say() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with_quests(
        tweaks,
        &[("global/global_bot.lua", SCRIPT.to_string())],
        |st| async move {
            let mut owner = st.new_character("scriptowner", "Scriptowner").await;
            st.enter(&mut owner, "Scriptowner").await;
            let wait = |needle: &'static str| {
                let owner = &owner;
                async move {
                    owner
                        .wait_until(
                            |m| m.texts.iter().any(|t| t.contains(needle)),
                            Duration::from_secs(10),
                        )
                        .await
                        .unwrap_or_else(|_| {
                            panic!(
                                "never heard {needle:?}: {:?}",
                                owner.with_model(|m| m.texts.clone())
                            )
                        });
                }
            };
            owner.say("^create Botone 1 1 male");
            wait("Bot Created | Name: Botone").await;
            owner.say("^spawn Botone");
            wait("script saw spawn").await;
            owner
                .wait_until(
                    |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
            assert!(owner.target_name("Botone"));
            owner.say("hail friend");
            wait("script heard hail friend").await;
        },
    );
}
