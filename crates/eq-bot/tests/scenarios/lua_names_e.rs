//! questmgr.cpp: hand-ins, item collection and the item and spell events of a script. A global NPC script takes a
//! ration with `eq.handin` (true; a flask is not on its list: false) and calls `eq.send_player_handin_event`
//! (upstream's is an empty function: the script goes on); the player script counts and removes the rations of the
//! GM's bags with `eq.collect_items`; the script of item 7883 reads `eq.get_quest_item`, the script of spell 202
//! reads `eq.get_quest_spell`, and an encounter that registered a handler with `eq.register_item_event` hears
//! the item's click until `eq.unregister_item_event` takes it away. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use crate::merc_common::{dummy_type, spawn_dummy};
use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const NPC_SCRIPT: &str = r#"
function event_trade(e)
  local id = e.trade.item1:GetID()
  local ok = eq.handin({[1425] = 1})
  eq.set_data("namese:handin" .. id, tostring(ok))
  eq.send_player_handin_event()
  eq.set_data("namese:after" .. id, "1")
end
"#;

const PLAYER_SCRIPT: &str = r#"
function event_command(e)
  if e.command == "namescount" then
    eq.set_data("namese:count" .. e.args[1], tostring(eq.collect_items(1425, false)))
  elseif e.command == "namesremove" then
    eq.set_data("namese:removed", tostring(eq.collect_items(1425, true)))
  elseif e.command == "namesload" then
    eq.load_encounter("namesenc")
  elseif e.command == "namesunload" then
    eq.unload_encounter("namesenc")
  end
end
"#;

const ITEM_SCRIPT: &str = r#"
function event_item_click(e)
  local n = (tonumber(eq.get_data("namese:clicks")) or 0) + 1
  eq.set_data("namese:clicks", tostring(n))
  eq.set_data("namese:qitem", eq.get_quest_item():GetID() .. " " .. e.slot_id)
end
"#;

const SPELL_SCRIPT: &str = r#"
function event_spell_effect(e)
  eq.set_data("namese:qspell", tostring(eq.get_quest_spell():ID()))
end
"#;

const ENCOUNTER: &str = r#"
function event_encounter_load(e)
  eq.register_item_event(Event.item_click, 7883, function(ev)
    local n = (tonumber(eq.get_data("namese:enc")) or 0) + 1
    eq.set_data("namese:enc", tostring(n))
  end)
end
function event_encounter_unload(e)
  eq.unregister_item_event(Event.item_click, 7883)
end
"#;

