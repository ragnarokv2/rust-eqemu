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
        eq_bot::time::sleep(Duration::from_millis(300)).await;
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
            eq_bot::time::sleep(Duration::from_millis(500)).await;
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
                    eq_bot::time::sleep(Duration::from_millis(200)).await;
                }
                assert_eq!(v.as_deref(), Some(want), "{ev}");
            }
        },
    );
}

/// Lord Inquisitor Seru of sseru, the phase that only bane weapons hurt (stock PEQ npc 159691: race 236, bodytype 16,
/// special abilities with 22 "melee immune except bane"), and a Yttrium Long Sword (item 22904: bane damage 6 against
/// race 236): a player who wields it and attacks him does damage (`Mob::GetWeaponDamage`, attack.cpp:1336). His own damage
/// is turned off here (and his level and AC lowered so the swings land) so the test character lives; he stands at the start point of the character.
#[test]
fn a_yttrium_weapon_hurts_lord_seru() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}npc_types SELECT * FROM npc_types WHERE id = 159691".to_string(),
        "UPDATE {p}npc_types SET mindmg = 0, maxdmg = 0, aggroradius = 0, assistradius = 0, runspeed = 0, AC = 0, level = 20, hp = 1000000 WHERE id = 159691"
            .to_string(),
        "INSERT INTO {p}spawngroup (id, name) VALUES (1590000, 'seruattack1590000')".to_string(),
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1590000, 159691, 100)"
            .to_string(),
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1590000, 1590000, '{short}', 0, x + 4, y, z, 0, 600, 0 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let mut me_bot = st.new_character("seruattacker", "Seruattacker").await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        // the test character swings the sword whatever its class and race
        give(&st, "Seruattacker", 13, 22904, 1).await;
        c.query_drop(format!(
            "UPDATE {p}items SET classes = 65535, races = 65535, reqlevel = 0, reclevel = 0 WHERE id = 22904"
        ))
        .await
        .unwrap();
        // a level 65 fighter, so the swings land often enough for the test
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 65 WHERE name = 'Seruattacker'"
        ))
        .await
        .unwrap();
        st.enter(&mut me_bot, "Seruattacker").await;
        me_bot
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.contains("Seru")),
                Duration::from_secs(20),
            )
            .await
            .expect("Seru spawned");
        let (seru, me) = me_bot.with_model(|m| {
            let s = m
                .spawns
                .values()
                .find(|s| s.info.name.contains("Seru"))
                .unwrap();
            (s.info.id as u16, m.me.id)
        });
        me_bot.target_id(seru);
        me_bot
            .wait_until(|m| m.target == Some(seru), Duration::from_secs(5))
            .await
            .expect("target");
        me_bot.auto_attack(true);
        let swings = |m: &eq_bot::Model| {
            m.damage_seen
                .iter()
                .filter(|&&(t, s, _, _)| t == seru && s == me)
                .map(|&(_, _, _, d)| d)
                .collect::<Vec<_>>()
        };
        me_bot
            .wait_until(
                |m| swings(m).iter().any(|&d| d > 0),
                Duration::from_secs(150),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the Yttrium sword never hurt Seru: {e:?} swings {:?} {:?}",
                    me_bot.with_model(|m| swings(m)),
                    me_bot.with_model(|m| (
                        m.texts.clone(),
                        (m.me.x, m.me.y, m.me.z),
                        m.spawns[&seru].info.x,
                        m.spawns[&seru].info.y
                    ))
                )
            });
        // misses, parries and dodges happen; DMG_INVULNERABLE (-5) never does
        me_bot.with_model(|m| assert!(!swings(m).contains(&-5), "{:?}", swings(m)));
    });
}

