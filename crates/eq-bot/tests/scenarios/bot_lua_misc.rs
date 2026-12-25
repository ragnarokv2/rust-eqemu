//! lua_bot.cpp: the small calls of a bot script that the other bot scripts do not make: `Bot:GetBotID`,
//! `GetExpansionBitmask` / `SetExpansionBitmask`, `HasBotSpellEntry` (for a cleric bot whose list has Minor Healing),
//! `SendSpellAnim` (the clients near see the spell's animation: an `OP_Action`), `RaidGroupSay` (the owner hears what
//! the bot says to its raid, or its group, or it alone) and `Camp` (the bot leaves the zone and its row stays).
//! Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const SCRIPT: &str = r#"
function event_say(e)
  local b = e.self
  if e.message == "id" then
    b:OwnerMessage("BOTID " .. b:GetBotID())
  elseif e.message == "exp" then
    local before = b:GetExpansionBitmask()
    b:SetExpansionBitmask(5)
    b:OwnerMessage(string.format("EXP before=%d after=%d", before, b:GetExpansionBitmask()))
  elseif e.message == "entry" then
    b:OwnerMessage(string.format("ENTRY heal=%s other=%s", tostring(b:HasBotSpellEntry(200)), tostring(b:HasBotSpellEntry(201))))
  elseif e.message == "anim" then
    b:SendSpellAnim(e.other:GetID(), 200)
  elseif e.message == "raidsay" then
    b:RaidGroupSay("fall in")
  elseif e.message == "camp" then
    b:Camp(true)
  end
end
"#;

#[test]
fn a_bot_script_reads_its_ids_animates_a_spell_speaks_to_its_raid_and_camps() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    // a cleric bot with Minor Healing on its spell list (npc spells 3002), as `bot_group.rs`
    tweaks.push(crate::merc_common::minor_healing());
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3002".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3002, 200, 1, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    run_with_quests(
        tweaks,
        &[("global/global_bot.lua", SCRIPT.to_string())],
        |st| async move {
            let mut owner = st.new_character("miscowner", "Miscowner").await;
            st.enter(&mut owner, "Miscowner").await;
            owner.say("^create Botmisc 2 1 male");
            owner
                .wait_until(
                    |m| {
                        m.texts
                            .iter()
                            .any(|t| t.contains("Bot Created | Name: Botmisc"))
                    },
                    Duration::from_secs(10),
                )
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "the bot is created: {:?}",
                        owner.with_model(|m| m.texts.clone())
                    )
                });
            owner.say("^spawn Botmisc");
            owner
                .wait_until(
                    |m| {
                        m.spawns
                            .values()
                            .any(|s| s.info.name.starts_with("Botmisc"))
                    },
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
            assert!(owner.target_name("Botmisc"));
            let ask = |cmd: &'static str, tag: &'static str| {
                let owner = &owner;
                async move {
                    let seen =
                        owner.with_model(|m| m.texts.iter().filter(|t| t.contains(tag)).count());
                    owner.say(cmd);
                    owner
                        .wait_until(
                            move |m| m.texts.iter().filter(|t| t.contains(tag)).count() > seen,
                            Duration::from_secs(10),
                        )
                        .await
                        .unwrap_or_else(|_| {
                            panic!("no {tag}: {:?}", owner.with_model(|m| m.texts.clone()))
                        });
                    owner
                        .with_model(|m| m.texts.iter().rev().find(|t| t.contains(tag)).cloned())
                        .unwrap()
                }
            };
            let p = st.prefix.clone();
            let bot_id: u32 = st
                .conn()
                .await
                .query_first(format!(
                    "SELECT bot_id FROM {p}bot_data WHERE name = 'Botmisc'"
                ))
                .await
                .unwrap()
                .expect("the bot's row");
            let id = ask("id", "BOTID ").await;
            assert!(
                id.contains(&format!("BOTID {bot_id}'")),
                "{id} (bot id {bot_id})"
            );
            let exp = ask("exp", "EXP ").await;
            // (the set is applied inside the call, as in the C++: the same script reads the new mask)
            assert!(exp.contains("before=16383 after=5"), "{exp}");
            let entry = ask("entry", "ENTRY ").await;
            assert!(entry.contains("heal=true other=false"), "{entry}");
            // the spell's animation goes to the clients near the bot
            let actions = owner.op_count(ops::OP_Action);
            owner.say("anim");
            owner
                .wait_until(
                    move |m| m.op_counts.get(&ops::OP_Action.0).copied().unwrap_or(0) > actions,
                    Duration::from_secs(10),
                )
                .await
                .expect("the owner sees the animation");
            let seen = owner.with_model(|m| m.texts.clone());
            owner.say("raidsay");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            // no raid and no group: what the bot says to its raid group goes to its owner (GENERIC_SAY)
            assert!(
                owner.with_model(|m| m
                    .formatted
                    .iter()
                    .any(|f| f.0 == 1032 && f.1 == ["Botmisc", "fall in"])),
                "{:?}",
                owner.with_model(|m| m.formatted.clone())
            );
            let _ = seen;
            let exp2 = ask("exp", "EXP ").await;
            assert!(exp2.contains("before=5 after=5"), "{exp2}");
            owner.say("camp");
            owner
                .wait_until(
                    |m| {
                        !m.spawns
                            .values()
                            .any(|s| s.info.name.starts_with("Botmisc"))
                    },
                    Duration::from_secs(15),
                )
                .await
                .expect("the bot camped out");
            let left: Option<u64> = st
                .conn()
                .await
                .query_first(format!(
                    "SELECT COUNT(*) FROM {p}bot_data WHERE name = 'Botmisc'"
                ))
                .await
                .unwrap();
            assert_eq!(left, Some(1), "the bot's row stays");
            owner.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
