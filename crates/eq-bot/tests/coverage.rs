//! End-to-end bot scenarios for systems that otherwise only have unit tests (item use, drop and pickup,
//! training, merchants, ...). Each scenario boots nothing itself: `common::run` brings up login, world and
//! a dynamic zone on loopback with scratch tables, as full_flow does, and skips without EQEMU_SERVER_DIR.
//! Run them with `cargo test -p eq-bot --test coverage -- --nocapture`.

#[allow(dead_code, unused_imports)]
mod common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

/// A merchant (class 41, list 1900001: a ration, a flask) and a guildmaster of the character's class,
/// both spawned next to the start point.
fn merchant_and_trainer() -> Vec<String> {
    let spawn = |id: u32, npc: u32, x: &str| {
        vec![
            format!("INSERT INTO {{p}}spawngroup (id, name) VALUES ({id}, 'cov{id}')"),
            format!(
                "INSERT INTO {{p}}spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {npc}, 100)"
            ),
            format!(
                "INSERT INTO {{p}}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
                 SELECT {id}, {id}, '{{short}}', 0, x + {x}, y, z, 0, 10, 0 FROM {{p}}start_zones WHERE zone_id = {{zid}} LIMIT 1"
            ),
        ]
    };
    let mut v = vec![
        "INSERT INTO {p}merchantlist (merchantid, slot, item, faction_required, level_required, alt_currency_cost, classes_required) VALUES \
         (1900001, 1, 1425, 0, 0, 0, 65535), (1900001, 2, 3646, 0, 0, 0, 65535)"
            .to_string(),
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1425, 3646)".to_string(),
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, merchant_id) VALUES \
         (1900001, 'Merchant_Cov', 20, 1, 41, 100, 0, 1, 1900001), (1900002, 'Trainer_Cov', 50, 1, {gm}, 100, 0, 1, 0)"
            .to_string(),
    ];
    v.extend(spawn(1900001, 1900001, "3"));
    v.extend(spawn(1900002, 1900002, "-3"));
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

