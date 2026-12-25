//! `NPC:CheckHandin`, `NPC:ReturnHandinItems`, `NPC:MerchantCloseShop` and `NPC:MerchantOpenShop` (gate G7): a hand-in
//! NPC's script takes the ration it is given (`CheckHandin` is true, nothing comes back) and sends back a flask it
//! has no use for (`CheckHandin` is false, `ReturnHandinItems` puts it on the cursor); a
//! merchant NPC is closed by a player script (`MerchantCloseShop`): the shop request is then answered with the close
//! command, and after `MerchantOpenShop` with the open command again. Runs a real stack (scratch tables); skips
//! without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const HANDIN: u32 = 1900151;
const MERCHANT: u32 = 1900152;

fn tweaks() -> Vec<String> {
    let spawn = |id: u32, x: &str| {
        vec![
            format!("INSERT INTO {{p}}spawngroup (id, name) VALUES ({id}, 'g7c{id}')"),
            format!(
                "INSERT INTO {{p}}spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"
            ),
            format!(
                "INSERT INTO {{p}}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
                 SELECT {id}, {id}, '{{short}}', 0, x + {x}, y, z, 0, 10, 0 FROM {{p}}start_zones WHERE zone_id = {{zid}} LIMIT 1"
            ),
        ]
    };
    let mut v = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1425, 3646)".to_string(),
        format!("UPDATE {{p}}items SET {TRADEABLE} WHERE id IN (1425, 3646)"),
        format!(
            "INSERT INTO {{p}}merchantlist (merchantid, slot, item, faction_required, level_required, alt_currency_cost, classes_required) VALUES ({MERCHANT}, 1, 1425, 0, 0, 0, 65535)"
        ),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, merchant_id) VALUES \
             ({HANDIN}, 'G7c_Handin', 20, 1, 1, 100, 0, 1, 0), ({MERCHANT}, 'G7c_Merchant', 20, 1, 41, 100, 0, 1, {MERCHANT})"
        ),
    ];
    v.extend(spawn(HANDIN, "3"));
    v.extend(spawn(MERCHANT, "-3"));
    v
}

fn npc_id(bot: &eq_bot::Bot, contains: &str) -> Option<u16> {
    bot.with_model(|m| {
        m.spawns
            .values()
            .find(|s| s.info.is_npc && s.info.name.contains(contains))
            .map(|s| s.info.id as u16)
    })
}

/// hand the item in `slot` to the NPC the way a RoF2 client does: onto the cursor, the trade request, the item into the
/// first trade slot, the accept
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

#[test]
fn group7c_npc_handin_and_merchant() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(tweaks(), |st| async move {
        let p = st.prefix.clone();
        // the hand-in NPC takes one ration (a table of the required counts, the items of the trade) and gives the rest
        // back; the player script closes and opens the merchant
        std::fs::write(
            global.join("global_npc.lua"),
            format!(
                "function event_trade(e)\n  if e.self:GetNPCTypeID() ~= {HANDIN} then return end\n  local id = e.trade.item1:GetID()\n  local ok = e.self:CheckHandin(e.other, {{[1425] = 1}}, {{[1425] = 1}}, {{e.trade.item1}})\n  eq.set_data('g7c:ok' .. id, tostring(ok))\n  if not ok then e.self:ReturnHandinItems(e.other) end\nend\n"
            ),
        )
        .unwrap();
        std::fs::write(
            global.join("global_player.lua"),
            format!(
                "function event_command(e)\n  local m = eq.get_entity_list():GetNPCByNPCTypeID({MERCHANT})\n  if e.command == 'g7cmc' then m:MerchantCloseShop() elseif e.command == 'g7cmo' then m:MerchantOpenShop() end\nend\n"
            ),
        )
        .unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let name = "Handbot";
        let mut bot = st.new_character("handbot", name).await;
        give(&st, name, 23, 1425, 1).await;
        give(&st, name, 24, 3646, 1).await;
        st.enter(&mut bot, name).await;
        bot.wait_until(
            |m| {
                m.spawns
                    .values()
                    .any(|s| s.info.is_npc && s.info.name.contains("Handin"))
                    && m.spawns
                        .values()
                        .any(|s| s.info.is_npc && s.info.name.contains("Merchant"))
            },
            Duration::from_secs(10),
        )
        .await
        .expect("both NPCs are up");
        let npc = u32::from(npc_id(&bot, "Handin").unwrap());
        let merchant = u32::from(npc_id(&bot, "Merchant").unwrap());
        // the ration is taken, the flask comes back with the "no need" line
        hand_in(&bot, npc, 23).await;
        hand_in(&bot, npc, 24).await;
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let mut c = st.conn().await;
        let mut bad: Vec<String> = Vec::new();
        for (id, want) in [(1425, "true"), (3646, "false")] {
            let got: Option<String> = c
                .query_first(format!(
                    "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:ok{id}'"
                ))
                .await
                .unwrap();
            if got.as_deref() != Some(want) {
                bad.push(format!(
                    "CheckHandin for item {id}: want {want} got {got:?}"
                ));
            }
        }
        // the NPC says it (GENERIC_SAY, string 1032: its name and the line) to the clients near it
        if !bot.with_model(|m| {
            m.formatted.iter().any(|(id, args)| {
                *id == 1032 && args.iter().any(|a| a.contains("I have no need for this"))
            })
        }) {
            bad.push(format!(
                "ReturnHandinItems: no \"I have no need for this\" line ({:?})",
                bot.with_model(|m| m.formatted.clone())
            ));
        }
        // the flask the script had no use for is on the cursor again (slot 33)
        if bot.with_model(|m| m.inv.get(&33).copied()) != Some(3646) {
            bad.push(format!(
                "ReturnHandinItems: the flask is not back on the cursor ({:?})",
                bot.with_model(|m| m.inv.clone())
            ));
        }
        // the merchant: open, closed, open again
        let last_command = |bot: &eq_bot::Bot| bot.with_model(|m| m.shop_commands.last().copied());
        for (cmd, want) in [(None, 1u32), (Some("#g7cmc"), 0), (Some("#g7cmo"), 1)] {
            if let Some(cmd) = cmd {
                bot.say(cmd);
                eq_bot::time::sleep(Duration::from_millis(2500)).await;
            }
            let before = bot.with_model(|m| m.shop_commands.len());
            bot.open_shop(merchant);
            bot.wait_until(
                move |m| m.shop_commands.len() > before,
                Duration::from_secs(5),
            )
            .await
            .expect("the shop request is answered");
            if last_command(&bot) != Some(want) {
                bad.push(format!(
                    "the shop request after {cmd:?} was answered with command {:?}, want {want}",
                    last_command(&bot)
                ));
            }
            bot.close_shop();
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
