//! lua_bot.cpp: a bot script puts items on its bot (`Bot:AddBotItem`, `Bot:AddItem`), reads what the bot wears (the
//! `Inventory` calls of `Bot::GetInv`: `CountBotItem`, `HasBotItem`, `GetBotItemIDBySlot`, `GetItemIDAt`,
//! `GetAugmentIDAt`, `GetAugmentIDsBySlotID`, `GetItemAt`, `GetBotItem`, `GetAugmentAt`, `HasItemEquippedByID`,
//! `CountItemEquippedByID`, `HasAugmentEquippedByID`, `CountAugmentEquippedByID`, `GetRawItemAC`) and takes an item
//! off (`Bot:RemoveBotItem`). Mithril Helm (1112, AC 35) with a Minor Stone of Power (32940) in its first socket goes
//! in the head slot (2), Mithril Studded Skullcap (1080, AC 6) in the chest slot (17) by `AddItem`. Skips without
//! EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;

const SCRIPT: &str = r#"
function event_say(e)
  local b = e.self
  if e.message == "put" then
    b:AddBotItem(2, 1112, 1, false, 32940)
    b:AddItem({item_id = 1080, charges = 1, slot_id = 17})
  elseif e.message == "look" then
    local head = b:GetItemAt(2)
    local aug = b:GetAugmentAt(2, 0)
    local ids = b:GetAugmentIDsBySlotID(2)
    b:OwnerMessage(string.format("LOOK count=%d has=%d slot=%d at=%d aug=%d augs=%s,%s item=%d botitem=%d augitem=%d helm=%s stone=%s countworn=%d countaug=%d ac=%d none=%d none_inst=%s",
      b:CountBotItem(1112), b:HasBotItem(1080), b:GetBotItemIDBySlot(2), b:GetItemIDAt(17), b:GetAugmentIDAt(2, 0),
      tostring(ids[1]), tostring(ids[2]), head:GetID(), b:GetBotItem(17):GetID(), aug:GetID(),
      tostring(b:HasItemEquippedByID(1112)), tostring(b:HasAugmentEquippedByID(32940)),
      b:CountItemEquippedByID(1080), b:CountAugmentEquippedByID(32940), b:GetRawItemAC(),
      b:HasBotItem(99999), tostring(b:GetItemAt(5):GetID() == 0)))
  elseif e.message == "take" then
    b:RemoveBotItem(1112)
  end
end
"#;

#[test]
fn a_bot_script_equips_reads_and_unequips_its_bot() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    // the items the script puts on the bot
    tweaks.push(
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1112, 1080, 32940)"
            .to_string(),
    );
    run_with_quests(
        tweaks,
        &[("global/global_bot.lua", SCRIPT.to_string())],
        |st| async move {
            let mut owner = st.new_character("itemowner", "Itemowner").await;
            st.enter(&mut owner, "Itemowner").await;
            owner.say("^create Botlua 1 1 male");
            owner
                .wait_until(
                    |m| {
                        m.texts
                            .iter()
                            .any(|t| t.contains("Bot Created | Name: Botlua"))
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
            owner.say("^spawn Botlua");
            owner
                .wait_until(
                    |m| m.spawns.values().any(|s| s.info.name.starts_with("Botlua")),
                    Duration::from_secs(10),
                )
                .await
                .expect("the bot is in the zone");
            assert!(owner.target_name("Botlua"));
            let look = |owner: &eq_bot::Bot| {
                owner.say("look");
            };
            let last =
                |m: &eq_bot::Model| m.texts.iter().rev().find(|t| t.contains("LOOK ")).cloned();
            // nothing is worn
            let seen = owner.with_model(|m| m.texts.iter().filter(|t| t.contains("LOOK ")).count());
            look(&owner);
            owner
                .wait_until(
                    move |m| m.texts.iter().filter(|t| t.contains("LOOK ")).count() > seen,
                    Duration::from_secs(10),
                )
                .await
                .expect("the script answers");
            let empty = owner.with_model(last).unwrap();
            assert!(
                empty.contains("count=0 has=-1 slot=0 at=-1 aug=-1 augs=nil,nil item=0 botitem=0 augitem=0 helm=false stone=false countworn=0 countaug=0")
                    && empty.contains("none=-1 none_inst=true"),
                "{empty}"
            );
            // put the items on
            owner.say("put");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let seen = owner.with_model(|m| m.texts.iter().filter(|t| t.contains("LOOK ")).count());
            look(&owner);
            owner
                .wait_until(
                    move |m| m.texts.iter().filter(|t| t.contains("LOOK ")).count() > seen,
                    Duration::from_secs(10),
                )
                .await
                .expect("the script answers");
            let worn = owner.with_model(last).unwrap();
            assert!(
                worn.contains("count=1 has=17 slot=1112 at=1080 aug=32940 augs=32940,0 item=1112 botitem=1080 augitem=32940 helm=true stone=true countworn=1 countaug=1 ac=41")
                    && worn.contains("none=-1 none_inst=true"),
                "{worn}"
            );
            // take the helm off
            owner.say("take");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let seen = owner.with_model(|m| m.texts.iter().filter(|t| t.contains("LOOK ")).count());
            look(&owner);
            owner
                .wait_until(
                    move |m| m.texts.iter().filter(|t| t.contains("LOOK ")).count() > seen,
                    Duration::from_secs(10),
                )
                .await
                .expect("the script answers");
            let after = owner.with_model(last).unwrap();
            assert!(
                after.contains("count=0 has=17 slot=0 at=1080 aug=-1 augs=nil,nil item=0 botitem=1080 augitem=0 helm=false stone=false countworn=1 countaug=0 ac=6"),
                "{after}"
            );
            owner.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