#[test]
fn group1_items_and_merchants() {
    run_with(merchant_and_trainer(), |st| async move {
        // ---- item right-click: a clicky (OP_ItemVerifyReply, then the cast), food and drink (OP_Consume)
        let name = "Itemuser";
        let mut bot = st.new_character("itemuser", name).await;
        give(&st, name, 23, 1425, 5).await; // Tundrabear Sandwich x5
        give(&st, name, 24, 3646, 5).await; // Flask of Sweetwater x5
        give(&st, name, 25, 2300, 1).await; // Journeyman's Boots (clicky, instant self buff)
        give(&st, name, 27, 1425, 1).await; // one more ration, to move around
        {
            let mut c = st.conn().await;
            c.query_drop(format!(
                "UPDATE {}character_data SET hunger_level = 10, thirst_level = 10 WHERE name = '{name}'",
                st.prefix
            ))
            .await
            .unwrap();
        }
        st.enter(&mut bot, name).await;
        let mut ev = bot.events();
        let _ = &mut ev;

        // pick the bread up (slot 27 to the cursor), put it down in slot 28, pick them up and destroy them
        for (from, to) in [((0, 27), (0, 33)), ((0, 33), (0, 28))] {
            let since = bot.packets_seen();
            bot.move_item(from, to, 1);
            tokio::time::sleep(Duration::from_millis(400)).await;
            assert!(bot.packets_seen() >= since, "still connected after a move");
        }
        let since = bot.op_count(ops::OP_ItemVerifyReply);
        let mut req = main_slot(25);
        req.extend(0u32.to_le_bytes());
        bot.send_raw(ops::OP_ItemVerifyRequest, req);
        assert!(
            bot.wait_op(ops::OP_ItemVerifyReply, since, Duration::from_secs(5))
                .await,
            "OP_ItemVerifyReply for the clicky"
        );

        for (slot, ty) in [(23u32, 1u8), (24, 2)] {
            let since = bot.op_count(ops::OP_Stamina);
            // RoF2::Consume_Struct: slot, auto_consumed, type, unknown
            let mut b = main_slot(slot as i16);
            b.extend(0u32.to_le_bytes());
            b.extend(u32::from(ty).to_le_bytes());
            b.extend(0u32.to_le_bytes());
            bot.send_raw(ops::OP_Consume, b);
            assert!(
                bot.wait_op(ops::OP_Stamina, since, Duration::from_secs(5))
                    .await,
                "OP_Stamina after consuming type {ty}"
            );
        }
        bot.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let mut c = st.conn().await;
        let left: Vec<(u32, u32)> = c
            .query(format!(
                "SELECT slot_id, charges FROM {}inventory WHERE slot_id IN (23, 24) ORDER BY slot_id",
                st.prefix
            ))
            .await
            .unwrap();
        assert_eq!(left, vec![(23, 4), (24, 4)], "one of each was consumed");
        let bread: Vec<u32> = c
            .query(format!(
                "SELECT slot_id FROM {}inventory WHERE item_id = 1425 AND slot_id >= 27 ORDER BY slot_id",
                st.prefix
            ))
            .await
            .unwrap();
        assert_eq!(
            bread,
            vec![28],
            "the ration moved from slot 27 to 28 through the cursor"
        );
        drop(bot);
        tokio::time::sleep(Duration::from_secs(1)).await;

        // ---- guildmaster training window, merchant buy and sell
        let name = "Shopper";
        let mut bot = st.new_character("shopper", name).await;
        // no starting items: the ration lands in the first general slot
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')",
            p = st.prefix
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}character_currency (id, platinum) SELECT id, 50 FROM {p}character_data WHERE name = '{name}'",
            p = st.prefix
        ))
        .await
        .unwrap();
        st.enter(&mut bot, name).await;
        bot.wait_until(
            |m| m.spawns.values().any(|s| s.info.name.contains("Merchant")),
            Duration::from_secs(15),
        )
        .await
        .expect("the merchant spawned");
        let trainer = npc_id(&bot, "Trainer").expect("the trainer");
        let merchant = npc_id(&bot, "Merchant").expect("the merchant");

        bot.with_model(|m| {
            let t = &m.spawns[&trainer];
            eprintln!(
                "trainer {} class {} at {:?}; me class {} at ({}, {}, {})",
                t.info.name,
                t.info.class,
                (t.info.x, t.info.y, t.info.z),
                m.me.class,
                m.me.x,
                m.me.y,
                m.me.z
            );
        });
        // the training window: OP_GMTraining for the guildmaster is answered with the skill caps
        let since = bot.op_count(ops::OP_GMTraining);
        let mut req = vec![0u8; 448];
        req[0..4].copy_from_slice(&u32::from(trainer).to_le_bytes());
        req[4..8].copy_from_slice(&u32::from(bot.with_model(|m| m.me.id)).to_le_bytes());
        bot.send_raw(ops::OP_GMTraining, req.clone());
        assert!(
            bot.wait_op(ops::OP_GMTraining, since, Duration::from_secs(5))
                .await,
            "the guildmaster answers OP_GMTraining"
        );
        // a merchant is not a guildmaster: no answer
        let since = bot.op_count(ops::OP_GMTraining);
        req[0..4].copy_from_slice(&u32::from(merchant).to_le_bytes());
        bot.send_raw(ops::OP_GMTraining, req);
        assert!(
            !bot.wait_op(ops::OP_GMTraining, since, Duration::from_secs(1))
                .await,
            "a merchant does not train"
        );
        let mut end = vec![0u8; 8];
        end[0..4].copy_from_slice(&u32::from(trainer).to_le_bytes());
        bot.send_raw(ops::OP_GMEndTraining, end);

        // buy a ration (merchant slot 1) and sell it back
        bot.target_id(merchant);
        let since = bot.op_count(ops::OP_ShopRequest);
        bot.open_shop(u32::from(merchant));
        assert!(
            bot.wait_op(ops::OP_ShopRequest, since, Duration::from_secs(5))
                .await,
            "the merchant window opens"
        );
        let since = bot.op_count(ops::OP_ShopPlayerBuy);
        bot.buy_item(u32::from(merchant), 1);
        assert!(
            bot.wait_op(ops::OP_ShopPlayerBuy, since, Duration::from_secs(5))
                .await,
            "OP_ShopPlayerBuy answers the purchase"
        );
        let since = bot.op_count(ops::OP_ShopPlayerSell);
        bot.sell_item(u32::from(merchant), 23);
        assert!(
            bot.wait_op(ops::OP_ShopPlayerSell, since, Duration::from_secs(5))
                .await,
            "OP_ShopPlayerSell answers the sale"
        );
        bot.close_shop();
        bot.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let held: Vec<u32> = c
            .query(format!(
                "SELECT item_id FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}') AND slot_id = 23",
                p = st.prefix
            ))
            .await
            .unwrap();
        assert!(held.is_empty(), "the ration was sold back: {held:?}");
        drop(bot);
        tokio::time::sleep(Duration::from_secs(1)).await;

        // ---- a full inventory: the purchase is refused with the no-room line
        let name = "Hoarder";
        let mut bot = st.new_character("hoarder", name).await;
        for slot in 23..=32 {
            give(&st, name, slot, 2300, 1).await; // ten pairs of boots: every general slot is taken
        }
        c.query_drop(format!(
            "REPLACE INTO {p}character_currency (id, platinum) SELECT id, 50 FROM {p}character_data WHERE name = '{name}'",
            p = st.prefix
        ))
        .await
        .unwrap();
        st.enter(&mut bot, name).await;
        bot.wait_until(
            |m| m.spawns.values().any(|s| s.info.name.contains("Merchant")),
            Duration::from_secs(15),
        )
        .await
        .expect("the merchant spawned");
        let merchant = npc_id(&bot, "Merchant").expect("the merchant");
        bot.target_id(merchant);
        let since = bot.op_count(ops::OP_ShopRequest);
        bot.open_shop(u32::from(merchant));
        assert!(
            bot.wait_op(ops::OP_ShopRequest, since, Duration::from_secs(5))
                .await,
            "the merchant window opens"
        );
        // every general slot is taken: the first purchase lands on the cursor, as upstream (FindFreeSlot
        // tries the cursor), the second finds no room and costs nothing
        let buys = bot.op_count(ops::OP_ShopPlayerBuy);
        bot.buy_item(u32::from(merchant), 2);
        assert!(
            bot.wait_op(ops::OP_ShopPlayerBuy, buys, Duration::from_secs(5))
                .await,
            "the first purchase is delivered to the cursor"
        );
        let n0 = bot.with_model(|m| m.texts.len());
        let buys = bot.op_count(ops::OP_ShopPlayerBuy);
        bot.buy_item(u32::from(merchant), 2);
        tokio::time::sleep(Duration::from_secs(2)).await;
        let said = bot.with_model(|m| m.texts[n0..].to_vec());
        assert!(
            said.iter().any(|t| t.contains("do not have room")),
            "no-room line expected, got {said:?}"
        );
        assert_eq!(
            bot.op_count(ops::OP_ShopPlayerBuy),
            buys,
            "a refused purchase is not answered"
        );
        bot.close_shop();
        bot.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let cursor: Vec<(u32, u32)> = c
            .query(format!(
                "SELECT item_id, charges FROM {p}inventory WHERE slot_id = 33 AND character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')",
                p = st.prefix
            ))
            .await
            .unwrap();
        assert_eq!(cursor, vec![(3646, 1)], "exactly one flask, on the cursor");
    });
}