/// `^bottitle`, `^botsuffix`, `^botsurname` (bot_name.cpp) set the target bot's names and save them (`bot_data.title`,
/// `suffix`, `last_name`; `_` is a space), and `^botclone` (bot_bot.cpp:92) makes a second bot of the same class and race
/// under a new name for the same owner, with the same titles.
#[test]
fn a_bots_names_are_saved_and_a_clone_copies_them() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        // ^botclone needs a GM account (its default access level is GMMgmt)
        let mut owner = st.new_gm("nameowner", "Nameowner").await;
        st.enter(&mut owner, "Nameowner").await;
        let wait = |needle: &'static str| {
            let owner = &owner;
            async move {
                owner
                    .wait_until(
                        |m| m.texts.iter().any(|t| t.contains(needle)),
                        Duration::from_secs(15),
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
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        assert!(owner.target_name("Botone"));
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        owner.say("^bottitle Sir");
        wait("Bot Title Saved.").await;
        owner.say("^botsuffix the_Bold");
        wait("Bot Suffix Saved.").await;
        owner.say("^botsurname Smith");
        wait("Bot Surname Saved.").await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let row: Option<(String, String, String)> = c
            .query_first(format!(
                "SELECT title, suffix, last_name FROM {p}bot_data WHERE name = 'Botone'"
            ))
            .await
            .unwrap();
        assert_eq!(
            row,
            Some(("Sir".into(), "the Bold".into(), "Smith".into())),
            "title, suffix and surname are saved"
        );
        owner.say("^botclone Bottwo");
        let mut clone = None;
        for _ in 0..50 {
            clone = c
                .query_first::<(u8, i16, String, String), _>(format!(
                    "SELECT class, race, title, suffix FROM {p}bot_data WHERE name = 'Bottwo'"
                ))
                .await
                .unwrap();
            if clone.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(
            clone,
            Some((1, 1, "Sir".into(), "the Bold".into())),
            "the clone is a Human Warrior with the same titles: {:?}",
            owner.with_model(|m| m.texts.clone())
        );
    });
}

/// `^suspend` and `^release` (bot_suspend.cpp, bot_release.cpp) count the bots they paused or released, and `^owneroption`
/// (bot_owner_option.cpp) saves its toggles for the owner (`bot_owner_options`): "death marquee" enabled, then "buff counter"
/// toggled on, then "death marquee" disabled again.
#[test]
fn suspend_release_and_the_owner_options_are_saved() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("optowner", "Optowner").await;
        st.enter(&mut owner, "Optowner").await;
        let wait = |needle: &'static str| {
            let owner = &owner;
            async move {
                owner
                    .wait_until(
                        |m| m.texts.iter().any(|t| t.contains(needle)),
                        Duration::from_secs(15),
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
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        owner.say("^suspend spawned");
        wait("1 of your bots is suspended.").await;
        owner.say("^release spawned");
        wait("1 of your bots is released.").await;

        owner.say("^owneroption deathmarquee enable");
        wait("Bot 'death marquee' is now enabled.").await;
        owner.say("^owneroption buffcounter");
        wait("Bot 'buff counter' is now enabled.").await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        async fn rows(c: &mut mysql_async::Conn, p: &str) -> Vec<(u16, u8)> {
            c.query(format!(
                "SELECT option_type, option_value FROM {p}bot_owner_options ORDER BY option_type"
            ))
            .await
            .unwrap()
        }
        let saved = rows(&mut c, &p).await;
        assert_eq!(saved.len(), 2, "both options are saved: {saved:?}");
        assert!(saved.iter().all(|&(_, v)| v == 1), "{saved:?}");
        owner.say("^owneroption deathmarquee disable");
        wait("Bot 'death marquee' is now disabled.").await;
        // the row of the disabled option holds 0 now
        let mut after = rows(&mut c, &p).await;
        for _ in 0..20 {
            if after.iter().filter(|&&(_, v)| v == 1).count() == 1 {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
            after = rows(&mut c, &p).await;
        }
        assert_eq!(
            after.iter().filter(|&&(_, v)| v == 1).count(),
            1,
            "only the buff counter stays on: {after:?}"
        );
    });
}