async fn bucket(st: &Stack, key: &str) -> Option<String> {
    let p = &st.prefix;
    let mut c = st.conn().await;
    for _ in 0..40 {
        let v: Option<String> = c
            .query_first(format!(
                "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1"
            ))
            .await
            .unwrap();
        if v.is_some() {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    None
}

/// hand the item in `slot` to the NPC the way a RoF2 client does
async fn hand_in(bot: &eq_bot::Bot, npc: u32, slot: u32) {
    bot.move_item_slot(slot, 33, 0);
    let acks = bot.op_count(ops::OP_TradeRequestAck);
    bot.trade_request(npc);
    assert!(
        bot.wait_op(ops::OP_TradeRequestAck, acks, Duration::from_secs(5))
            .await,
        "the NPC acks the trade request"
    );
    bot.move_item_slot(33, 3000, 0);
    let done = bot.op_count(ops::OP_FinishTrade);
    bot.trade_accept(npc);
    assert!(
        bot.wait_op(ops::OP_FinishTrade, done, Duration::from_secs(5))
            .await,
        "the trade ends"
    );
}

fn click(bot: &eq_bot::Bot, slot: i16) {
    let mut b = Vec::new();
    for v in [0i16, 0, slot, -1, -1, 0] {
        b.extend(v.to_le_bytes());
    }
    b.extend(0u32.to_le_bytes());
    bot.send_raw(ops::OP_ItemVerifyRequest, b);
}

#[test]
fn hand_ins_collected_items_and_the_item_and_spell_of_a_script() {
    let tweaks = vec![
        dummy_type(1900094, "Dummy_NamesE"),
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1425, 3646, 7883)"
            .to_string(),
        format!("UPDATE {{p}}items SET {TRADEABLE} WHERE id IN (1425, 3646)"),
        "UPDATE {p}items SET casttime = 0 WHERE id = 7883".to_string(),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (202, 1322)"
            .to_string(),
        "UPDATE {p}spells_new SET buffdurationformula = 3, buffduration = 2 WHERE id = 202"
            .to_string(),
    ];
    run_with_quests(
        tweaks,
        &[
            ("global/global_npc.lua", NPC_SCRIPT.to_string()),
            ("global/global_player.lua", PLAYER_SCRIPT.to_string()),
            ("global/items/7883.lua", ITEM_SCRIPT.to_string()),
            ("global/spells/202.lua", SPELL_SCRIPT.to_string()),
            ("global/encounters/namesenc.lua", ENCOUNTER.to_string()),
        ],
        |st| async move {
            let name = "Namesegm";
            let mut gm = st.new_gm("namesegm", name).await;
            give(&st, name, 23, 1425, 1).await;
            give(&st, name, 24, 3646, 1).await;
            give(&st, name, 26, 1425, 1).await;
            give(&st, name, 27, 1425, 1).await;
            give(&st, name, 28, 7883, 5).await;
            st.enter(&mut gm, name).await;
            let dummy = spawn_dummy(&mut gm, 1900094, "Dummy_NamesE").await;
            gm.target_id(u16::from(dummy));
            tokio::time::sleep(Duration::from_secs(1)).await;
            // the ration is taken by eq.handin, the flask is not on its list; the script goes on after
            // eq.send_player_handin_event both times
            hand_in(&gm, u32::from(dummy), 23).await;
            assert_eq!(
                bucket(&st, "namese:handin1425").await.as_deref(),
                Some("true")
            );
            assert_eq!(bucket(&st, "namese:after1425").await.as_deref(), Some("1"));
            hand_in(&gm, u32::from(dummy), 24).await;
            assert_eq!(
                bucket(&st, "namese:handin3646").await.as_deref(),
                Some("false")
            );
            assert_eq!(bucket(&st, "namese:after3646").await.as_deref(), Some("1"));
            // the two rations left in the bags are counted, removed (the count is what was there), and gone
            gm.say("#namescount 1");
            let before = bucket(&st, "namese:count1").await.expect("the first count");
            gm.say("#namesremove");
            let removed = bucket(&st, "namese:removed").await.expect("the removal");
            assert_eq!(before, removed, "the removal reports the count it took");
            assert_eq!(before, "2", "the two rations in the bags");
            tokio::time::sleep(Duration::from_secs(1)).await;
            gm.say("#namescount 2");
            assert_eq!(bucket(&st, "namese:count2").await.as_deref(), Some("0"));
            // the item click: the script of the item reads the clicked item; an encounter that registered a
            // handler hears it until it unloads
            gm.say("#namesload");
            tokio::time::sleep(Duration::from_secs(2)).await;
            click(&gm, 28);
            assert_eq!(
                bucket(&st, "namese:qitem").await.as_deref(),
                Some("7883 28")
            );
            assert_eq!(bucket(&st, "namese:enc").await.as_deref(), Some("1"));
            tokio::time::sleep(Duration::from_secs(4)).await;
            gm.say("#namesunload");
            tokio::time::sleep(Duration::from_secs(2)).await;
            click(&gm, 28);
            let mut clicks = None;
            for _ in 0..40 {
                clicks = bucket(&st, "namese:clicks").await;
                if clicks.as_deref() == Some("2") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            assert_eq!(
                clicks.as_deref(),
                Some("2"),
                "the second click reaches the item's script"
            );
            assert_eq!(
                bucket(&st, "namese:enc").await.as_deref(),
                Some("1"),
                "the unloaded encounter hears nothing"
            );
            // the spell script reads its spell
            let me = gm.with_model(|m| m.me.id);
            gm.target_id(me);
            tokio::time::sleep(Duration::from_millis(800)).await;
            gm.say("#castspell 202");
            assert_eq!(bucket(&st, "namese:qspell").await.as_deref(), Some("202"));
            gm.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