/// Put a `\0`-padded string in a fixed field of a packet.
fn put(b: &mut [u8], at: usize, len: usize, s: &str) {
    let n = s.len().min(len - 1);
    b[at..at + n].copy_from_slice(&s.as_bytes()[..n]);
}

#[test]
fn group2_guild_and_bazaar() {
    run_with(
        vec![
            "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Guild:PlayerCreationAllowed', 'true')"
                .to_string(),
        ],
        |st| async move {
            // ---- a guild: two bots, create, invite, accept, promote, message of the day
            let (lead, mem) = ("Guildlead", "Guildmem");
            let mut a = st.new_character("guildlead", lead).await;
            let mut b = st.new_character("guildmem", mem).await;
            st.enter(&mut a, lead).await;
            st.enter(&mut b, mem).await;
            let mut c = st.conn().await;
            let p = st.prefix.clone();

            // a name with a digit is refused, a plain one creates the guild
            a.send_raw(ops::OP_GuildCreate, b"Bad Guild 9\0".to_vec());
            tokio::time::sleep(Duration::from_millis(500)).await;
            let n: Option<u32> = c
                .query_first(format!("SELECT COUNT(*) FROM {p}guilds"))
                .await
                .unwrap();
            assert_eq!(n, Some(0), "a guild name with a digit is refused");
            a.send_raw(ops::OP_GuildCreate, b"Bot Guild\0".to_vec());
            let mut gid = 0u32;
            for _ in 0..20 {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let g: Option<u32> = c
                    .query_first(format!("SELECT id FROM {p}guilds WHERE name = 'Bot Guild'"))
                    .await
                    .unwrap();
                if let Some(g) = g {
                    gid = g;
                    break;
                }
            }
            assert!(gid != 0, "the guild was created");
            let rank: Option<u32> = c
                .query_first(format!(
                    "SELECT rank FROM {p}guild_members WHERE char_id = (SELECT id FROM {p}character_data WHERE name = '{lead}')"
                ))
                .await
                .unwrap();
            assert_eq!(rank, Some(1), "the creator is the leader");

            // invite: the member is asked, accepts and joins as a member
            let since = b.op_count(ops::OP_GuildInvite);
            let mut inv = vec![0u8; 136];
            put(&mut inv, 0, 64, mem);
            put(&mut inv, 64, 64, lead);
            a.send_raw(ops::OP_GuildInvite, inv);
            assert!(
                b.wait_op(ops::OP_GuildInvite, since, Duration::from_secs(5)).await,
                "the invited member gets OP_GuildInvite"
            );
            let mut acc = vec![0u8; 136];
            put(&mut acc, 0, 64, lead);
            put(&mut acc, 64, 64, mem);
            acc[128..132].copy_from_slice(&0u32.to_le_bytes());
            acc[132..136].copy_from_slice(&gid.to_le_bytes());
            b.send_raw(ops::OP_GuildInviteAccept, acc);
            let mut joined = None;
            for _ in 0..20 {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let r: Option<u32> = c
                    .query_first(format!(
                        "SELECT rank FROM {p}guild_members WHERE char_id = (SELECT id FROM {p}character_data WHERE name = '{mem}')"
                    ))
                    .await
                    .unwrap();
                if r.is_some() {
                    joined = r;
                    break;
                }
            }
            assert_eq!(joined, Some(8), "the member joined at the recruit rank");

            // a member may not promote: the leader may
            let mut promote = vec![0u8; 136];
            put(&mut promote, 0, 64, lead);
            put(&mut promote, 64, 64, mem);
            promote[132..136].copy_from_slice(&3u32.to_le_bytes());
            b.send_raw(ops::OP_GuildPromote, promote);
            tokio::time::sleep(Duration::from_secs(1)).await;
            let r: Option<u32> = c
                .query_first(format!(
                    "SELECT rank FROM {p}guild_members WHERE char_id = (SELECT id FROM {p}character_data WHERE name = '{lead}')"
                ))
                .await
                .unwrap();
            assert_eq!(r, Some(1), "a member cannot change the leader's rank");
            let mut promote = vec![0u8; 136];
            put(&mut promote, 0, 64, mem);
            put(&mut promote, 64, 64, lead);
            promote[132..136].copy_from_slice(&3u32.to_le_bytes());
            a.send_raw(ops::OP_GuildPromote, promote);
            let mut now = None;
            for _ in 0..20 {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let r: Option<u32> = c
                    .query_first(format!(
                        "SELECT rank FROM {p}guild_members WHERE char_id = (SELECT id FROM {p}character_data WHERE name = '{mem}')"
                    ))
                    .await
                    .unwrap();
                if r == Some(3) {
                    now = r;
                    break;
                }
            }
            assert_eq!(now, Some(3), "the leader promoted the member to officer");

            // the message of the day: the leader sets it, the guild is told, it is stored
            let since = b.op_count(ops::OP_GuildMOTD);
            let mut motd = vec![0u8; 648];
            put(&mut motd, 4, 64, lead);
            put(&mut motd, 68, 64, lead);
            put(&mut motd, 136, 512, "Hello from the bots");
            a.send_raw(ops::OP_SetGuildMOTD, motd);
            assert!(
                b.wait_op(ops::OP_GuildMOTD, since, Duration::from_secs(5)).await,
                "the member is sent the new message of the day"
            );
            let stored: Option<String> = c
                .query_first(format!("SELECT motd FROM {p}guilds WHERE id = {gid}"))
                .await
                .unwrap();
            assert_eq!(stored.as_deref(), Some("Hello from the bots"));
        },
    );
}