/// `^bothaircolor`, `^bothairstyle` and `^boteyes` (bot_appearance.cpp) change the target bot's looks and save them
/// (`bot_data.hair_color` and `hair_style` at once, `eye_color_1` and `eye_color_2` with the camp's save).
#[test]
fn a_bots_looks_are_saved() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("lookowner", "Lookowner").await;
        st.enter(&mut owner, "Lookowner").await;
        owner.say("^create Botone 1 1 male");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("Bot Created | Name: Botone"))
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the bot is created");
        owner.say("^spawn Botone");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        assert!(owner.target_name("Botone"));
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        owner.say("^bothaircolor 7");
        owner.say("^bothairstyle 3");
        owner.say("^boteyes 4");
        // the eye colour has no save of its own: the camp's save writes it ("update the next time your bot is spawned")
        owner
            .wait_until(
                |m| {
                    m.texts.iter().any(|t| {
                        t.contains("This feature will update the next time your bot is spawned")
                    })
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the eyes answer");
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
        let mut looks: Option<(i32, i32, i32, i32)> = None;
        for _ in 0..50 {
            looks = c
                .query_first(format!(
                    "SELECT hair_color, hair_style, eye_color_1, eye_color_2 FROM {p}bot_data WHERE name = 'Botone'"
                ))
                .await
                .unwrap();
            if looks == Some((7, 3, 4, 4)) {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(
            looks,
            Some((7, 3, 4, 4)),
            "the looks are saved: {:?}",
            owner.with_model(|m| m.texts.clone())
        );
    });
}

/// `^botupdate` (bot_bot.cpp:1888): a spawned bot that is not at its owner's level and not fighting takes the owner's
/// level (`CalcBotStats`) and the clients are told its new level (`AppearanceType::WhoLevel`); the answer counts them, and a
/// second update finds nothing to do. The bot's `bot_data` level is set below the owner's before it spawns; the camp saves 10.
#[test]
fn botupdate_brings_a_lower_bot_to_the_owners_level() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("updowner", "Updowner").await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 10 WHERE name = 'Updowner'"
        ))
        .await
        .unwrap();
        st.enter(&mut owner, "Updowner").await;
        owner.say("^create Botone 1 1 male");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("Bot Created | Name: Botone"))
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the bot is created");
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 4 WHERE name = 'Botone'"
        ))
        .await
        .unwrap();
        owner.say("^spawn Botone");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        let level = |m: &eq_bot::Model| {
            m.spawns
                .values()
                .find(|s| s.info.name.starts_with("Botone"))
                .map(|s| s.info.level)
        };
        assert_eq!(
            owner.with_model(|m| level(m)),
            Some(4),
            "it spawns at its saved level"
        );
        owner.say("^botupdate");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("Updated 1 of your 1 spawned bots"))
                },
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "no update answer: {:?}",
                    owner.with_model(|m| m.texts.clone())
                )
            });
        // nothing left to update
        owner.say("^botupdate");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("Updated 0 of your 1 spawned bots"))
                },
                Duration::from_secs(10),
            )
            .await
            .expect("a second update has nothing to do");
        // the camp saves the new level
        owner.say("^camp spawned");
        owner
            .wait_until(
                |m| !m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is camped");
        let saved: Option<u8> = c
            .query_first(format!(
                "SELECT level FROM {p}bot_data WHERE name = 'Botone'"
            ))
            .await
            .unwrap();
        assert_eq!(saved, Some(10), "the bot is saved at the owner's level");
    });
}

