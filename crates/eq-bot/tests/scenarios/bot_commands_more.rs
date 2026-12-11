//! B3 of docs/bots-mercs-plan.md, the later commands: `^track` and `^picklock` refuse a Warrior
//! (bot_track.cpp:20, bot_pick_lock.cpp:20: "No bots are capable of performing this action"), and a player script
//! (`global/global_player.lua`) hears EVENT_BOT_CREATE (bot_command.cpp:561, "name id race class gender") and
//! EVENT_BOT_COMMAND for a `^` word the table lacks (client.cpp:1233) and says what it heard. In this crate "bot"
//! is the test client: the EQEmu bot is Botone. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;

const SCRIPT: &str = r#"
function event_bot_create(e)
  e.self:Message(15, "script saw create " .. e.bot_name .. " " .. e.bot_race .. " " .. e.bot_class .. " " .. e.bot_gender)
end
function event_bot_command(e)
  e.self:Message(15, "script saw command " .. e.bot_command .. " " .. tostring(e.args[1]))
  return 1
end
"#;

#[test]
fn bot_commands_refuse_and_the_player_script_hears_the_bot_events() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with_quests(
        tweaks,
        &[("global/global_player.lua", SCRIPT.to_string())],
        |st| async move {
            let mut owner = st.new_character("morebotowner", "Morebotowner").await;
            st.enter(&mut owner, "Morebotowner").await;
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
            wait("script saw create Botone 1 1 0").await;
            owner.say("^spawn Botone");
            owner
                .wait_until(
                    |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
            owner.say("^track");
            wait("No bots are capable of performing this action").await;
            owner.say("^picklock");
            wait("No bots are capable of performing this action").await;
            owner.say("^nosuchcommand first second");
            wait("script saw command nosuchcommand first").await;
        },
    );
}
