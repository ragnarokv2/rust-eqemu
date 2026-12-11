//! B3 of docs/bots-mercs-plan.md, the later commands: `^track` and `^picklock` refuse a Warrior
//! (bot_track.cpp:20, bot_pick_lock.cpp:20: "No bots are capable of performing this action"), and a player script
//! (`global/global_player.lua`) hears EVENT_BOT_CREATE (bot_command.cpp:561, "name id race class gender") and
//! EVENT_BOT_COMMAND for a `^` word the table lacks (client.cpp:1233) and says what it heard. In this crate "bot"
//! is the test client: the EQEmu bot is Botone. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_bot::Event;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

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

/// `^inventorywindow` (bot_inventory.cpp:338) answers with a popup titled "<name>'s Inventory" that lists the
/// slots; `^botdyearmor` (bot_appearance.cpp:155) tints the worn cap, sends the bot's wear change to the owner
/// (`Bot::DyeArmor`, bot.cpp:8175) and saves the colour of the slot (`bot_inventories.inst_color`).
#[test]
fn the_inventory_window_lists_the_cap_and_the_dye_changes_its_colour() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("dyeowner", "Dyeowner").await;
        // a Cloth Cap on the cursor (slot 33) when the owner enters
        give(&st, "Dyeowner", 33, 1001, 1).await;
        st.enter(&mut owner, "Dyeowner").await;
        let wait = |needle: &'static str| {
            let owner = &owner;
            async move {
                owner
                    .wait_until(
                        |m| m.texts.iter().any(|t| t.contains(needle)),
                        Duration::from_secs(10),
                    )
                    .await
                    .unwrap_or_else(|_| panic!("never heard {needle:?}"));
            }
        };
        owner.say("^create Botone 1 1 male");
        wait("Bot Created | Name: Botone").await;
        owner.say("^spawn Botone");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        owner.say("^inventorygive byname Botone");
        wait("I have accepted").await;

        // these commands take their bot from the target (bot_appearance.cpp:235 passes no name)
        assert!(owner.target_name("Botone"));
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut ev = owner.events();
        owner.say("^inventorywindow target");
        ev.wait_for(
            |e| matches!(e, Event::Window(t, w) if t == "Botone's Inventory" && w.contains("Cloth Cap")),
            Duration::from_secs(10),
        )
        .await
        .expect("the window lists the cap");

        let wears = owner.op_count(ops::OP_WearChange);
        owner.say("^botdyearmor 0 255 0 0");
        assert!(
            owner
                .wait_op(ops::OP_WearChange, wears, Duration::from_secs(10))
                .await,
            "the owner sees the bot's wear change"
        );
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let color: Option<u32> = c
            .query_first(format!(
                "SELECT inst_color FROM {p}bot_inventories WHERE slot_id = 2"
            ))
            .await
            .unwrap();
        assert_eq!(color, Some(0x00FF_0000));
    });
}

/// `^botstance` (bot_stance.cpp) and `^bottogglehelm` (bot_toggle_helm.cpp) change the bot and are saved: the stance in
/// `bot_stances`, the helm in `bot_settings`. A camp and a respawn bring them back, and `current` says them.
#[test]
fn a_bots_stance_and_helm_are_saved_and_come_back_after_a_camp() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("stanceowner", "Stanceowner").await;
        st.enter(&mut owner, "Stanceowner").await;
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
        let spawn = || async {
            owner.say("^spawn Botone");
            owner
                .wait_until(
                    |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
        };
        owner.say("^create Botone 1 1 male");
        wait("Bot Created | Name: Botone").await;
        spawn().await;

        owner.say("^botstance current byname Botone");
        wait("My current stance is Aggressive (5).").await;
        // settings belong to a stance (a stance change loads the new stance's own), so the stance comes first
        owner.say("^botstance 2 byname Botone");
        wait("I am now set to the stance [Balanced].").await;
        owner.say("^bottogglehelm 0 byname Botone");
        wait("I will no longer show my helm.").await;
        owner.say("^bottogglehelm current byname Botone");
        wait("I will not show my helm.").await;

        owner.say("^camp spawned");
        owner
            .wait_until(
                |m| !m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is camped");
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let stance: Option<u8> = c
            .query_first(format!(
                "SELECT stance_id FROM {p}bot_stances WHERE bot_id = 1"
            ))
            .await
            .unwrap();
        assert_eq!(stance, Some(2));
        // BotBaseSettings::ShowHelm differs from its default (1), so SaveBotSettings writes it for the stance
        let helm: Option<i32> = c
            .query_first(format!(
                "SELECT value FROM {p}bot_settings WHERE bot_id = 1 AND stance = 2 AND setting_id = 1 AND setting_type = 0"
            ))
            .await
            .unwrap();
        assert_eq!(helm, Some(0));

        spawn().await;
        owner.say("^botstance current byname Botone");
        wait("My current stance is Balanced (2).").await;
        let before = owner.with_model(|m| m.texts.len());
        owner.say("^bottogglehelm current byname Botone");
        owner
            .wait_until(
                |m| {
                    m.texts[before..]
                        .iter()
                        .any(|x| x.contains("I will not show my helm."))
                },
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "the respawned bot shows its helm again: {:?}",
                    owner.with_model(|m| m.texts[before..].to_vec())
                )
            });
    });
}

