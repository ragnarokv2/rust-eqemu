//! lua_bot.cpp: the data buckets of a bot (`Bot:SetBucket`, `GetBucket`, `GetBucketExpires`, `GetBucketRemaining`,
//! `DeleteBucket`) are under its bot id (`Mob::GetScopedBucketKeys`: `Bot::IsNPC` is false, so the key is the bot's, not
//! its npc type's), and `ReloadBotDataBuckets` / `ReloadBotOwnerDataBuckets` say a bot with an owner has its buckets
//! loaded. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const SCRIPT: &str = r#"
function event_say(e)
  local b = e.self
  if e.message == "set" then
    b:SetBucket("pace", "slow")
    b:SetBucket("timed", "soon", "3600")
  elseif e.message == "get" then
    local remaining = tonumber(b:GetBucketRemaining("timed"))
    b:OwnerMessage(string.format("BUCKETS pace=%s timed=%s remaining=%s expires=%s none=[%s] none_remaining=%s reload=%s owner_reload=%s",
      b:GetBucket("pace"), b:GetBucket("timed"), tostring(remaining > 3500 and remaining <= 3600),
      tostring(tonumber(b:GetBucketExpires("timed")) > 0), b:GetBucket("nothing"), b:GetBucketRemaining("nothing"),
      tostring(b:ReloadBotDataBuckets()), tostring(b:ReloadBotOwnerDataBuckets())))
  elseif e.message == "drop" then
    b:DeleteBucket("pace")
  end
end
"#;

#[test]
fn a_bot_script_keeps_buckets_under_the_bot_id() {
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
            let mut owner = st.new_character("bucketowner", "Bucketowner").await;
            st.enter(&mut owner, "Bucketowner").await;
            owner.say("^create Botbucket 1 1 male");
            owner
                .wait_until(
                    |m| {
                        m.texts
                            .iter()
                            .any(|t| t.contains("Bot Created | Name: Botbucket"))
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
            owner.say("^spawn Botbucket");
            owner
                .wait_until(
                    |m| {
                        m.spawns
                            .values()
                            .any(|s| s.info.name.starts_with("Botbucket"))
                    },
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
            assert!(owner.target_name("Botbucket"));
            let buckets =
                |m: &eq_bot::Model| m.texts.iter().filter(|t| t.contains("BUCKETS ")).count();
            let last = |m: &eq_bot::Model| {
                m.texts
                    .iter()
                    .rev()
                    .find(|t| t.contains("BUCKETS "))
                    .cloned()
            };
            let ask = |owner: &eq_bot::Bot| {
                let seen = owner.with_model(buckets);
                owner.say("get");
                seen
            };
            owner.say("set");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let seen = ask(&owner);
            owner
                .wait_until(move |m| buckets(m) > seen, Duration::from_secs(10))
                .await
                .expect("the script answers");
            let first = owner.with_model(last).unwrap();
            assert!(
                first.contains("pace=slow timed=soon remaining=true expires=true none=[] none_remaining=0 reload=true owner_reload=true"),
                "{first}"
            );
            // the rows hold the bot's id, not an npc type's or a character's
            let p = st.prefix.clone();
            let rows: Vec<(u32, u32, u32)> = st
                .conn()
                .await
                .query(format!(
                    "SELECT bot_id, npc_id, character_id FROM {p}data_buckets WHERE `key` IN ('pace', 'timed')"
                ))
                .await
                .unwrap();
            assert_eq!(rows.len(), 2, "{rows:?}");
            assert!(
                rows.iter().all(|&(b, n, c)| b != 0 && n == 0 && c == 0),
                "{rows:?}"
            );
            // DeleteBucket
            owner.say("drop");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let seen = ask(&owner);
            owner
                .wait_until(move |m| buckets(m) > seen, Duration::from_secs(10))
                .await
                .expect("the script answers");
            let after = owner.with_model(last).unwrap();
            assert!(after.contains("pace= timed=soon"), "{after}");
            owner.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
