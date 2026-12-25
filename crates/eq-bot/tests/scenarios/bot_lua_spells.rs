//! lua_bot.cpp: a bot script applies spells to the bot (`Bot:ApplySpell`, `ApplySpellGroup`, `ApplySpellRaid`) and
//! shortens one (`SetSpellDuration`), reads the bot's base stats, abbreviations, heal amount, spell damage and
//! instrument modifier, raises its events (`Signal`, `SendPayload`), asks about its group (`IsGrouped`, `GetGroup`),
//! reloads its spells and spell settings and deletes it (`DeleteBot`). Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const SCRIPT: &str = r#"
function event_signal(e)
  e.self:OwnerMessage("SIGNAL " .. e.signal)
end
function event_payload(e)
  e.self:OwnerMessage("PAYLOAD " .. e.payload_id .. " " .. e.payload_value)
end
function event_say(e)
  local b = e.self
  if e.message == "stats" then
    b:OwnerMessage(string.format("STATS str=%d sta=%d agi=%d dex=%d int=%d wis=%d cha=%d class=%s race=%s heal=%d dmg=%d instr=%d",
      b:GetBaseSTR(), b:GetBaseSTA(), b:GetBaseAGI(), b:GetBaseDEX(), b:GetBaseINT(), b:GetBaseWIS(), b:GetBaseCHA(),
      b:GetClassAbbreviation(), b:GetRaceAbbreviation(), b:GetHealAmount(), b:GetSpellDamage(), b:GetInstrumentMod(202)))
  elseif e.message == "buff" then
    b:ApplySpell(202, 0)
    b:ApplySpellGroup(266)
    b:ApplySpellRaid(40)
  elseif e.message == "has" then
    b:OwnerMessage(string.format("HAS courage=%s dexterous=%s strength=%s", tostring(b:FindBuff(202)), tostring(b:FindBuff(266)), tostring(b:FindBuff(40))))
  elseif e.message == "short" then
    b:SetSpellDuration(202, 1)
    b:SetSpellDurationGroup(266, 1)
    b:SetSpellDurationRaid(40, 1)
  elseif e.message == "signal" then
    b:Signal(7)
    b:SendPayload(3, "hello")
  elseif e.message == "group" then
    b:OwnerMessage(string.format("GROUP grouped=%s valid=%s count=%d", tostring(b:IsGrouped()), tostring(b:GetGroup().valid), b:GetGroup():GroupCount()))
  elseif e.message == "reload" then
    b:OwnerMessage(string.format("RELOAD spells=%s", tostring(b:ReloadBotSpells())))
    b:ReloadBotSpellSettings()
  elseif e.message == "delete" then
    b:DeleteBot()
  end
end
"#;

#[test]
fn a_bot_script_applies_spells_reads_stats_and_deletes_its_bot() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (202, 266, 40)"
            .to_string(),
    );
    run_with_quests(
        tweaks,
        &[("global/global_bot.lua", SCRIPT.to_string())],
        |st| async move {
            let mut owner = st.new_character("spellowner", "Spellowner").await;
            st.enter(&mut owner, "Spellowner").await;
            owner.say("^create Botspell 1 1 male");
            owner
                .wait_until(
                    |m| {
                        m.texts
                            .iter()
                            .any(|t| t.contains("Bot Created | Name: Botspell"))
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
            owner.say("^spawn Botspell");
            owner
                .wait_until(
                    |m| {
                        m.spawns
                            .values()
                            .any(|s| s.info.name.starts_with("Botspell"))
                    },
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
            assert!(owner.target_name("Botspell"));
            // say a command and wait for the answer line that starts with `tag`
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
            let stats = ask("stats", "STATS ").await;
            assert!(
                stats.contains("str=75 sta=75 agi=75 dex=75 int=75 wis=75 cha=75 class=WAR race=HUM heal=0 dmg=0 instr=10"),
                "{stats}"
            );
            owner.say("signal");
            owner
                .wait_until(
                    |m| {
                        m.texts.iter().any(|t| t.contains("SIGNAL 7"))
                            && m.texts.iter().any(|t| t.contains("PAYLOAD 3 hello"))
                    },
                    Duration::from_secs(10),
                )
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "the bot's events: {:?}",
                        owner.with_model(|m| m.texts.clone())
                    )
                });
            let none = ask("has", "HAS ").await;
            assert!(
                none.contains("courage=false dexterous=false strength=false"),
                "{none}"
            );
            owner.say("buff");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let all = ask("has", "HAS ").await;
            assert!(
                all.contains("courage=true dexterous=true strength=true"),
                "{all}"
            );
            // a duration of one tick (6 s) for each
            owner.say("short");
            eq_bot::time::sleep(Duration::from_secs(14)).await;
            let gone = ask("has", "HAS ").await;
            assert!(
                gone.contains("courage=false dexterous=false strength=false"),
                "{gone}"
            );
            let alone = ask("group", "GROUP ").await;
            assert!(
                alone.contains("grouped=false valid=false count=0"),
                "{alone}"
            );
            owner.group_invite("Botspell");
            eq_bot::time::sleep(Duration::from_secs(3)).await;
            let grouped = ask("group", "GROUP ").await;
            assert!(
                grouped.contains("grouped=true valid=true count=2"),
                "{grouped}"
            );
            // the warrior has no spell list: the reload says so (and the load said so at the spawn)
            let reload = ask("reload", "RELOAD ").await;
            assert!(reload.contains("spells=false"), "{reload}");
            owner.say("delete");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let p = st.prefix.clone();
            let left: Option<u64> = st
                .conn()
                .await
                .query_first(format!(
                    "SELECT COUNT(*) FROM {p}bot_data WHERE name = 'Botspell'"
                ))
                .await
                .unwrap();
            assert_eq!(left, Some(0), "the bot's row is gone");
            owner.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
