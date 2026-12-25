//! lua_bot.cpp: the recast and reuse timers of a bot (`Bot:SetSpellRecastTimer`, `GetSpellRecastTimer`,
//! `ClearSpellRecastTimer`, and the discipline and item twins). A script starts a spell recast of 30 s, a discipline
//! reuse of 20 s and an item reuse of 40 s, reads what is left of each (the time left, not the time it ends), and
//! ends them. A spell id that is none is told to the owner. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;

const SCRIPT: &str = r#"
function event_say(e)
  local b = e.self
  if e.message == "start" then
    b:SetSpellRecastTimer(200, 30000)
    b:SetDisciplineReuseTimer(200, 20000)
    b:SetItemReuseTimer(4544, 40000)
  elseif e.message == "read" then
    local s, d, i = b:GetSpellRecastTimer(200), b:GetDisciplineReuseTimer(200), b:GetItemReuseTimer(4544)
    b:OwnerMessage(string.format("TIMERS spell=%s any_spell=%s disc=%s any_disc=%s item=%s any_item=%s none=%d",
      tostring(s > 25000 and s <= 30000), tostring(b:GetSpellRecastTimer() > 25000), tostring(d > 15000 and d <= 20000),
      tostring(b:GetDisciplineReuseTimer() > 15000), tostring(i > 35000 and i <= 40000), tostring(b:GetItemReuseTimer() > 35000),
      b:GetSpellRecastTimer(65000)))
  elseif e.message == "clear" then
    b:ClearSpellRecastTimer(200)
    b:ClearDisciplineReuseTimer()
    b:ClearItemReuseTimer(4544)
  end
end
"#;

#[test]
fn a_bot_script_starts_reads_and_clears_the_timers_of_its_bot() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    // Minor Healing, and the item the item timer is of (55 s reuse of its own, 40 s given)
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 200".to_string(),
    );
    tweaks.push("INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 4544".to_string());
    run_with_quests(
        tweaks,
        &[("global/global_bot.lua", SCRIPT.to_string())],
        |st| async move {
            let mut owner = st.new_character("timerowner", "Timerowner").await;
            st.enter(&mut owner, "Timerowner").await;
            owner.say("^create Bottimer 1 1 male");
            owner
                .wait_until(
                    |m| {
                        m.texts
                            .iter()
                            .any(|t| t.contains("Bot Created | Name: Bottimer"))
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
            owner.say("^spawn Bottimer");
            owner
                .wait_until(
                    |m| {
                        m.spawns
                            .values()
                            .any(|s| s.info.name.starts_with("Bottimer"))
                    },
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
            assert!(owner.target_name("Bottimer"));
            let timers =
                |m: &eq_bot::Model| m.texts.iter().filter(|t| t.contains("TIMERS ")).count();
            let last = |m: &eq_bot::Model| {
                m.texts
                    .iter()
                    .rev()
                    .find(|t| t.contains("TIMERS "))
                    .cloned()
            };
            let read = |owner: &eq_bot::Bot| {
                let seen = owner.with_model(timers);
                owner.say("read");
                seen
            };
            // nothing runs yet
            let seen = read(&owner);
            owner
                .wait_until(move |m| timers(m) > seen, Duration::from_secs(10))
                .await
                .expect("the script answers");
            let none = owner.with_model(last).unwrap();
            assert!(
                none.contains("spell=false any_spell=false disc=false any_disc=false item=false any_item=false none=0"),
                "{none}"
            );
            owner.say("start");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let seen = read(&owner);
            owner
                .wait_until(move |m| timers(m) > seen, Duration::from_secs(10))
                .await
                .expect("the script answers");
            let running = owner.with_model(last).unwrap();
            assert!(
                running.contains("spell=true any_spell=true disc=true any_disc=true item=true any_item=true none=0"),
                "{running}"
            );
            // the owner was told of the spell that is none
            assert!(
                owner.with_model(|m| m
                    .texts
                    .iter()
                    .any(|t| t.contains("Failed to get spell recast timer."))),
                "{:?}",
                owner.with_model(|m| m.texts.clone())
            );
            owner.say("clear");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let seen = read(&owner);
            owner
                .wait_until(move |m| timers(m) > seen, Duration::from_secs(10))
                .await
                .expect("the script answers");
            let cleared = owner.with_model(last).unwrap();
            assert!(
                cleared.contains("spell=false any_spell=false disc=false any_disc=false item=false any_item=false none=0"),
                "{cleared}"
            );
            owner.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