/// The base settings commands (`^behindmob`, `^maxmeleerange`, `^sitincombat`, `^distanceranged`, `^botfollowdistance`,
/// `^botstopmeleelevel`, `^sithppercent`, `^sitmanapercent`) change what the bot does and `Bot::Save` writes the ones that
/// differ from the stance's defaults to `bot_settings` (`BotDatabase::SaveBotSettings`, bot_database.cpp:2319); a camp and a
/// respawn bring them back. A Balanced bot, since nothing of a passive bot's settings is saved.
#[test]
fn the_base_settings_of_a_bot_are_saved_and_come_back() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("baseowner", "Baseowner").await;
        st.enter(&mut owner, "Baseowner").await;
        let wait = |needle: &'static str| {
            let owner = &owner;
            async move {
                owner
                    .wait_until(
                        |m| m.texts.iter().any(|t| t.contains(needle)),
                        Duration::from_secs(15),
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
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        owner.say("^botstance 2 byname Botone");
        wait("I am now set to the stance [Balanced].").await;
        for line in [
            "^behindmob 1 byname Botone",
            "^maxmeleerange 1 byname Botone",
            "^sitincombat 1 byname Botone",
            "^distanceranged 77 byname Botone",
            "^botfollowdistance set 12 byname Botone",
            "^botstopmeleelevel 20 byname Botone",
            "^sithppercent 65 byname Botone",
            "^sitmanapercent 45 byname Botone",
        ] {
            owner.say(line);
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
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
        let rows: Vec<(String, i32)> = c
            .query(format!(
                "SELECT setting_name, value FROM {p}bot_settings WHERE bot_id = 1 AND stance = 2 AND setting_type = 0 ORDER BY setting_id"
            ))
            .await
            .unwrap();
        assert_eq!(
            rows,
            [
                ("FollowDistance".to_string(), 12),
                ("StopMeleeLevel".to_string(), 20),
                ("BehindMob".to_string(), 1),
                ("DistanceRanged".to_string(), 77),
                ("MaxMeleeRange".to_string(), 1),
                ("MedInCombat".to_string(), 1),
                ("SitHPPct".to_string(), 65),
                ("SitManaPct".to_string(), 45),
            ],
            "the settings that differ from the Balanced defaults are saved: {:?}",
            owner.with_model(|m| m.texts.clone())
        );
        // a respawn loads them again (Bot::LoadBotSettings): the same camp writes the same rows
        owner.say("^spawn Botone");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is back");
        owner.say("^camp spawned");
        owner
            .wait_until(
                |m| !m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is camped again");
        let again: Vec<(String, i32)> = c
            .query(format!(
                "SELECT setting_name, value FROM {p}bot_settings WHERE bot_id = 1 AND stance = 2 AND setting_type = 0 ORDER BY setting_id"
            ))
            .await
            .unwrap();
        assert_eq!(again, rows, "a respawn and a second camp keep the settings");
    });
}

/// The per spell type settings commands (`^spellholds`, `^spelldelays`, `^spellminthresholds`, `^spellmaxhppct`,
/// bot_spell_*.cpp) change one value of one spell type of the bot and `SaveBotSettings` writes the ones that differ from the
/// stance's defaults (`bot_settings`, setting_type = the command's category, setting_id = the spell type); a Cleric bot.
#[test]
fn the_spell_type_settings_of_a_bot_are_saved() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("typeowner", "Typeowner").await;
        st.enter(&mut owner, "Typeowner").await;
        let wait = |needle: &'static str| {
            let owner = &owner;
            async move {
                owner
                    .wait_until(
                        |m| m.texts.iter().any(|t| t.contains(needle)),
                        Duration::from_secs(15),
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
        owner.say("^create Botone 2 1 male");
        wait("Bot Created | Name: Botone").await;
        owner.say("^spawn Botone");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        owner.say("^botstance 2 byname Botone");
        wait("I am now set to the stance [Balanced].").await;
        for line in [
            "^spellholds dots 1 byname Botone",
            "^spelldelays dots 9000 byname Botone",
            "^spellminthresholds dots 11 byname Botone",
            "^spellmaxhppct dots 77 byname Botone",
        ] {
            owner.say(line);
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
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
        let rows: Vec<(u8, u16, i32, String)> = c
            .query(format!(
                "SELECT setting_type, setting_id, value, setting_name FROM {p}bot_settings WHERE bot_id = 1 AND stance = 2 AND setting_type > 0 ORDER BY setting_type"
            ))
            .await
            .unwrap();
        assert_eq!(
            rows,
            [
                (1, 8, 1, "DoT".to_string()),
                (2, 8, 9000, "DoT".to_string()),
                (3, 8, 11, "DoT".to_string()),
                (10, 8, 77, "DoT".to_string()),
            ],
            "hold, delay (ms), minimum threshold and maximum HP percent of the DoT type: {:?}",
            owner.with_model(|m| m.texts.clone())
        );
    });
}

/// `^copysettings` (bot_copy_settings.cpp) copies the settings of a spawned bot to another of the owner's and
/// `^defaultsettings` (bot_default_settings.cpp) restores them; both show in `bot_settings` after the camp's save.
#[test]
fn copysettings_and_defaultsettings_change_what_is_saved() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("copyowner", "Copyowner").await;
        st.enter(&mut owner, "Copyowner").await;
        let wait = |needle: &'static str| {
            let owner = &owner;
            async move {
                owner
                    .wait_until(
                        |m| m.texts.iter().any(|t| t.contains(needle)),
                        Duration::from_secs(15),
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
        for (name, n) in [("Botone", 1), ("Bottwo", 2)] {
            owner.say(&format!("^create {name} 2 1 male"));
            let created: &'static str =
                Box::leak(format!("Bot Created | Name: {name} ID: {n}").into_boxed_str());
            wait(created).await;
            owner.say(&format!("^spawn {name}"));
            owner
                .wait_until(
                    move |m| m.spawns.values().any(|s| s.info.name.starts_with(name)),
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
            owner.say(&format!("^botstance 2 byname {name}"));
            let stanced: &'static str = Box::leak(
                format!("{name} says, 'I am now set to the stance [Balanced].'").into_boxed_str(),
            );
            wait(stanced).await;
        }
        owner.say("^distanceranged 77 byname Botone");
        wait("My Distance Ranged was set to 77.").await;
        owner.say("^spellholds dots 1 byname Botone");
        wait("My [DoT] spell hold was [enabled].").await;
        owner.say("^copysettings Botone Bottwo all");
        wait("Botone's settings were copied to Bottwo.").await;
        owner.say("^defaultsettings all byname Botone");
        wait("My settings were reset.").await;
        owner.say("^camp spawned");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("2 of your bots have been camped."))
                },
                Duration::from_secs(10),
            )
            .await
            .expect("both camp");
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let rows: Vec<(u32, u8, u16, i32)> = c
            .query(format!(
                "SELECT bot_id, setting_type, setting_id, value FROM {p}bot_settings WHERE stance = 2 ORDER BY bot_id, setting_type"
            ))
            .await
            .unwrap();
        assert_eq!(
            rows,
            [(2, 0, 8, 77), (2, 1, 8, 1)],
            "Bottwo has the settings of Botone (distance ranged 77, DoT held); Botone is back at the defaults: {:?}",
            owner.with_model(|m| m.texts.clone())
        );
    });
}