/// A GM's `#bot help` (command_bot, command.cpp:768: it runs `^help`), `#find bot` (FindBot, find_bot.cpp: by id and
/// by name), and a bot script (`global/global_bot.lua`) hearing the bot's own events: EVENT_EQUIP_ITEM_BOT and
/// EVENT_UNEQUIP_ITEM_BOT (bot.cpp PerformTradeWithClient, bot_inventory.cpp) with the item id, quantity and slot, and
/// the bot's spell script (`global/spells/202.lua`) hearing EVENT_SPELL_EFFECT_BOT and EVENT_SPELL_EFFECT_BUFF_TIC_BOT
/// (spell_effects.cpp:189, :3920; both run `event_spell_effect` / `event_spell_buff_tic`, ConvertLuaEvent) when
/// Courage (202), cut to two tics, lands on the bot.
#[test]
fn a_gm_uses_the_bot_commands_and_the_bot_scripts_hear_the_item_and_spell_events() {
    const BOT_SCRIPT: &str = r#"
function event_equip_item_bot(e)
  e.self:OwnerMessage("script equip " .. e.item_id .. " " .. e.item_quantity .. " " .. e.slot_id)
end
function event_unequip_item_bot(e)
  e.self:OwnerMessage("script unequip " .. e.item_id .. " " .. e.item_quantity .. " " .. e.slot_id)
end
"#;
    const SPELL_SCRIPT: &str = r#"
function event_spell_effect(e)
  eq.set_data("botspell:effect:" .. e.target:GetName(), e.spell_id .. " " .. e.buff_slot)
end
function event_spell_buff_tic(e)
  eq.set_data("botspell:tic:" .. e.target:GetName(), e.spell_id)
end
"#;
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 202".to_string(),
    );
    tweaks.push(
        "UPDATE {p}spells_new SET buffdurationformula = 3, buffduration = 2 WHERE id = 202"
            .to_string(),
    );
    run_with_quests(
        tweaks,
        &[
            ("global/global_bot.lua", BOT_SCRIPT.to_string()),
            ("global/spells/202.lua", SPELL_SCRIPT.to_string()),
        ],
        |st| async move {
            let mut gm = st.new_gm("botgmowner", "Botgmowner").await;
            // a Cloth Cap on the cursor when the GM enters
            give(&st, "Botgmowner", 33, 1001, 1).await;
            st.enter(&mut gm, "Botgmowner").await;
            let wait = |needle: &'static str| {
                let gm = &gm;
                async move {
                    gm.wait_until(
                        |m| m.texts.iter().any(|t| t.contains(needle)),
                        Duration::from_secs(20),
                    )
                    .await
                    .unwrap_or_else(|_| {
                        panic!(
                            "never heard {needle:?}: {:?}",
                            gm.with_model(|m| m.texts.clone())
                        )
                    });
                }
            };
            gm.say("#bot help");
            wait("Available EQEMu bot commands:").await;
            wait("bot commands listed.").await;

            gm.say("^create Botone 1 1 male");
            wait("Bot Created | Name: Botone").await;
            gm.say("#find bot 1");
            wait("Bot ID 1 | Botone").await;
            gm.say("#find bot botone");
            wait("1 Bot found matching 'botone'.").await;
            gm.say("#find bot 77");
            wait("Bot ID 77 does not exist or is invalid.").await;

            gm.say("^spawn Botone");
            gm.wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
            gm.say("^inventorygive byname Botone");
            wait("script equip 1001 1 2").await;
            gm.say("^inventoryremove 2 byname Botone");
            wait("script unequip 1001 1 2").await;

            assert!(gm.target_name("Botone"));
            tokio::time::sleep(Duration::from_millis(500)).await;
            gm.say("#castspell 202");
            let p = st.prefix.clone();
            let mut c = st.conn().await;
            for (ev, want) in [("effect", "202 0"), ("tic", "202")] {
                let q = format!(
                    "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%botspell:{ev}:Botone%' LIMIT 1"
                );
                let mut v: Option<String> = None;
                for _ in 0..150 {
                    v = c.query_first(q.clone()).await.unwrap();
                    if v.is_some() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                assert_eq!(v.as_deref(), Some(want), "{ev}");
            }
        },
    );
}