/// `^report` (the bot's health, mana and endurance), `^taunt on` and `^pull` without a target answer the owner
/// (bot_report.cpp, bot_taunt.cpp, bot_pull.cpp). `^hold` and `^guard` say their answer through the bot's own `RaidGroupSay`
/// (a chat line the model does not record), so they are not here.
#[test]
fn the_report_taunt_and_pull_commands_answer_the_owner() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("orderowner", "Orderowner").await;
        st.enter(&mut owner, "Orderowner").await;
        let wait = |needle: &'static str| {
            let owner = &owner;
            async move {
                owner
                    .wait_until(
                        |m| m.texts.iter().any(|t| t.contains(needle)),
                        Duration::from_secs(15),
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
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("spawned");
        owner.say("^report spawned");
        wait("Warrior Botone reports: 100.0% health").await;
        owner.say("^taunt on byname Botone");
        wait("1 of your bots are now taunting.").await;
        owner.say("^pull spawned");
        wait("Your current target is not attackable!").await;
    });
}

/// `^hold` and `^guard` on one bot (bot_hold.cpp:60-73, bot_guard.cpp:60-73): the bot says its answer through
/// `RaidGroupSay`, a GENERIC_SAY (string 1032) formatted message with the bot's name and the text; `clear` undoes it.
#[test]
fn hold_and_guard_are_said_by_the_bot() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    run_with(tweaks, |st| async move {
        let mut owner = st.new_character("holdowner", "Holdowner").await;
        st.enter(&mut owner, "Holdowner").await;
        owner.say("^create Botone 1 1 male");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("Bot Created | Name: Botone"))
                },
                Duration::from_secs(15),
            )
            .await
            .expect("created");
        owner.say("^spawn Botone");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.starts_with("Botone")),
                Duration::from_secs(10),
            )
            .await
            .expect("spawned");
        for (line, said) in [
            ("^hold byname Botone", "Holding my attacks."),
            ("^hold clear byname Botone", "No longer holding my attacks."),
            ("^guard byname Botone", "Guarding this position."),
            (
                "^guard clear byname Botone",
                "No longer guarding this position.",
            ),
        ] {
            owner.say(line);
            owner
                .wait_until(
                    move |m| {
                        m.formatted
                            .iter()
                            .any(|(id, args)| *id == 1032 && args.iter().any(|a| a == said))
                    },
                    Duration::from_secs(10),
                )
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "{line}: the bot never said {said:?}: {:?}",
                        owner.with_model(|m| m.formatted.clone())
                    )
                });
        }
    });
}
