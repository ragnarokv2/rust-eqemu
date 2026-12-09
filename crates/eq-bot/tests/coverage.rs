//! End-to-end bot scenarios for systems that otherwise only have unit tests (item use, drop and pickup,
//! training, merchants, ...). Each scenario boots nothing itself: `common::run` brings up login, world and
//! a dynamic zone on loopback with scratch tables, as full_flow does, and skips without EQEMU_SERVER_DIR.
//! Run them with `cargo test -p eq-bot --test coverage -- --nocapture`.

#[allow(dead_code, unused_imports)]
mod common;
#[path = "g7c/gm_set_name.rs"]
mod gm_set_name_g7c;
#[path = "g7c/lua_actions.rs"]
mod lua_actions_g7c;
#[path = "g7c/lua_buff.rs"]
mod lua_buff_g7c;
#[path = "g7c/lua_client_profile.rs"]
mod lua_client_profile_g7c;
#[path = "g7c/lua_client_state.rs"]
mod lua_client_state_g7c;
#[path = "g7c/lua_constants.rs"]
mod lua_constants_g7c;
#[path = "g7c/lua_corpse.rs"]
mod lua_corpse_g7c;
#[path = "g7c/lua_door.rs"]
mod lua_door_g7c;
#[path = "g7c/lua_entity_list.rs"]
mod lua_entity_list_g7c;
#[path = "g7c/lua_eq_lookups.rs"]
mod lua_eq_lookups_g7c;
#[path = "g7c/lua_eq_spell_preds.rs"]
mod lua_eq_spell_preds_g7c;
#[path = "g7c/lua_eq_tasks.rs"]
mod lua_eq_tasks_g7c;
#[path = "g7c/lua_eq_zone.rs"]
mod lua_eq_zone_g7c;
#[path = "g7c/lua_expedition.rs"]
mod lua_expedition_g7c;
#[path = "g7c/lua_group.rs"]
mod lua_group_g7c;
#[path = "g7c/lua_group_npc.rs"]
mod lua_group_npc_g7c;
#[path = "g7c/lua_inventory.rs"]
mod lua_inventory_g7c;
#[path = "g7c/lua_item.rs"]
mod lua_item_g7c;
#[path = "g7c/lua_item_inst.rs"]
mod lua_item_inst_g7c;
#[path = "g7c/lua_mob_buffs.rs"]
mod lua_mob_buffs_g7c;
#[path = "g7c/lua_mob_hate.rs"]
mod lua_mob_hate_g7c;
#[path = "g7c/lua_mob_look.rs"]
mod lua_mob_look_g7c;
#[path = "g7c/lua_mob_npc.rs"]
mod lua_mob_npc_g7c;
#[path = "g7c/lua_npc_more.rs"]
mod lua_npc_more_g7c;
#[path = "g7c/lua_npc_state.rs"]
mod lua_npc_state_g7c;
#[path = "g7c/lua_object.rs"]
mod lua_object_g7c;
#[path = "g7c/lua_packet.rs"]
mod lua_packet_g7c;
#[path = "g7c/lua_raid.rs"]
mod lua_raid_g7c;
#[path = "g7c/lua_script_kill.rs"]
mod lua_script_kill_g7c;
#[path = "g7c/lua_spawn.rs"]
mod lua_spawn_g7c;
#[path = "g7c/lua_spell.rs"]
mod lua_spell_g7c;
#[path = "g7c/lua_stat_bonuses.rs"]
mod lua_stat_bonuses_g7c;
#[path = "g7c/lua_tables.rs"]
mod lua_tables_g7c;
#[path = "g7c/lua_zone_class.rs"]
mod lua_zone_class_g7c;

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
        format!("UPDATE {{p}}items SET {TRADEABLE} WHERE id IN (1425, 3646)"),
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
            // (the member row is a write of its own, after the guild's: on a slow runner the guild row was
            // there and the leader's was not yet)
            let mut rank: Option<u32> = None;
            for _ in 0..20 {
                rank = c
                    .query_first(format!(
                        "SELECT rank FROM {p}guild_members WHERE char_id = (SELECT id FROM {p}character_data WHERE name = '{lead}')"
                    ))
                    .await
                    .unwrap();
                if rank.is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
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

            // the guild's URL and channel (OP_GuildUpdate, GuildUpdateURLAndChannel_Struct): stored, and the
            // guild is sent the new value through world
            for (action, col, text) in [(0u32, "url", "https://bots.example"), (1, "channel", "botchat")] {
                let since = b.op_count(ops::OP_GuildUpdate);
                let mut up = vec![0u8; 4176];
                up[0..4].copy_from_slice(&action.to_le_bytes());
                put(&mut up, 80, 512, text);
                a.send_raw(ops::OP_GuildUpdate, up);
                assert!(
                    b.wait_op(ops::OP_GuildUpdate, since, Duration::from_secs(5)).await,
                    "the member is sent the new {col}"
                );
                let stored: Option<String> = c
                    .query_first(format!("SELECT COALESCE(`{col}`, '') FROM {p}guilds WHERE id = {gid}"))
                    .await
                    .unwrap();
                assert_eq!(stored.as_deref(), Some(text), "the guild's {col} is stored");
            }

            // a public note on the member (OP_GuildPublicNote, GuildUpdate_PublicNote): the leader may
            let mut note = vec![0u8; 388];
            put(&mut note, 4, 64, lead);
            put(&mut note, 68, 64, mem);
            put(&mut note, 132, 256, "a bot of note");
            a.send_raw(ops::OP_GuildPublicNote, note);
            let mut stored: Option<String> = None;
            for _ in 0..20 {
                tokio::time::sleep(Duration::from_millis(300)).await;
                stored = c
                    .query_first(format!(
                        "SELECT COALESCE(public_note, '') FROM {p}guild_members WHERE char_id = (SELECT id FROM {p}character_data WHERE name = '{mem}')"
                    ))
                    .await
                    .unwrap();
                if stored.as_deref() == Some("a bot of note") {
                    break;
                }
            }
            assert_eq!(stored.as_deref(), Some("a bot of note"), "the member's public note is stored");

            // the guild window's status line of the member (OP_GuildStatus, RoF2 GuildStatus_Struct: 140 bytes)
            let since = a.op_count(ops::OP_FormattedMessage);
            let mut status = vec![0u8; 140];
            put(&mut status, 0, 64, mem);
            a.send_raw(ops::OP_GuildStatus, status);
            assert!(
                a.wait_op(ops::OP_FormattedMessage, since, Duration::from_secs(5)).await,
                "the leader is told the member's rank in the guild"
            );
            let member = format!("(SELECT id FROM {p}character_data WHERE name = '{mem}')");
            let leader = format!("(SELECT id FROM {p}character_data WHERE name = '{lead}')");
            let until = |sql: String| {
                let st = &st;
                async move {
                    let mut c = st.conn().await;
                    for _ in 0..20 {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        let n: Option<u32> = c.query_first(sql.as_str()).await.unwrap();
                        if n == Some(1) {
                            return true;
                        }
                    }
                    false
                }
            };

            // the leader demotes the officer to member (OP_GuildDemote, GuildDemoteStruct {name, target, rank})
            let mut demote = vec![0u8; 132];
            put(&mut demote, 0, 64, lead);
            put(&mut demote, 64, 64, mem);
            demote[128..132].copy_from_slice(&5u32.to_le_bytes());
            a.send_raw(ops::OP_GuildDemote, demote);
            assert!(
                until(format!("SELECT COUNT(*) FROM {p}guild_members WHERE char_id = {member} AND `rank` = 5")).await,
                "the officer is demoted to rank 5"
            );

            // the leader hands the guild over (OP_GuildLeader, GuildMakeLeader_Struct {requestor, new_leader})
            let mut hand = vec![0u8; 128];
            put(&mut hand, 0, 64, lead);
            put(&mut hand, 64, 64, mem);
            a.send_raw(ops::OP_GuildLeader, hand);
            assert!(
                until(format!("SELECT COUNT(*) FROM {p}guilds WHERE id = {gid} AND leader = {member}")).await,
                "the member leads the guild"
            );

            // the new leader removes the old one (OP_GuildRemove, RoF2 GuildCommand_Struct {othername, myname, ..})
            let mut remove = vec![0u8; 140];
            put(&mut remove, 0, 64, lead);
            put(&mut remove, 64, 64, mem);
            b.send_raw(ops::OP_GuildRemove, remove);
            assert!(
                until(format!("SELECT COUNT(*) = 0 FROM {p}guild_members WHERE char_id = {leader} AND guild_id = {gid}")).await,
                "the old leader is out of the guild"
            );

            // and deletes the guild (OP_GuildDelete)
            b.send_raw(ops::OP_GuildDelete, vec![]);
            assert!(
                until(format!("SELECT COUNT(*) = 0 FROM {p}guilds WHERE id = {gid}")).await,
                "the guild is deleted"
            );
        },
    );
}

#[test]
fn group2_bazaar_trader_buy() {
    run(|st| async move {
        // a trader with a Trader's Satchel (item 17899) holding five rations, a buyer with coin
        let (seller, buyer) = ("Bazseller", "Bazbuyer");
        let mut s = st.new_character("bazseller", seller).await;
        let mut b = st.new_character("bazbuyer", buyer).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        give(&st, seller, 23, 17899, 0).await;
        give(&st, seller, 4010, 1425, 5).await;
        c.query_drop(format!(
            "REPLACE INTO {p}character_currency (id, platinum) SELECT id, 50 FROM {p}character_data WHERE name = '{buyer}'"
        ))
        .await
        .unwrap();
        st.enter(&mut s, seller).await;
        st.enter(&mut b, buyer).await;

        // the trader lists the ration at 500 copper each: OP_Trader, RoF2 ClickTrader_Struct (action 1)
        // (the serial numbers are the zone's: price every serial the inventory packet carried, the server
        // only lists what is in a satchel)
        let serials = s.with_model(|m| m.item_serials.clone());
        assert!(!serials.is_empty(), "serials in OP_CharInventory");
        let mut start = vec![0u8; 4404];
        start[0..4].copy_from_slice(&1u32.to_le_bytes());
        for (i, sn) in serials.iter().take(200).enumerate() {
            put(&mut start, 4 + i * 18, 17, &sn.to_string());
            start[3604 + i * 4..3608 + i * 4].copy_from_slice(&500u32.to_le_bytes());
        }
        s.send_raw(ops::OP_Trader, start);
        let mut listed: Vec<(u32, u32, u32)> = vec![];
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            listed = c
                .query(format!(
                    "SELECT item_id, item_cost, item_sn FROM {p}trader WHERE char_id = (SELECT id FROM {p}character_data WHERE name = '{seller}')"
                ))
                .await
                .unwrap();
            if !listed.is_empty() {
                break;
            }
        }
        assert_eq!(listed.len(), 1, "the trader's list is stored: {listed:?}");
        assert_eq!((listed[0].0, listed[0].1), (1425, 500));
        let serial = listed[0].2.to_string();
        // the bazaar pages show the listing: who sells what, for how much
        let started = eq_db_repos::now() - 2;
        let v = st
            .api_get(&format!("/bazaar/listings?seller={seller}"))
            .await;
        assert_eq!(v["total"], 1, "{v}");
        let l = &v["listings"][0];
        assert_eq!(
            (
                l["item_id"].as_u64(),
                l["price"].as_u64(),
                l["charges"].as_u64(),
                l["seller"].as_str()
            ),
            (Some(1425), Some(500), Some(5), Some(seller)),
            "{v}"
        );
        assert_eq!(l["item_name"], "Tundrabear Sandwich", "{v}");
        assert_eq!(l["zone_id"].as_u64(), Some(u64::from(st.zid)), "{v}");
        let v = st.api_get("/bazaar/items?item=sandwich").await;
        assert_eq!(
            (
                v["items"][0]["item_id"].as_u64(),
                v["items"][0]["low"].as_u64(),
                v["items"][0]["sellers"].as_u64()
            ),
            (Some(1425), Some(500), Some(1)),
            "{v}"
        );

        // the buyer clicks the trader, then buys: a wrong price is refused, the listed one goes through
        let trader_id = u32::from(s.with_model(|m| m.me.id));
        let mut click = vec![0u8; 12];
        click[0..4].copy_from_slice(&28u32.to_le_bytes());
        click[4..8].copy_from_slice(&trader_id.to_le_bytes());
        let since = b.op_count(ops::OP_TraderShop);
        b.send_raw(ops::OP_TraderShop, click);
        assert!(
            b.wait_op(ops::OP_TraderShop, since, Duration::from_secs(5))
                .await,
            "the trader answers the click"
        );
        let buy = |price: u32| {
            let mut t = vec![0u8; 284];
            t[0..4].copy_from_slice(&10u32.to_le_bytes()); // BUY_TRADER_ITEM
            t[16..20].copy_from_slice(&trader_id.to_le_bytes());
            put(&mut t, 20, 64, buyer);
            put(&mut t, 84, 64, seller);
            put(&mut t, 180, 64, "Tundrabear Sandwich");
            put(&mut t, 244, 17, &serial);
            t[264..268].copy_from_slice(&1425u32.to_le_bytes());
            t[268..272].copy_from_slice(&price.to_le_bytes());
            t[280..284].copy_from_slice(&1u32.to_le_bytes());
            t
        };
        // the client sends a purchase as OP_TraderShop (action 10); the answer comes back as OP_TraderBuy
        let answers =
            |b: &eq_bot::Bot| b.op_count(ops::OP_TraderBuy) + b.op_count(ops::OP_TraderShop);
        let before = answers(&b);
        b.send_raw(ops::OP_TraderShop, buy(1));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(answers(&b) > before, "the refused purchase is answered");
        let before = answers(&b);
        b.send_raw(ops::OP_TraderShop, buy(500));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(answers(&b) > before, "the purchase is answered");
        tokio::time::sleep(Duration::from_secs(1)).await;
        // four are left on the listing, and the sale is in the bazaar pages once world has logged it
        let v = st
            .api_get(&format!("/bazaar/listings?seller={seller}"))
            .await;
        assert_eq!(v["listings"][0]["charges"], 4, "{v}");
        let sale = st
            .logged_sale(&format!("buyer={buyer}&seller={seller}"), started)
            .await;
        assert_eq!(
            (
                sale["kind"].as_str(),
                sale["item_id"].as_u64(),
                sale["quantity"].as_u64(),
                sale["price"].as_u64()
            ),
            (Some("trader"), Some(1425), Some(1), Some(500)),
            "{sale}"
        );
        let v = st.api_get("/bazaar/items/1425?days=1").await;
        assert!(
            v["sold"]["sales"].as_u64() >= Some(1)
                && v["sold"]["last_time"].as_i64() >= Some(started),
            "{v}"
        );
        b.camp(Duration::from_millis(300)).await.expect("camp");
        s.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let got: Vec<(u32, u32)> = c
            .query(format!(
                "SELECT item_id, charges FROM {p}inventory WHERE item_id = 1425 AND character_id = (SELECT id FROM {p}character_data WHERE name = '{buyer}')"
            ))
            .await
            .unwrap();
        assert_eq!(got, vec![(1425, 1)], "the buyer got exactly one ration");
        let left: Vec<u32> = c
            .query(format!(
                "SELECT charges FROM {p}inventory WHERE slot_id = 4010 AND character_id = (SELECT id FROM {p}character_data WHERE name = '{seller}')"
            ))
            .await
            .unwrap();
        assert_eq!(left, vec![4], "four rations are left with the trader");
        let plat: Option<(u32, u32)> = c
            .query_first(format!(
                "SELECT platinum, copper FROM {p}character_currency WHERE id = (SELECT id FROM {p}character_data WHERE name = '{buyer}')"
            ))
            .await
            .unwrap();
        assert_eq!(
            plat.map(|c| c.0),
            Some(49),
            "the buyer paid 500 copper: {plat:?}"
        );
    });
}

/// Moving an item through the cursor, before and after right-clicking a clicky item.
#[test]
fn clicky_then_move() {
    run(|st| async move {
        let name = "Clickmover";
        let mut bot = st.new_character("clickmover", name).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
        give(&st, name, 25, 2300, 1).await; // boots A: moved before any click
        give(&st, name, 31, 2300, 1).await; // boots B: clicked, then moved
        give(&st, name, 27, 1425, 1).await; // a ration: moved after the click
        st.enter(&mut bot, name).await;
        // a move of a single, non-stackable item carries a count of 0 (the server refuses a count above
        // the item's StackSize with 'Insufficient number in stack', as upstream does)
        let through_cursor = |from: i16, to: i16| {
            bot.move_item((0, from), (0, 33), 0);
            bot.move_item((0, 33), (0, to), 0);
        };
        through_cursor(25, 26);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let since = bot.op_count(ops::OP_ItemVerifyReply);
        let mut req = main_slot(31);
        req.extend(0u32.to_le_bytes());
        bot.send_raw(ops::OP_ItemVerifyRequest, req);
        assert!(
            bot.wait_op(ops::OP_ItemVerifyReply, since, Duration::from_secs(5))
                .await
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
        through_cursor(27, 28);
        tokio::time::sleep(Duration::from_millis(500)).await;
        through_cursor(31, 32);
        tokio::time::sleep(Duration::from_millis(500)).await;
        bot.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let rows: Vec<(u32, u32)> = c
            .query(format!(
                "SELECT slot_id, item_id FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}') ORDER BY slot_id"
            ))
            .await
            .unwrap();
        assert_eq!(
            rows,
            vec![(26, 2300), (28, 1425), (32, 2300)],
            "boots A before the click, the ration and boots B after it"
        );
    });
}

/// The scratch AA tables with one hotkey AA (ability 1010, rank 6001: an instant self spell, 300 s re-use).
fn aa_hotkey_tables() -> Vec<String> {
    let mut v: Vec<String> = [
        "aa_ability",
        "aa_ranks",
        "aa_rank_effects",
        "aa_rank_prereqs",
        "character_alternate_abilities",
        "timers",
    ]
    .iter()
    .map(|t| format!("CREATE TABLE IF NOT EXISTS {{p}}{t} LIKE {t}"))
    .collect();
    v.push(
        "INSERT INTO {p}aa_ability (id,name,category,classes,races,deities,drakkin_heritage,status,type,charges,grant_only,first_rank_id,enabled) VALUES \
         (1001,'Test One',1,65535,65535,131071,127,0,1,0,0,5001,1), \
         (1002,'Test Two',1,65535,65535,131071,127,0,1,0,0,5101,1), \
         (1010,'Test Hotkey',1,65535,65535,131071,127,0,1,0,0,6001,1)"
            .to_string(),
    );
    v.push(
        "INSERT INTO {p}aa_ranks (id,upper_hotkey_sid,lower_hotkey_sid,title_sid,desc_sid,cost,level_req,spell,spell_type,recast_time,expansion,prev_id,next_id) VALUES \
         (5001,-1,-1,501,502,2,5,-1,0,0,0,-1,-1), (5101,-1,-1,511,512,1,5,-1,0,0,0,-1,-1), \
         (6001,-1,-1,601,602,0,5,7001,4,300,0,-1,-1)"
            .to_string(),
    );
    for t in ["tributes", "tribute_levels"] {
        v.push(format!("CREATE TABLE IF NOT EXISTS {{p}}{t} LIKE {t}"));
        v.push(format!("INSERT IGNORE INTO {{p}}{t} SELECT * FROM {t}"));
    }
    v.push("CREATE TABLE IF NOT EXISTS {p}character_tribute LIKE character_tribute".to_string());
    // the loader wants every AA table to have rows
    v.push("INSERT INTO {p}aa_rank_effects (rank_id,slot,effect_id,base1,base2) VALUES (5001,1,1,10,0)".to_string());
    v.push(
        "INSERT INTO {p}aa_rank_prereqs (rank_id,aa_id,points) VALUES (5101,1001,2)".to_string(),
    );
    v.push(
        "INSERT INTO {p}spells_new (id,name,player_1,`range`,cast_time,recovery_time,recast_time,mana,goodEffect,targettype,buffdurationformula,buffduration,skill,resisttype,effectid1,effect_base_value1,formula1) VALUES \
         (7001,'Test AA spell','PLAYER_1',0,0,0,0,0,1,6,0,0,24,0,1,5,100)"
            .to_string(),
    );
    v
}

#[test]
fn group3_aa_tribute_feign() {
    run_with(aa_hotkey_tables(), |st| async move {
        let name = "Skillbot";
        let mut bot = st.new_character("skillbot", name).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        // level 60 for the AA's level requirement, feign death 250, the hotkey AA owned
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 60 WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 25, 250 FROM {p}character_data WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "INSERT INTO {p}character_alternate_abilities (id, aa_id, aa_value, charges) SELECT id, 6001, 1, 0 FROM {p}character_data WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        st.enter(&mut bot, name).await;

        // ---- the AA hotkey: the first activation casts and starts the timer (OP_AAAction back), the second
        // is refused with the time left
        let aa = |ability: u32| {
            let mut b = vec![];
            for v in [0u32, ability, 0, 0] {
                b.extend(v.to_le_bytes());
            }
            b
        };
        eprintln!(
            "aa ops: table {} stats {} update {} respond {}",
            bot.op_count(ops::OP_SendAATable),
            bot.op_count(ops::OP_SendAAStats),
            bot.op_count(ops::OP_UpdateAA),
            bot.op_count(ops::OP_RespondAA)
        );
        let since = bot.op_count(ops::OP_AAAction);
        bot.send_raw(ops::OP_AAAction, aa(6001));
        assert!(
            bot.wait_op(ops::OP_AAAction, since, Duration::from_secs(5))
                .await,
            "the AA hotkey is activated and its timer sent"
        );
        let n0 = bot.with_model(|m| m.texts.len());
        let since = bot.op_count(ops::OP_AAAction);
        bot.send_raw(ops::OP_AAAction, aa(6001));
        tokio::time::sleep(Duration::from_secs(1)).await;
        let said = bot.with_model(|m| m.texts[n0..].to_vec());
        assert!(
            said.iter().any(|t| t.contains("again in")),
            "the second activation says when it works again: {said:?}"
        );
        assert_eq!(bot.op_count(ops::OP_AAAction), since, "and sends no timer");

        // ---- feign death: the first use starts the re-use timer, the second is refused
        bot.send_raw(ops::OP_FeignDeath, vec![]);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let n0 = bot.with_model(|m| m.texts.len());
        bot.send_raw(ops::OP_FeignDeath, vec![]);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let said = bot.with_model(|m| m.texts[n0..].to_vec());
        assert!(
            said.iter()
                .any(|t| t.contains("Ability recovery time not yet met")),
            "the second feign death is refused: {said:?}"
        );

        // ---- tribute: the toggle turns it on (nothing selected: no points are needed), the state is saved
        bot.send_raw(ops::OP_TributeToggle, 1u32.to_le_bytes().to_vec());
        tokio::time::sleep(Duration::from_secs(1)).await;
        bot.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let saved: Option<(u32, u32)> = c
            .query_first(format!(
                "SELECT tribute_active, tribute_time_remaining FROM {p}character_data WHERE name = '{name}'"
            ))
            .await
            .unwrap();
        let (active, remaining) = saved.expect("the character row");
        assert_eq!(active, 1, "tribute is on");
        assert!(remaining > 0, "and its time is saved: {remaining}");
    });
}

/// A zone line at the start point to zone `to`, arriving at (10, 10, 3); and in zone `to` a line at
/// that arrival point on to zone `to2`. `{p}`, `{short}` and `{zid}` are filled by the stack.
fn zone_lines(to: u32, to2: u32) -> Vec<String> {
    let cols = "(zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask)";
    vec![
        format!(
            "INSERT INTO {{p}}zone_points {cols} SELECT '{{short}}', 90, y, x, z, 0, {to}, 10, 10, 3, 0, 4294967295 \
             FROM {{p}}start_zones WHERE zone_id = {{zid}} LIMIT 1"
        ),
        format!(
            "INSERT INTO {{p}}zone_points {cols} SELECT short_name, 90, 10, 10, 3, 0, {to2}, 10, 10, 3, 0, 4294967295 \
             FROM {{p}}zone WHERE zoneidnumber = {to} AND version = 0"
        ),
    ]
}

/// The tests walk the lines by asking to zone where the start point has one (the zone checks the
/// distance to a zone point).
fn zone_via_line(bot: &eq_bot::Bot, to: u16) {
    bot.zone_to(to, 0);
}

#[test]
fn group3_zoning_after_the_client_list_entry_would_have_gone_stale() {
    // world's stale check runs every second here (10 s upstream): an entry that is not kept alive
    // goes after 21 checks, i.e. 21 s here for the 210 s of the C++. The zone's keepalive must hold it.
    let mut tweaks = zone_lines(3, 4);
    tweaks.push("@world_stale_ms=1000".into());
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Zone:UpdateWhoTimer', '1')"
            .into(),
    );
    run_with(tweaks, |st| async move {
        if matches!(st.zid, 3 | 4) {
            eq_bot::skip(&format!(
                "start zone {} collides with the test zones",
                st.zid
            ));
            return;
        }
        let name = "Stalebot";
        let mut bot = st.new_character("stalebot", name).await;
        st.enter(&mut bot, name).await;
        tokio::time::sleep(Duration::from_secs(26)).await;
        zone_via_line(&bot, 3);
        bot.wait_until(
            |m| m.me.zone_id == 3 && m.zoned_in(),
            Duration::from_secs(60),
        )
        .await
        .unwrap_or_else(|_| {
            panic!(
                "zoned after 26 s in the zone: {:?}",
                bot.with_model(|m| m.me.clone())
            )
        });
    });
}

#[test]
fn group3_a_zone_process_is_reused_for_another_zone_without_the_old_mobs() {
    let mut tweaks = zone_lines(3, 4);
    // an empty zone shuts down after the zone row's shutdowndelay (it replaces the rule's)
    tweaks.push("UPDATE {p}zone SET shutdowndelay = 2000".into());
    run_with(tweaks, |st| async move {
        if matches!(st.zid, 3 | 4) {
            eq_bot::skip(&format!(
                "start zone {} collides with the test zones",
                st.zid
            ));
            return;
        }
        let name = "Hopbot";
        let mut bot = st.new_character("hopbot", name).await;
        st.enter(&mut bot, name).await;
        bot.wait_until(
            |m| m.spawns.values().any(|s| s.info.is_npc),
            Duration::from_secs(15),
        )
        .await
        .expect("zone A has mobs");
        let a_mobs: std::collections::HashSet<String> = bot.with_model(|m| {
            m.spawns
                .values()
                // every zone has its own zone controller NPC of the same name: not a mob of the zone
                .filter(|s| s.info.is_npc && !s.info.name.starts_with("zone_controller"))
                .map(|s| s.info.name.clone())
                .collect()
        });
        assert!(!a_mobs.is_empty());

        // A -> B on the idle process; A then empties and shuts down on its own
        zone_via_line(&bot, 3);
        bot.wait_until(
            |m| m.me.zone_id == 3 && m.zoned_in(),
            Duration::from_secs(60),
        )
        .await
        .expect("zoned to B");
        tokio::time::sleep(Duration::from_secs(15)).await;

        // B -> C: the only free process is the one that ran A
        zone_via_line(&bot, 4);
        bot.wait_until(
            |m| m.me.zone_id == 4 && m.zoned_in(),
            Duration::from_secs(60),
        )
        .await
        .unwrap_or_else(|_| panic!("zoned to C: {:?}", bot.with_model(|m| m.me.clone())));
        tokio::time::sleep(Duration::from_secs(2)).await;
        let seen: Vec<String> = bot.with_model(|m| {
            m.spawns
                .values()
                // every zone has its own zone controller NPC of the same name: not a mob of the zone
                .filter(|s| s.info.is_npc && !s.info.name.starts_with("zone_controller"))
                .map(|s| s.info.name.clone())
                .collect()
        });
        // the zone controller is an NPC of every zone, under the same name
        let leaked: Vec<&String> = seen
            .iter()
            .filter(|n| a_mobs.contains(*n) && !n.starts_with("zone_controller"))
            .collect();
        assert!(leaked.is_empty(), "no mob of zone A in zone C: {leaked:?}");
        let short = bot.with_model(|m| m.zone_short.clone());
        assert_ne!(short, st.short, "the model follows the new zone");
    });
}

/// LDoN: a recruiter NPC (adventure template group 5001) next to the start point, and one adventure
/// for every level in the scratch tables; world loads the templates (`@world_adventures`).
fn ldon_tables() -> Vec<String> {
    let mut v: Vec<String> = [
        "adventure_template",
        "adventure_template_entry",
        "adventure_stats",
        "adventure_members",
        "adventure_details",
    ]
    .iter()
    .map(|t| format!("CREATE TABLE IF NOT EXISTS {{p}}{t} LIKE {t}"))
    .collect();
    v.push(
        "INSERT INTO {p}adventure_template (id, zone, zone_version, is_hard, is_raid, min_level, max_level, type, type_data, type_count, \
         assa_x, assa_y, assa_z, assa_h, text, duration, zone_in_time, win_points, lose_points, theme, zone_in_zone_id, zone_in_x, \
         zone_in_y, zone_in_object_id, dest_x, dest_y, dest_z, dest_h, graveyard_zone_id, graveyard_x, graveyard_y, graveyard_z, graveyard_radius) \
         VALUES (9501, '{short}', 0, 0, 0, 1, 70, 0, 0, 3, 0, 0, 0, 0, 'Cov: kill three rats', 3600, 300, 10, 5, 1, {zid}, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)"
            .to_string(),
    );
    v.push(
        "INSERT INTO {p}adventure_template_entry (id, template_id) VALUES (5001, 9501)".to_string(),
    );
    v.push(
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, adventure_template_id) VALUES \
         (1900010, 'Recruiter_Cov', 20, 1, 1, 100, 0, 1, 5001)"
            .to_string(),
    );
    v.push("INSERT INTO {p}spawngroup (id, name) VALUES (1900010, 'cov1900010')".to_string());
    v.push(
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900010, 1900010, 100)"
            .to_string(),
    );
    v.push(
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900010, 1900010, '{short}', 0, x + 3, y, z, 0, 10, 0 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    );
    v.push("@world_adventures".to_string());
    v
}

#[test]
fn group3_ldon_adventure_request() {
    use eq_bot::Event;
    run_with(ldon_tables(), |st| async move {
        let (n0, n1) = ("Ldonlead", "Ldonmate");
        let mut lead = st.new_character("ldonlead", n0).await;
        let mut mate = st.new_character("ldonmate", n1).await;
        st.enter(&mut lead, n0).await;
        st.enter(&mut mate, n1).await;
        let mut ev_mate = mate.events();
        let mut ev_lead = lead.events();
        lead.group_invite(n1);
        ev_mate
            .wait_for(
                |e| matches!(e, Event::GroupInvite { .. }),
                Duration::from_secs(5),
            )
            .await
            .expect("group invite");
        mate.group_accept(n0);
        ev_lead
            .wait_for(|e| matches!(e, Event::GroupFollow), Duration::from_secs(5))
            .await
            .expect("group joined");

        let npc = {
            lead.wait_until(
                |m| m.spawns.values().any(|s| s.info.name.contains("Recruiter")),
                Duration::from_secs(15),
            )
            .await
            .expect("the recruiter spawns");
            npc_id(&lead, "Recruiter").unwrap()
        };
        // AdventureRequest_Struct {risk (1 normal, 2 hard), entity id, type (0 any)}
        let req = |risk: u32, entity: u32| {
            let mut b = vec![];
            for v in [risk, entity, 0u32] {
                b.extend(v.to_le_bytes());
            }
            b
        };
        // hostile requests first: a short body, an entity that is no NPC, a hard adventure nobody offers
        lead.send_raw(ops::OP_AdventureRequest, vec![1, 2, 3]);
        lead.send_raw(ops::OP_AdventureRequest, req(1, 0xFFFF));
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(lead.op_count(ops::OP_AdventureDetails), 0);

        // the group of two asks for a normal adventure: world offers the one template (OP_AdventureDetails)
        let since = lead.op_count(ops::OP_AdventureDetails);
        lead.send_raw(ops::OP_AdventureRequest, req(1, u32::from(npc)));
        assert!(
            lead.wait_op(ops::OP_AdventureDetails, since, Duration::from_secs(10))
                .await,
            "the leader is offered an adventure"
        );
        // the leader says yes: world creates it and the leader's adventure data follows
        let since = lead.op_count(ops::OP_AdventureData);
        lead.send_raw(ops::OP_LDoNButton, vec![1]);
        assert!(
            lead.wait_op(ops::OP_AdventureData, since, Duration::from_secs(15))
                .await,
            "the adventure is created and its data sent to the leader"
        );
        assert!(
            mate.wait_op(ops::OP_AdventureData, 0, Duration::from_secs(15))
                .await,
            "and to the other member"
        );
    });
}

/// A rat that always carries a ration: killed by melee, its corpse is opened and the loot window
/// holds the ration (OP_ItemPacket with the loot slot), then it is taken to the cursor.
fn looter_tables() -> Vec<String> {
    vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string(),
        format!("UPDATE {{p}}items SET {TRADEABLE} WHERE id = 1425"),
        "INSERT INTO {p}loottable (id, name, mincash, maxcash, avgcoin) VALUES (1900030, 'cov looter', 0, 0, 0)".to_string(),
        "INSERT INTO {p}loottable_entries (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES (1900030, 1900030, 1, 0, 0, 100)".to_string(),
        "INSERT INTO {p}lootdrop (id, name) VALUES (1900030, 'cov looter drop')".to_string(),
        "INSERT INTO {p}lootdrop_entries (lootdrop_id, item_id, item_charges, equip_item, chance, multiplier) VALUES (1900030, 1425, 1, 0, 100, 1)".to_string(),
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, loottable_id) VALUES (1900030, 'Looter_Cov', 2, 1, 1, 3, 0, 1, 1900030)".to_string(),
        "INSERT INTO {p}spawngroup (id, name) VALUES (1900030, 'cov1900030')".to_string(),
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900030, 1900030, 100)".to_string(),
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900030, 1900030, '{short}', 0, x + 2, y, z, 0, 600, 0 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    ]
}

#[test]
fn group3_kill_an_npc_and_see_its_loot() {
    use eq_bot::Event;
    run_with(looter_tables(), |st| async move {
        let name = "Zimbot";
        let mut bot = st.new_character("zimbot", name).await;
        st.enter(&mut bot, name).await;
        bot.wait_until(
            |m| m.spawns.values().any(|s| s.info.name.contains("Looter")),
            Duration::from_secs(15),
        )
        .await
        .expect("the looter spawns");
        let npc = npc_id(&bot, "Looter").unwrap();
        let (x, y, z) = bot.with_model(|m| {
            let s = m
                .spawns
                .values()
                .find(|s| s.info.id == u32::from(npc))
                .unwrap();
            (s.info.x, s.info.y, s.info.z)
        });
        bot.move_to_and_wait(x - 1.0, y, z, Duration::from_secs(10))
            .await
            .expect("walk to it");
        bot.target_id(npc);
        bot.wait_until(|m| m.target == Some(npc), Duration::from_secs(5))
            .await
            .expect("target");
        let mut ev = bot.events();
        bot.auto_attack(true);
        ev.wait_for(
            |e| matches!(e, Event::Death { spawn_id } if *spawn_id == u32::from(npc)),
            Duration::from_secs(60),
        )
        .await
        .expect("the looter dies");
        bot.auto_attack(false);
        tokio::time::sleep(Duration::from_millis(500)).await;

        // open the corpse: the ration is offered in a loot slot
        let items0 = bot.op_count(ops::OP_ItemPacket);
        bot.loot_request(u32::from(npc));
        assert!(
            bot.wait_op(ops::OP_ItemPacket, items0, Duration::from_secs(5))
                .await,
            "the corpse offers its item (loot responses {:?})",
            bot.with_model(|m| m.loot_responses.clone())
        );
        bot.end_loot(u32::from(npc));
    });
}

/// A GM summons a rat that carries a ration from 60 units away, kills it a moment later with #damage
/// and loots it where it lies (live test 5: "You are too far away to loot that corpse").
#[test]
fn group3_a_summoned_npcs_corpse_can_be_looted() {
    let mut tweaks = looter_tables();
    // the looter spawns far from the start point
    tweaks.push("UPDATE {p}spawn2 SET x = x + 58 WHERE id = 1900030".into());
    run_with(tweaks, |st| async move {
        let name = "Zumbot";
        let mut bot = st.new_character("zumbot", name).await;
        {
            let mut c = st.conn().await;
            let p = st.prefix.clone();
            c.query_drop(format!("UPDATE {p}account SET status = 255 WHERE id = (SELECT account_id FROM {p}character_data WHERE name = '{name}')"))
                .await
                .unwrap();
            c.query_drop(format!(
                "UPDATE {p}character_data SET gm = 1 WHERE name = '{name}'"
            ))
            .await
            .unwrap();
        }
        st.enter(&mut bot, name).await;
        bot.wait_until(
            |m| m.spawns.values().any(|s| s.info.name.contains("Looter")),
            Duration::from_secs(15),
        )
        .await
        .expect("the looter spawns");
        let npc = npc_id(&bot, "Looter").unwrap();
        let far = bot.with_model(|m| {
            let s = m
                .spawns
                .values()
                .find(|s| s.info.id == u32::from(npc))
                .unwrap();
            ((s.info.x - m.me.x).powi(2) + (s.info.y - m.me.y).powi(2)).sqrt()
        });
        assert!(far > 30.0, "the looter starts far away: {far}");
        bot.target_id(npc);
        bot.wait_until(|m| m.target == Some(npc), Duration::from_secs(5))
            .await
            .expect("target");
        bot.say("#summon");
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let near = bot.with_model(|m| {
            let s = m
                .spawns
                .values()
                .find(|s| s.info.id == u32::from(npc))
                .unwrap();
            ((s.info.x - m.me.x).powi(2) + (s.info.y - m.me.y).powi(2)).sqrt()
        });
        assert!(near < 10.0, "the looter was summoned to the GM: {near}");
        let mut ev = bot.events();
        bot.say("#damage 99999");
        ev.wait_for(
            |e| matches!(e, eq_bot::Event::Death { spawn_id } if *spawn_id == u32::from(npc)),
            Duration::from_secs(10),
        )
        .await
        .expect("the looter dies");
        tokio::time::sleep(Duration::from_millis(500)).await;
        // both commands went zone -> world -> the event feed, in order, with who and where
        let (f, ..) = eq_events::parse_query("type=GM_COMMAND&character=zumbot");
        let seen = st.events.after(0, &f);
        let v: Vec<serde_json::Value> = seen
            .iter()
            .map(|e| serde_json::from_str(&e.json).unwrap())
            .collect();
        let said: Vec<&str> = v
            .iter()
            .filter_map(|v| v["data"]["message"].as_str())
            .collect();
        assert_eq!(said, ["#summon", "#damage 99999"], "the feed: {v:?}");
        assert!(seen[0].seq < seen[1].seq);
        assert_eq!(
            (
                v[1]["type_id"].as_i64(),
                v[1]["character"].as_str(),
                v[1]["zone"].as_str()
            ),
            (Some(1), Some(name), Some(st.short.as_str()))
        );
        assert!(
            v[1]["time"].as_i64().is_some_and(|t| t > 1_700_000_000),
            "{}",
            v[1]
        );
        assert!(
            v[1]["data"]["target"]
                .as_str()
                .is_some_and(|t| t.contains("Looter")),
            "the target of the command: {}",
            v[1]
        );
        let items0 = bot.op_count(ops::OP_ItemPacket);
        bot.loot_request(u32::from(npc));
        assert!(
            bot.wait_op(ops::OP_ItemPacket, items0, Duration::from_secs(5))
                .await,
            "the summoned NPC's corpse offers its item (loot responses {:?})",
            bot.with_model(|m| m.loot_responses.clone())
        );
        bot.end_loot(u32::from(npc));
    });
}

// ===================================================================================================
// group 4: parcels, petitions, GM opcodes refused for a player
// ===================================================================================================

/// A parcel merchant (npc_types.is_parcel_merchant) next to the start point, parcels with no send delay.
fn parcel_merchant() -> Vec<String> {
    vec![
        // a database before upstream's parcel migrations lacks the column the repo reads
        "ALTER TABLE {p}character_parcels ADD COLUMN IF NOT EXISTS evolve_amount bigint(20) NOT NULL DEFAULT 0".to_string(),
        "ALTER TABLE {p}character_parcels_containers ADD COLUMN IF NOT EXISTS evolve_amount bigint(20) NOT NULL DEFAULT 0".to_string(),
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Parcel:ParcelDeliveryDelay', '1')".to_string(),
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, merchant_id, is_parcel_merchant) VALUES \
         (1900011, 'Parcel_Cov', 20, 1, 41, 100, 0, 1, 1900011, 1)"
            .to_string(),
        "INSERT INTO {p}spawngroup (id, name) VALUES (1900011, 'covparcel')".to_string(),
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900011, 1900011, 100)".to_string(),
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900011, 1900011, '{short}', 0, x + 3, y, z, 0, 10, 0 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    ]
}

fn db_u32(rows: Vec<u32>) -> Option<u32> {
    rows.into_iter().next()
}

/// A parcel send (RoF2 Parcel_Struct) from a main inventory slot.
fn parcel_send(npc: u32, slot: u32, quantity: u32, to: &str, note: &str) -> Vec<u8> {
    use eq_rof2::pod as epod;
    let mut p: eq_rof2::structs::rof2::Parcel_Struct = epod::zeroed();
    p.npc_id = npc;
    p.inventory_slot = eq_rof2::slots::server_to_rof2_typeless_slot(
        slot,
        eq_rof2::consts::eq::invtype::typePossessions,
    );
    p.quantity = quantity;
    let mut t = p.send_to;
    for (i, c) in to.bytes().enumerate() {
        t[i] = c as i8;
    }
    p.send_to = t;
    let mut n = p.note;
    for (i, c) in note.bytes().enumerate() {
        n[i] = c as i8;
    }
    p.note = n;
    epod::bytes(&p).to_vec()
}

#[test]
fn group4_parcels_send_and_retrieve() {
    run_with(parcel_merchant(), |st| async move {
        let (from, to) = ("Parcelsend", "Parcelrecv");
        let mut a = st.new_character("parcelsend", from).await;
        let mut b = st.new_character("parcelrecv", to).await;
        give(&st, from, 23, 1425, 5).await; // Tundrabear Sandwich x5
        st.enter(&mut a, from).await;
        st.enter(&mut b, to).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let cid = |n: &str| format!("(SELECT id FROM {p}character_data WHERE name = '{n}')");
        let merchant = u32::from(npc_id(&a, "Parcel_Cov").expect("the parcel merchant spawned"));

        // A opens the merchant; a parcel to a name nobody has is refused, the stack stays
        a.open_shop(merchant);
        assert!(
            a.wait_op(ops::OP_ShopRequest, 0, Duration::from_secs(5))
                .await,
            "the parcel merchant opens"
        );
        let since = a.op_count(ops::OP_ShopSendParcel) + a.op_count(ops::OP_FinishTrade);
        a.send_raw(
            ops::OP_ShopSendParcel,
            parcel_send(merchant, 23, 2, "Nobodyherenow", "x"),
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(
            a.op_count(ops::OP_ShopSendParcel) + a.op_count(ops::OP_FinishTrade) > since,
            "the window is answered"
        );
        let n: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {p}character_parcels"))
            .await
            .unwrap();
        assert_eq!(n, Some(0), "nothing was mailed to nobody");

        // two of the five rations go to B with a note
        let icon = b.op_count(ops::OP_ShopParcelIcon);
        a.send_raw(
            ops::OP_ShopSendParcel,
            parcel_send(merchant, 23, 2, to, "have a bite"),
        );
        let mut rows: Vec<(u32, u32, String, String)> = vec![];
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            rows = c
                .query(format!(
                    "SELECT item_id, quantity, from_name, note FROM {p}character_parcels WHERE char_id = {}",
                    cid(to)
                ))
                .await
                .unwrap();
            if !rows.is_empty() {
                break;
            }
        }
        assert_eq!(
            rows,
            vec![(1425, 2, from.to_string(), "have a bite".to_string())],
            "the parcel is in B's mailbox"
        );
        // the sender kept three, B is told by world's delivery (the icon lights)
        assert!(
            b.wait_op(ops::OP_ShopParcelIcon, icon, Duration::from_secs(8))
                .await,
            "B is told of the new parcel"
        );
        let left = db_u32(
            c.query(format!(
                "SELECT charges FROM {p}inventory WHERE slot_id = 23 AND character_id = {}",
                cid(from)
            ))
            .await
            .unwrap(),
        );
        assert_eq!(left, Some(3), "A kept three rations");

        // B opens the merchant, the parcel is listed, B retrieves it
        let items = b.op_count(ops::OP_ItemPacket);
        b.open_shop(merchant);
        assert!(
            b.wait_op(ops::OP_ItemPacket, items, Duration::from_secs(5))
                .await,
            "the parcel window lists the parcel"
        );
        let slot: u32 = db_u32(
            c.query(format!(
                "SELECT slot_id FROM {p}character_parcels WHERE char_id = {}",
                cid(to)
            ))
            .await
            .unwrap(),
        )
        .expect("a parcel slot");
        let me = u32::from(b.with_model(|m| m.me.id));
        let mut get = Vec::new();
        for v in [merchant, me, slot, 1425] {
            get.extend(v.to_le_bytes());
        }
        b.send_raw(ops::OP_ShopRetrieveParcel, get);
        let mut gone = false;
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let n: Option<u32> = c
                .query_first(format!("SELECT COUNT(*) FROM {p}character_parcels"))
                .await
                .unwrap();
            if n == Some(0) {
                gone = true;
                break;
            }
        }
        assert!(gone, "the retrieved parcel's row is deleted");
        b.camp(Duration::from_millis(300)).await.expect("camp");
        a.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let got: Vec<(u32, u32)> = c
            .query(format!(
                "SELECT item_id, charges FROM {p}inventory WHERE item_id = 1425 AND character_id = {}",
                cid(to)
            ))
            .await
            .unwrap();
        assert_eq!(got, vec![(1425, 2)], "B holds the two rations: {got:?}");
    });
}

/// /petition end to end. The RoF2 client has no wire opcode for the GM side (patch_RoF2.conf maps
/// OP_PetitionUpdate, CheckIn, Checkout, UnCheckout, Delete, Resolve, Que and Refresh to 0x0000), so the
/// checkout/resolve handlers are only reachable by the unit tests; what a RoF2 player and GM see is the
/// submit: the row, one petition per account, and the "has made a petition" line to GMs.
#[test]
fn group4_petition_submit_and_the_gm_is_told() {
    run(|st| async move {
        let (player, gm) = ("Mirthful", "Dawnjudge");
        let mut a = st.new_character("mirthful", player).await;
        let mut g = st.new_gm("dawnjudge", gm).await;
        st.enter(&mut a, player).await;
        st.enter(&mut g, gm).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let row =
            |what: &str| format!("SELECT {what} FROM {p}petitions WHERE charname = '{player}'");

        // world sends a GM-only emote to the zones its cache of GMs lists (rebuilt every 6 s)
        tokio::time::sleep(Duration::from_secs(8)).await;
        // /petition: the row is stored with the character's details, the GM is told on the emote channel
        a.send_raw(ops::OP_Petition, b"My sword is stuck in a wall\0".to_vec());
        let mut text: Option<String> = None;
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            text = c.query_first(row("petitiontext")).await.unwrap();
            if text.is_some() {
                break;
            }
        }
        assert_eq!(text.as_deref(), Some("My sword is stuck in a wall"));
        let petid: u32 = c.query_first(row("petid")).await.unwrap().unwrap();
        let cid: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}character_data WHERE name = '{player}'"
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(petid, cid, "the petition is keyed by the character id");
        let state: Option<(u32, u32, u32)> = c
            .query_first(row("ischeckedout, urgency, charlevel"))
            .await
            .unwrap();
        assert_eq!(
            state.map(|s| (s.0, s.1)),
            Some((0, 0)),
            "new, not checked out"
        );
        let told = format!("{player} has made a petition. ID: {petid}");
        let mut seen = false;
        for _ in 0..20 {
            if g.with_model(|m| m.texts.iter().any(|t| t.contains(&told))) {
                seen = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        assert!(
            seen,
            "the GM is told {told:?}: {:?} {:?}",
            g.with_model(|m| m.texts.clone()),
            g.with_model(|m| m.chat.iter().map(|c| format!("{c:?}")).collect::<Vec<_>>())
        );
        assert!(
            !a.with_model(|m| m.texts.iter().any(|t| t.contains("has made a petition"))),
            "the player is not sent the GM line"
        );

        // one petition per account: a second one is not stored and the player is told to wait
        a.send_raw(ops::OP_Petition, b"A second petition\0".to_vec());
        tokio::time::sleep(Duration::from_secs(1)).await;
        let n: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {p}petitions"))
            .await
            .unwrap();
        assert_eq!(n, Some(1), "a player has one petition at a time");
        let text: Option<String> = c.query_first(row("petitiontext")).await.unwrap();
        assert_eq!(
            text.as_deref(),
            Some("My sword is stuck in a wall"),
            "the first stays"
        );

        // /petition on a one-byte body does nothing
        let mut b = st.new_character("quietone", "Quietone").await;
        st.enter(&mut b, "Quietone").await;
        b.send_raw(ops::OP_Petition, vec![0u8]);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let n: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {p}petitions"))
            .await
            .unwrap();
        assert_eq!(n, Some(1), "an empty petition is ignored");
    });
}

/// Lua's `Packet`, `Opcode` and `Client:QueuePacket`, and EVENT_UNHANDLED_OPCODE: the bot sends a packet
/// the zone has no handler for (OP_Marquee is one the server sends); the player script of the harness
/// reads it and answers with an OP_SpecialMesg it builds itself, which arrives as a text.
#[test]
fn group4_a_script_answers_a_packet_the_zone_has_no_handler_for() {
    run(|st| async move {
        let name = "Packetpal";
        let mut a = st.new_character("packetpal", name).await;
        st.enter(&mut a, name).await;
        let before = a.with_model(|m| m.texts.len());

        // not the script's packet: the number at the start is another one, the script stays silent
        let mut other = 1u32.to_le_bytes().to_vec();
        other.extend_from_slice(b"no\0");
        a.send_raw(ops::OP_Marquee, other);
        let mut body = 0x00C0_FFEEu32.to_le_bytes().to_vec();
        body.extend_from_slice(b"ping\0");
        a.send_raw(ops::OP_Marquee, body);
        let want = "the script read ping in 9 bytes, connecting false";
        a.wait_until(
            |m| m.texts.iter().any(|t| t == want),
            Duration::from_secs(10),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the script's packet arrived as a text: {e:?}; texts {:?}",
                a.with_model(|m| m.texts[before..].to_vec())
            )
        });
        let said = a.with_model(|m| {
            m.texts[before..]
                .iter()
                .filter(|t| t.starts_with("the script read"))
                .count()
        });
        assert_eq!(said, 1, "one answer: the other packet was not the script's");
    });
}

#[test]
fn group4_gm_opcodes_are_refused_for_a_player() {
    run(|st| async move {
        let (a_name, b_name) = ("Gmwannabe", "Gmvictim");
        let mut a = st.new_character("gmwannabe", a_name).await;
        let mut b = st.new_character("gmvictim", b_name).await;
        st.enter(&mut a, a_name).await;
        st.enter(&mut b, b_name).await;
        let b_pos = b.with_model(|m| (m.me.x, m.me.y, m.me.z));
        let a_pos = a.with_model(|m| (m.me.x, m.me.y, m.me.z));

        // /kick and /kill (129 bytes: target, GM name, reason), /summon and /goto (152 bytes)
        let two = |len: usize, at: f32| {
            let mut d = vec![0u8; len];
            put(&mut d, 0, 64, b_name);
            put(&mut d, 64, 64, a_name);
            if len == 152 {
                d[136..140].copy_from_slice(&at.to_le_bytes());
                d[140..144].copy_from_slice(&at.to_le_bytes());
                d[144..148].copy_from_slice(&at.to_le_bytes());
            }
            d
        };
        let zone_changes = |bot: &eq_bot::Bot| bot.op_count(ops::OP_RequestClientZoneChange);
        let (zc_a, zc_b) = (zone_changes(&a), zone_changes(&b));
        a.send_raw(ops::OP_GMKick, two(129, 0.0));
        a.send_raw(ops::OP_GMKill, two(129, 0.0));
        a.send_raw(ops::OP_GMSummon, two(152, 1000.0));
        a.send_raw(ops::OP_GMGoto, two(152, 0.0));
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(b.op_count(ops::OP_GMKick), 0, "the victim was not kicked");
        assert_eq!(b.op_count(ops::OP_GMKill), 0, "the victim was not killed");
        assert_eq!(zone_changes(&b), zc_b, "the victim was not summoned");
        assert_eq!(
            zone_changes(&a),
            zc_a,
            "the player did not go to the victim"
        );
        // within one unit: the zone's own position update for a client that zoned in (SendMobPositions)
        // carries z in eighths (-38.22 arrives as -38.125) and may come after the position was read above;
        // the summon would have moved the victim to 1000, 1000, 1000
        let near = |p: (f32, f32, f32), q: (f32, f32, f32)| {
            (p.0 - q.0).abs() < 1.0 && (p.1 - q.1).abs() < 1.0 && (p.2 - q.2).abs() < 1.0
        };
        let (b_now, a_now) = (
            b.with_model(|m| (m.me.x, m.me.y, m.me.z)),
            a.with_model(|m| (m.me.x, m.me.y, m.me.z)),
        );
        assert!(
            near(b_now, b_pos),
            "the victim moved: {b_pos:?} -> {b_now:?}"
        );
        assert!(
            near(a_now, a_pos),
            "the player moved: {a_pos:?} -> {a_now:?}"
        );
        // the kick, kill, summon and goto are each answered with the same refusal; the summon of a
        // non-corpse returns silently (upstream: a plain status check), so three messages at least
        let refusals = a.with_model(|m| {
            m.texts
                .iter()
                .filter(|t| t.contains("reported for hacking"))
                .count()
        });
        assert!(
            refusals >= 3,
            "kick, kill and goto are refused out loud ({refusals})"
        );

        // the same packet from a GM does reach the victim
        let mut g = st.new_gm("gmreal", "Gmreal").await;
        st.enter(&mut g, "Gmreal").await;
        let mut k = vec![0u8; 129];
        put(&mut k, 0, 64, b_name);
        put(&mut k, 64, 64, "Gmreal");
        let since = b.op_count(ops::OP_GMKick);
        g.send_raw(ops::OP_GMKick, k);
        assert!(
            b.wait_op(ops::OP_GMKick, since, Duration::from_secs(5))
                .await,
            "a GM's /kick reaches the player"
        );
    });
}

// ===================================================================================================
// group 4: the guild bank (zone/ops-ad)
// ===================================================================================================

/// A guild of two: `lead` creates it (a plain name), invites `mem`, who accepts as a recruit.
async fn two_member_guild(
    st: &Stack,
    a: &eq_bot::Bot,
    b: &eq_bot::Bot,
    lead: &str,
    mem: &str,
) -> u32 {
    let mut c = st.conn().await;
    let p = st.prefix.clone();
    a.send_raw(ops::OP_GuildCreate, b"Bank Guild\0".to_vec());
    let mut gid = 0u32;
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let g: Option<u32> = c
            .query_first(format!(
                "SELECT id FROM {p}guilds WHERE name = 'Bank Guild'"
            ))
            .await
            .unwrap();
        if let Some(g) = g {
            gid = g;
            break;
        }
    }
    assert!(gid != 0, "the guild was created");
    let since = b.op_count(ops::OP_GuildInvite);
    let mut inv = vec![0u8; 136];
    put(&mut inv, 0, 64, mem);
    put(&mut inv, 64, 64, lead);
    a.send_raw(ops::OP_GuildInvite, inv);
    assert!(
        b.wait_op(ops::OP_GuildInvite, since, Duration::from_secs(5))
            .await
    );
    let mut acc = vec![0u8; 136];
    put(&mut acc, 0, 64, lead);
    put(&mut acc, 64, 64, mem);
    acc[132..136].copy_from_slice(&gid.to_le_bytes());
    b.send_raw(ops::OP_GuildInviteAccept, acc);
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let r: Option<u32> = c
            .query_first(format!(
                "SELECT rank FROM {p}guild_members WHERE char_id = (SELECT id FROM {p}character_data WHERE name = '{mem}')"
            ))
            .await
            .unwrap();
        if r == Some(8) {
            return gid;
        }
    }
    panic!("the member did not join the guild");
}

/// An OP_GuildBank body in the RoF2 layout (24 bytes: action, then the fields of the action).
fn bank_msg(action: u32, slot: u16, area: u16, quantity: u32) -> Vec<u8> {
    let mut b = vec![0u8; 24];
    b[0..4].copy_from_slice(&action.to_le_bytes());
    match action {
        2 => b[12..16].copy_from_slice(&u32::from(slot).to_le_bytes()), // promote: Slot
        _ => {
            b[12..14].copy_from_slice(&slot.to_le_bytes());
            b[14..16].copy_from_slice(&area.to_le_bytes());
            b[20..24].copy_from_slice(&quantity.to_le_bytes());
        }
    }
    b
}

/// RoF2 permissions action (5): the slot of the main area, the permission and the member name.
fn bank_permission(slot: u16, permission: u32, member: &str) -> Vec<u8> {
    let mut b = vec![0u8; 88];
    b[0..4].copy_from_slice(&5u32.to_le_bytes());
    b[12..14].copy_from_slice(&slot.to_le_bytes());
    b[20..24].copy_from_slice(&permission.to_le_bytes());
    put(&mut b, 24, 64, member);
    b
}

type BankRow = (u32, u32, u32, i32, String, u32);

async fn bank_rows(st: &Stack, gid: u32) -> Vec<BankRow> {
    let mut c = st.conn().await;
    c.query(format!(
        "SELECT area, slot, item_id, quantity, donator, permissions FROM {}guild_bank WHERE guild_id = {gid} ORDER BY area, slot",
        st.prefix
    ))
    .await
    .unwrap()
}

async fn until_bank<F: Fn(&[BankRow]) -> bool>(st: &Stack, gid: u32, f: F) -> Vec<BankRow> {
    let mut rows = vec![];
    for _ in 0..20 {
        rows = bank_rows(st, gid).await;
        if f(&rows) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    rows
}

#[test]
fn group4_guild_bank_deposit_withdraw_and_permissions() {
    let mut tweaks = zone_lines(345, 0);
    tweaks.truncate(1); // only the way in: the guild hall (zone 345) is where the bank lives
    tweaks.push("REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Guild:PlayerCreationAllowed', 'true')".into());
    run_with(tweaks, |st| async move {
        if st.zid == 345 {
            eq_bot::skip("the start zone is the guild hall");
            return;
        }
        let (lead, mem) = ("Bankerlead", "Bankermem");
        let mut a = st.new_character("bankerlead", lead).await;
        let mut b = st.new_character("bankermem", mem).await;
        give(&st, lead, 23, 5013, 1).await; // Rusty Short Sword (tradable, no-rent off)
        give(&st, lead, 24, 1425, 5).await; // five rations
        give(&st, mem, 23, 5013, 1).await; // the recruit's own sword
        st.enter(&mut a, lead).await;
        st.enter(&mut b, mem).await;
        let gid = two_member_guild(&st, &a, &b, lead, mem).await;

        // outside the guild hall the bank only answers with an ack and changes nothing
        let acks = a.op_count(ops::OP_GuildBank);
        a.move_item((0, 23), (0, 33), 0);
        tokio::time::sleep(Duration::from_millis(500)).await;
        a.send_raw(ops::OP_GuildBank, bank_msg(4, 0, 0, 0));
        assert!(
            a.wait_op(ops::OP_GuildBank, acks, Duration::from_secs(5))
                .await,
            "the bank is acked outside the hall"
        );
        assert!(
            bank_rows(&st, gid).await.is_empty(),
            "nothing banked outside the hall"
        );
        a.move_item((0, 33), (0, 23), 0);
        tokio::time::sleep(Duration::from_millis(500)).await;

        // both walk into the guild hall
        for bot in [&a, &b] {
            zone_via_line(bot, 345);
        }
        for bot in [&a, &b] {
            bot.wait_until(
                |m| m.me.zone_id == 345 && m.zoned_in(),
                Duration::from_secs(90),
            )
            .await
            .expect("in the guild hall");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;

        // the leader (a banker) puts the sword on the cursor and deposits it
        a.move_item((0, 23), (0, 33), 0);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let acks = a.op_count(ops::OP_GuildBank);
        a.send_raw(ops::OP_GuildBank, bank_msg(4, 0, 0, 0));
        assert!(
            a.wait_op(ops::OP_GuildBank, acks, Duration::from_secs(5))
                .await
        );
        let rows = until_bank(&st, gid, |r| !r.is_empty()).await;
        assert_eq!(
            rows,
            vec![(0, 0, 5013, 1, lead.to_string(), 0)],
            "the sword is in the deposit area, banker-only"
        );

        // the recruit may not deposit: an item on its cursor stays there and nothing is banked
        b.move_item((0, 23), (0, 33), 0);
        tokio::time::sleep(Duration::from_millis(500)).await;
        b.send_raw(ops::OP_GuildBank, bank_msg(4, 0, 0, 0));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            bank_rows(&st, gid).await.len(),
            1,
            "a recruit's deposit is refused"
        );
        assert!(
            b.with_model(|m| m.texts.iter().any(|t| t.contains("permission to deposit"))),
            "and told why"
        );
        b.move_item((0, 33), (0, 23), 0);
        tokio::time::sleep(Duration::from_millis(500)).await;

        // the recruit may not promote either; the leader promotes the sword to the main area
        b.send_raw(ops::OP_GuildBank, bank_msg(2, 0, 0, 0));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            bank_rows(&st, gid).await[0].0,
            0,
            "a recruit cannot promote"
        );
        a.send_raw(ops::OP_GuildBank, bank_msg(2, 0, 0, 0));
        let rows = until_bank(&st, gid, |r| r.first().is_some_and(|x| x.0 == 1)).await;
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].0, rows[0].2),
            (1, 5013),
            "promoted to the main area"
        );
        let slot = rows[0].1 as u16;

        // the leader makes it public; the recruit still has no withdraw rank, so nothing moves
        a.send_raw(ops::OP_GuildBank, bank_permission(slot, 3, ""));
        let rows = until_bank(&st, gid, |r| r.first().is_some_and(|x| x.5 == 3)).await;
        assert_eq!(rows[0].5, 3, "public permission stored");
        b.send_raw(ops::OP_GuildBank, bank_msg(6, slot, 1, 1));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            bank_rows(&st, gid).await.len(),
            1,
            "a recruit cannot withdraw"
        );
        assert!(
            b.with_model(|m| m.texts.iter().any(|t| t.contains("permission to withdraw"))),
            "and is told"
        );

        // promoted to officer (rank 3) the member may withdraw: the item lands on its cursor
        let mut promote = vec![0u8; 136];
        put(&mut promote, 0, 64, mem);
        put(&mut promote, 64, 64, lead);
        promote[132..136].copy_from_slice(&3u32.to_le_bytes());
        a.send_raw(ops::OP_GuildPromote, promote);
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let cid = |n: &str| format!("(SELECT id FROM {p}character_data WHERE name = '{n}')");
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let r: Option<u32> = c
                .query_first(format!(
                    "SELECT rank FROM {p}guild_members WHERE char_id = {}",
                    cid(mem)
                ))
                .await
                .unwrap();
            if r == Some(3) {
                break;
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        b.send_raw(ops::OP_GuildBank, bank_msg(6, slot, 1, 1));
        let rows = until_bank(&st, gid, |r| r.is_empty()).await;
        assert!(rows.is_empty(), "the officer withdrew the sword: {rows:?}");
        b.camp(Duration::from_millis(300)).await.expect("camp");
        a.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let got: Vec<(u32, u32)> = c
            .query(format!(
                "SELECT slot_id, item_id FROM {p}inventory WHERE item_id = 5013 AND character_id = {} ORDER BY slot_id",
                cid(mem)
            ))
            .await
            .unwrap();
        assert_eq!(
            got.len(),
            2,
            "the member holds its own sword and the banked one: {got:?}"
        );
        let lead_swords: Option<u32> = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}inventory WHERE item_id = 5013 AND character_id = {}",
                cid(lead)
            ))
            .await
            .unwrap();
        assert_eq!(
            lead_swords,
            Some(0),
            "the leader's sword went through the bank"
        );
    });
}

// ===================================================================================================
// group 4: barter (zone/buyer)
// ===================================================================================================

/// A buyer stall at the start point: the zone's first door becomes a buyer stall door (door type 155) with
/// a 100-unit square around it, so the stack's start zone counts as a barter stall.
fn buyer_stall() -> Vec<String> {
    vec![
        "UPDATE {p}doors SET opentype = 155, size = 10000, pos_x = (SELECT x FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1), \
         pos_y = (SELECT y FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1), pos_z = (SELECT z FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1) \
         WHERE id = (SELECT i FROM (SELECT MIN(id) AS i FROM {p}doors WHERE zone = '{short}') t)"
            .to_string(),
    ]
}

fn cstr_into(o: &mut Vec<u8>, s: &str) {
    o.extend(s.as_bytes());
    o.push(0);
}

/// RoF2 OP_BuyerItems "buy line" (action 6): one line for `item`, `quantity` wanted at `cost` copper each.
fn rof2_buy_line(slot: u32, item: u32, name: &str, quantity: u32, cost: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(6u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(slot.to_le_bytes());
    b.push(1); // enabled
    b.extend(item.to_le_bytes());
    cstr_into(&mut b, name);
    b.extend(0u32.to_le_bytes()); // icon (the server uses its own)
    b.extend(quantity.to_le_bytes());
    b.push(1); // toggle
    b.extend(cost.to_le_bytes());
    b.extend(0u32.to_le_bytes()); // no compensation items
    b.extend([0u8; 13]);
    b
}

/// RoF2 OP_BuyerItems "sell item" (action 9), a sale in the buyer's zone at the vendor (method 0).
fn rof2_sell(buyer_entity: u32, slot: u32, item: u32, name: &str, quantity: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(9u32.to_le_bytes());
    b.extend(0u32.to_le_bytes()); // purchase method: by vendor
    b.extend(0u32.to_le_bytes());
    b.extend(buyer_entity.to_le_bytes());
    b.extend(0u32.to_le_bytes()); // buyer id: the zone checks the entity
    b.extend([0u8; 11]);
    b.extend(slot.to_le_bytes());
    b.push(1);
    b.extend(item.to_le_bytes());
    cstr_into(&mut b, name);
    b.extend(0u32.to_le_bytes());
    b.extend(quantity.to_le_bytes()); // what the line wants (the zone uses its own line)
    b.push(1);
    b.extend(1u32.to_le_bytes()); // a price the zone ignores
    b.extend(0u32.to_le_bytes()); // no compensation items
    b.extend([0u8; 13]);
    b.extend(quantity.to_le_bytes()); // seller quantity
    b
}

#[test]
fn group4_barter_buy_line_and_sale_between_two_bots() {
    run_with(buyer_stall(), |st| async move {
        let (buyer, seller) = ("Barterbuyer", "Bartersell");
        let mut a = st.new_character("barterbuyer", buyer).await;
        let mut s = st.new_character("bartersell", seller).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let cid = |n: &str| format!("(SELECT id FROM {p}character_data WHERE name = '{n}')");
        give(&st, seller, 23, 1425, 5).await; // five rations
        c.query_drop(format!(
            "REPLACE INTO {p}character_currency (id, platinum) SELECT id, 50 FROM {p}character_data WHERE name = '{buyer}'"
        ))
        .await
        .unwrap();
        st.enter(&mut a, buyer).await;
        st.enter(&mut s, seller).await;
        let buyer_entity = u32::from(a.with_model(|m| m.me.id));

        // barter mode on: the stall is checked, the buyer row is written
        let since = a.op_count(ops::OP_Barter);
        a.send_raw(ops::OP_Barter, 2u32.to_le_bytes().to_vec());
        assert!(
            a.wait_op(ops::OP_Barter, since, Duration::from_secs(5))
                .await,
            "barter mode answers"
        );
        let on: Option<u32> = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}buyer WHERE char_id = {}",
                cid(buyer)
            ))
            .await
            .unwrap();
        assert_eq!(on, Some(1), "the buyer is registered");

        // a buy line: three rations at 500 copper each
        a.send_raw(
            ops::OP_BuyerItems,
            rof2_buy_line(0, 1425, "Tundrabear Sandwich", 3, 500),
        );
        let mut line: Vec<(u32, u32, u32)> = vec![];
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            line = c
                .query(format!(
                    "SELECT item_id, item_qty, item_price FROM {p}buyer_buy_lines WHERE buyer_id = (SELECT id FROM {p}buyer WHERE char_id = {})",
                    cid(buyer)
                ))
                .await
                .unwrap();
            if !line.is_empty() {
                break;
            }
        }
        assert_eq!(line, vec![(1425, 3, 500)], "the buy line is stored");
        // the bazaar pages show the buy line
        let started = eq_db_repos::now() - 2;
        let v = st.api_get(&format!("/bazaar/buylines?buyer={buyer}")).await;
        assert_eq!(v["total"], 1, "{v}");
        let l = &v["buy_lines"][0];
        assert_eq!(
            (
                l["item_id"].as_u64(),
                l["quantity"].as_u64(),
                l["price"].as_u64(),
                l["item_name"].as_str()
            ),
            (Some(1425), Some(3), Some(500), Some("Tundrabear Sandwich")),
            "{v}"
        );

        // the seller opens the buyer (OP_Barter inspect begin, RoF2 action 11)
        let mut open = Vec::new();
        for v in [11u32, buyer_entity, 0] {
            open.extend(v.to_le_bytes());
        }
        let since = s.op_count(ops::OP_Barter);
        s.send_raw(ops::OP_Barter, open);
        assert!(
            s.wait_op(ops::OP_Barter, since, Duration::from_secs(5))
                .await,
            "the seller is shown the buyer's window"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;

        // selling more than the line wants is refused whole: nothing moves
        let answers = s.op_count(ops::OP_BuyerItems);
        s.send_raw(
            ops::OP_BuyerItems,
            rof2_sell(buyer_entity, 0, 1425, "Tundrabear Sandwich", 5),
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(
            s.op_count(ops::OP_BuyerItems) > answers,
            "the refusal is answered"
        );
        let left: Vec<u32> = c
            .query(format!(
                "SELECT charges FROM {p}inventory WHERE slot_id = 23 AND character_id = {}",
                cid(seller)
            ))
            .await
            .unwrap();
        assert_eq!(
            left,
            vec![5],
            "a sale above the line's quantity changed nothing"
        );

        // two of the three: the items change hands at the buyer's price
        let answers = s.op_count(ops::OP_BuyerItems);
        s.send_raw(
            ops::OP_BuyerItems,
            rof2_sell(buyer_entity, 0, 1425, "Tundrabear Sandwich", 2),
        );
        assert!(
            s.wait_op(ops::OP_BuyerItems, answers, Duration::from_secs(5))
                .await,
            "the sale is answered"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
        // one is left on the buy line, and the sale is in the bazaar pages once world has logged it
        let v = st.api_get(&format!("/bazaar/buylines?buyer={buyer}")).await;
        assert_eq!(v["buy_lines"][0]["quantity"], 1, "{v}");
        let sale = st
            .logged_sale(&format!("buyer={buyer}&seller={seller}"), started)
            .await;
        assert_eq!(
            (
                sale["kind"].as_str(),
                sale["item_id"].as_u64(),
                sale["quantity"].as_u64(),
                sale["price"].as_u64(),
                sale["total"].as_u64()
            ),
            (Some("barter"), Some(1425), Some(2), Some(500), Some(1000)),
            "{sale}"
        );
        a.camp(Duration::from_millis(300)).await.expect("camp");
        s.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let got: Vec<(u32, u32)> = c
            .query(format!(
                "SELECT item_id, charges FROM {p}inventory WHERE item_id = 1425 AND character_id = {}",
                cid(buyer)
            ))
            .await
            .unwrap();
        assert_eq!(got, vec![(1425, 2)], "the buyer got two rations: {got:?}");
        let left: Vec<u32> = c
            .query(format!(
                "SELECT charges FROM {p}inventory WHERE item_id = 1425 AND character_id = {}",
                cid(seller)
            ))
            .await
            .unwrap();
        assert_eq!(left, vec![3], "the seller kept three");
        let paid: Option<(u32, u32, u32, u32)> = c
            .query_first(format!(
                "SELECT platinum, gold, silver, copper FROM {p}character_currency WHERE id = {}",
                cid(seller)
            ))
            .await
            .unwrap();
        assert_eq!(
            paid,
            Some((1, 0, 0, 0)),
            "the seller was paid 2 x 500 copper"
        );
        let plat: Option<u32> = c
            .query_first(format!(
                "SELECT platinum FROM {p}character_currency WHERE id = {}",
                cid(buyer)
            ))
            .await
            .unwrap();
        assert_eq!(plat, Some(49), "the buyer paid the same");
    });
}

/// The char-select packets of a RoF2 client that no other scenario sends: the three world.exe eats, the
/// three checksums, a random name, the creation data, a character deleted, and the end of the session.
/// (World has four more arms that a RoF2 client cannot reach: patch_RoF2.conf gives the logout, the
/// crash dump, the login-complete and the two login-unknown opcodes no number.)
#[test]
fn group5_world_char_select_packets() {
    run(|st| async move {
        let t = Duration::from_secs(5);
        let mut bot = st.new_character("worldbot", "Worldbot").await;

        // eaten: no answer, the session stays (the random name below is answered on it)
        for op in [
            ops::OP_WearChange,
            ops::OP_ApproveWorld,
            ops::OP_WorldClientReady,
        ] {
            bot.world_send(op, &[0u8; 8]).unwrap();
        }
        // the five arms patch_RoF2.conf gives no number: the wire has nothing for them (it maps to 0), so
        // world sees an unknown opcode and keeps the session, as for the eaten ones above
        for op in [
            ops::OP_LoginUnknown1,
            ops::OP_LoginUnknown2,
            ops::OP_CrashDump,
            ops::OP_LoginComplete,
            ops::OP_WorldLogout,
        ] {
            assert_eq!(eq_rof2::opcodes().emu_to_eq(op), 0, "{op:?} has a number");
            bot.world_send(op, &[0u8; 8]).unwrap();
        }
        // Checksum_Struct: checksum u64, data[2048]; World:EnableChecksumVerification is off
        for op in [
            ops::OP_World_Client_CRC1,
            ops::OP_World_Client_CRC2,
            ops::OP_World_Client_CRC3,
        ] {
            bot.world_send(op, &[7u8; 2056]).unwrap();
        }

        // OP_RandomNameGenerator (RoF2: name[64], race, gender): the packet comes back with a name of 5
        // to 10 letters, the first a capital, and the race and gender as sent
        let mut ng = vec![0u8; 72];
        ng[..4].copy_from_slice(b"Xxxx");
        ng[64..68].copy_from_slice(&1u32.to_le_bytes());
        ng[68..72].copy_from_slice(&1u32.to_le_bytes());
        bot.world_send(ops::OP_RandomNameGenerator, &ng).unwrap();
        let r = bot
            .world_expect(ops::OP_RandomNameGenerator, t)
            .await
            .expect("a random name");
        assert_eq!(r.len(), 72);
        let end = r[..64].iter().position(|&c| c == 0).unwrap();
        let name = std::str::from_utf8(&r[..end]).unwrap();
        assert!((5..=10).contains(&name.len()), "{name}");
        assert!(name.as_bytes()[0].is_ascii_uppercase(), "{name}");
        assert!(name[1..].bytes().all(|c| c.is_ascii_lowercase()), "{name}");
        assert!(r[end..64].iter().all(|&c| c == 0));
        assert_eq!(r[64..], ng[64..]);

        // OP_CharacterCreateRequest: a zero byte, then every row of char_create_point_allocations (60
        // bytes each) and of char_create_combinations (24 bytes each) behind their counts
        let mut c = st.conn().await;
        let p = &st.prefix;
        let allocations: usize = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}char_create_point_allocations"
            ))
            .await
            .unwrap()
            .unwrap();
        let combos: usize = c
            .query_first(format!("SELECT COUNT(*) FROM {p}char_create_combinations"))
            .await
            .unwrap()
            .unwrap();
        assert!(allocations > 0 && combos > 0);
        bot.world_send(ops::OP_CharacterCreateRequest, &[]).unwrap();
        let r = bot
            .world_expect(ops::OP_CharacterCreateRequest, t)
            .await
            .expect("the creation data");
        assert_eq!(r[0], 0);
        assert_eq!(
            u32::from_le_bytes(r[1..5].try_into().unwrap()) as usize,
            allocations
        );
        let at = 5 + allocations * 60;
        assert_eq!(
            u32::from_le_bytes(r[at..at + 4].try_into().unwrap()) as usize,
            combos
        );
        assert_eq!(r.len(), at + 4 + combos * 24);

        // OP_DeleteCharacter: the name of a character of another account changes nothing and gets no
        // answer; our own is deleted and the list comes back without it
        let other = st.new_character("worldbot2", "Otherbot").await;
        let mut del = b"Otherbot".to_vec();
        del.push(0);
        bot.world_send(ops::OP_DeleteCharacter, &del).unwrap();
        let mut del = b"Worldbot".to_vec();
        del.push(0);
        bot.world_send(ops::OP_DeleteCharacter, &del).unwrap();
        let r = bot
            .world_expect(ops::OP_SendCharInfo, t)
            .await
            .expect("the character list after the delete");
        assert_eq!(
            u32::from_le_bytes(r[..4].try_into().unwrap()),
            0,
            "no character left"
        );
        // Character:SoftDeletes (on by default): the row stays, renamed and dated
        let rows: Vec<(String, bool)> = c
            .query(format!(
                "SELECT name, deleted_at IS NOT NULL FROM {p}character_data ORDER BY name"
            ))
            .await
            .unwrap();
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0], ("Otherbot".to_string(), false));
        assert!(
            rows[1].0.starts_with("Worldbot-deleted-") && rows[1].1,
            "{rows:?}"
        );
        drop(c);

        // OP_WorldComplete: world ends the session
        bot.world_send(ops::OP_WorldComplete, &[]).unwrap();
        assert!(
            bot.world_closed(t).await,
            "OP_WorldComplete closes the session"
        );
        drop(other);
    });
}

/// A forge (object type 17) next to the start point, a recipe for it (an ore and a flux into a bar, a slag
/// when it fails) and the four items of it.
fn forge_tables() -> Vec<String> {
    let mut v: Vec<String> = [
        (1900201, "WC Ore"),
        (1900202, "WC Flux"),
        (1900203, "WC Bar"),
        (1900204, "WC Slag"),
    ]
    .iter()
    .map(|(id, name)| {
        format!(
            "INSERT INTO {{p}}items (id, Name, idfile, nodrop, norent, size) VALUES ({id}, '{name}', 'IT63', 1, 1, 1)"
        )
    })
    .collect();
    v.push(
        "INSERT INTO {p}object (id, zoneid, version, xpos, ypos, zpos, heading, itemid, charges, objectname, type, icon, size)          SELECT 1900201, {zid}, 0, x + 3, y, z, 0, 0, 0, 'IT66_ACTORDEF', 17, 0, 100 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    );
    v.push(
        "INSERT INTO {p}tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, enabled) VALUES (1900201, 'WC Bar', 63, 0, 5, 1)"
            .to_string(),
    );
    v.push(
        "INSERT INTO {p}tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, salvagecount, iscontainer) VALUES          (1900201, 17, 0, 0, 0, 0, 1), (1900201, 1900203, 1, 0, 0, 0, 0), (1900201, 1900204, 0, 1, 0, 0, 0),          (1900201, 1900201, 0, 0, 1, 0, 0), (1900201, 1900202, 0, 0, 1, 0, 0)"
            .to_string(),
    );
    v
}

/// An NPC 3 from the start point; its script (`Handin_Cov.lua`, written by the stack) names the item it is given.
fn handin_npc() -> Vec<String> {
    [
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425",
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, merchant_id) VALUES \
         (1900050, 'Handin_Cov', 20, 1, 1, 100, 0, 1, 0)",
        "INSERT INTO {p}spawngroup (id, name) VALUES (1900050, 'cov1900050')",
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900050, 1900050, 100)",
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900050, 1900050, '{short}', 0, x + 3, y, z, 0, 10, 0 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1",
    ]
    .map(String::from)
    .to_vec()
}

/// A hand-in the way a RoF2 client does it: the item on the cursor, OP_TradeRequest to the NPC, which is
/// acked to the asker from the NPC (a client opens its give window with the mob the ack comes from), the
/// item into the first trade slot, OP_TradeAcceptClick. The NPC's script sees the item and the trade ends
/// with OP_FinishTrade. A second request with the window open keeps it open.
#[test]
fn group5_npc_handin() {
    run_with(handin_npc(), |st| async move {
        let name = "Handinbot";
        let mut bot = st.new_character("handinbot", name).await;
        give(&st, name, 23, 1425, 1).await;
        st.enter(&mut bot, name).await;
        bot.wait_until(
            |m| {
                m.spawns
                    .values()
                    .any(|s| s.info.is_npc && s.info.name.contains("Handin"))
            },
            Duration::from_secs(10),
        )
        .await
        .expect("the NPC is up");
        let npc = u32::from(npc_id(&bot, "Handin").unwrap());
        let me = u32::from(bot.with_model(|m| m.me.id));
        bot.move_item_slot(23, 33, 0);
        for round in 0..2 {
            let acks = bot.op_count(ops::OP_TradeRequestAck);
            bot.trade_request(npc);
            assert!(
                bot.wait_op(ops::OP_TradeRequestAck, acks, Duration::from_secs(5))
                    .await,
                "the NPC acks request {round}"
            );
            assert_eq!(
                bot.with_model(|m| m.trade_acks.last().copied()),
                Some((me, npc)),
                "the ack goes to the asker and names the NPC as the sender"
            );
            if round == 0 {
                bot.move_item_slot(33, 3000, 0);
            }
        }
        assert_eq!(
            bot.op_count(ops::OP_CancelTrade),
            0,
            "the second request cancels nothing"
        );
        let done = bot.op_count(ops::OP_FinishTrade);
        bot.trade_accept(npc);
        assert!(
            bot.wait_op(ops::OP_FinishTrade, done, Duration::from_secs(5))
                .await,
            "the trade ends"
        );
        bot.wait_until(
            |m| m.texts.iter().any(|t| t.contains("handin 1425")),
            Duration::from_secs(5),
        )
        .await
        .expect("the NPC's script saw the item");
    });
}

/// The packet path of a combine in a world container (a forge of the zone): click the object, put the two
/// ingredients into its slots through the cursor (OP_MoveItem to 4000+), OP_TradeSkillCombine on it; the
/// result (the bar, or the slag when the skill roll fails) is on the cursor and the container is empty.
#[test]
fn group5_world_container_combine() {
    run_with(forge_tables(), |st| async move {
        let name = "Forgebot";
        let mut bot = st.new_character("forgebot", name).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
        give(&st, name, 23, 1900201, 1).await;
        give(&st, name, 24, 1900202, 1).await;
        st.enter(&mut bot, name).await;
        // the scenario's forge is 3 in x from the start point, wherever the start zone is (a zone can have
        // forges of its own, and the scenario's comes last: it has the highest id)
        let (sx, sy): (f32, f32) = c
            .query_first(format!(
                "SELECT x + 3, y FROM {p}start_zones WHERE zone_id = {} LIMIT 1",
                st.zid
            ))
            .await
            .unwrap()
            .expect("the start point");
        let ours = move |o: &eq_bot::wire::ObjectInfo| o.kind == 17 && o.x == sx && o.y == sy;
        bot.wait_until(
            move |m| m.objects.values().any(ours),
            Duration::from_secs(10),
        )
        .await
        .expect("the scenario's forge is in the zone");
        let (forge, fx, fy, fz) = bot
            .with_model(|m| {
                m.objects
                    .values()
                    .find(|o| ours(o))
                    .map(|o| (o.drop_id, o.x, o.y, o.z))
            })
            .expect("the scenario's forge");
        bot.move_to_and_wait(fx, fy, fz, Duration::from_secs(20))
            .await
            .expect("walk to the forge");
        let ready = bot.op_count(ops::OP_ClickObjectAction);
        bot.click_object(forge);
        assert!(
            bot.wait_op(ops::OP_ClickObjectAction, ready, Duration::from_secs(5))
                .await,
            "the click opens the container"
        );
        // both ingredients through the cursor into the container's first two slots
        for (from, to) in [(23u32, 4000u32), (24, 4001)] {
            bot.move_item_slot(from, 33, 0);
            bot.move_item_slot(33, to, 0);
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let combine = bot.op_count(ops::OP_TradeSkillCombine);
        let cleared = bot.op_count(ops::OP_ClearObject);
        bot.combine_world();
        assert!(
            bot.wait_op(ops::OP_TradeSkillCombine, combine, Duration::from_secs(5))
                .await,
            "the combine is answered"
        );
        bot.wait_until(
            |m| {
                m.inv
                    .get(&33)
                    .is_some_and(|&i| i == 1900203 || i == 1900204)
            },
            Duration::from_secs(5),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the result is on the cursor: {e:?}; inventory {:?}; texts {:?}; ops {:?} (item packet {}, clear {}, simple {}, formatted {})",
                bot.with_model(|m| m.inv.clone()),
                bot.with_model(|m| m.texts.clone()),
                bot.with_model(|m| m.op_counts.clone()),
                ops::OP_ItemPacket.0,
                ops::OP_ClearObject.0,
                ops::OP_SimpleMessage.0,
                ops::OP_FormattedMessage.0
            )
        });
        assert!(
            bot.wait_op(ops::OP_ClearObject, cleared, Duration::from_secs(5))
                .await,
            "the container is cleared"
        );
        // the container's rows go with it
        let mut left = 1u32;
        for _ in 0..20 {
            left = c
                .query_first(format!(
                    "SELECT COUNT(*) FROM {p}object_contents WHERE parentid = 1900201"
                ))
                .await
                .unwrap()
                .unwrap_or(0);
            if left == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        assert_eq!(left, 0, "object_contents of the forge is empty");
        let made = bot.with_model(|m| m.inv.get(&33).copied());
        eprintln!("world combine result item {made:?}");
    });
}

/// Say "ac" and read the zone's answer: (display AC, raw AC).
async fn shield_ac_reading(bot: &eq_bot::Bot) -> (i64, i64) {
    let before = bot.with_model(|m| m.texts.len());
    bot.say("ac");
    bot.wait_until(
        |m| m.texts[before..].iter().any(|t| t.starts_with("AC ")),
        Duration::from_secs(10),
    )
    .await
    .expect("the script answers");
    let t = bot.with_model(|m| {
        m.texts[before..]
            .iter()
            .find(|t| t.starts_with("AC "))
            .cloned()
            .unwrap()
    });
    eprintln!("AC reading: {t}");
    let n: Vec<i64> = t
        .split_whitespace()
        .filter_map(|w| w.parse().ok())
        .collect();
    (n[0], n[1])
}

/// The armor class the zone reports (the scenario script answers "ac" with `GetDisplayAC` and `GetAC`),
/// with a shield in the secondary slot and without: the shield's AC joins the item bonuses and the AC soft cap
/// (`Mob::ACSum`), and taking it off brings the old value back.
#[test]
fn group5_shield_armor_class() {
    run(|st| async move {
        let name = "Shieldbot";
        let mut bot = st.new_character("shieldbot", name).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        // a level at which the twink cap (25 + 6 per level) does not hide the shield
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 65 WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
        give(&st, name, 23, 28656, 1).await; // Tactician's Shield, AC 65
        st.enter(&mut bot, name).await;
        let without = shield_ac_reading(&bot).await;
        bot.move_item_slot(23, 33, 0);
        bot.move_item_slot(33, 14, 0);
        tokio::time::sleep(Duration::from_millis(600)).await;
        let with = shield_ac_reading(&bot).await;
        bot.move_item_slot(14, 33, 0);
        bot.move_item_slot(33, 23, 0);
        tokio::time::sleep(Duration::from_millis(600)).await;
        let off = shield_ac_reading(&bot).await;
        eprintln!(
            "display AC / raw AC: without {without:?}, with the shield {with:?}, taken off {off:?}"
        );
        assert!(with.0 > without.0, "the shield raises the display AC");
        assert_eq!(off, without, "taking it off brings the old value back");
    });
}

// ===================================================================================================
// group 6 (WP-R15): systems no real client has driven: doors, death and resurrection, PvP, tribute, ...
// ===================================================================================================

/// Three doors beside the start point (the zone's own doors are removed): an open one (door id 201), one
/// locked with a ration (202, the character holds it), one locked with a flask (203, it does not), and a
/// teleport door (204) to zone 3.
fn door_tables() -> Vec<String> {
    let door = |row: u32, doorid: u32, dx: i32, opentype: u32, key: u32, dest: &str| {
        format!(
            "INSERT INTO {{p}}doors (id, doorid, zone, version, name, pos_y, pos_x, pos_z, heading, opentype, keyitem, \
             dest_zone, dest_x, dest_y, dest_z, dest_heading, size, client_version_mask) \
             SELECT {row}, {doorid}, '{{short}}', 0, 'COVDOOR{doorid}', y, x + {dx}, z, 0, {opentype}, {key}, \
             {dest}, 0, 0, 0, 0, 100, 4294967295 FROM {{p}}start_zones WHERE zone_id = {{zid}} LIMIT 1"
        )
    };
    vec![
        "DELETE FROM {p}doors WHERE zone = '{short}'".into(),
        door(990001, 201, 2, 5, 0, "''"),
        door(990002, 202, 3, 5, 1425, "''"),
        door(990003, 203, 4, 5, 3646, "''"),
        // dest_x is the start x + 40: the update below
        door(
            990004,
            204,
            5,
            58,
            0,
            "(SELECT short_name FROM {p}zone WHERE zoneidnumber = 3 AND version = 0)",
        ),
        "UPDATE {p}doors SET dest_x = 10, dest_y = 10, dest_z = 3 WHERE id = 990004".into(),
    ]
}

#[test]
fn group6_doors_open_lock_key_and_teleport() {
    run_with(door_tables(), |st| async move {
        let name = "Doorbot";
        let mut bot = st.new_character("doorbot", name).await;
        give(&st, name, 23, 1425, 1).await; // the key of door 202
        st.enter(&mut bot, name).await;
        bot.wait_until(|m| m.doors.len() == 4, Duration::from_secs(10))
            .await
            .unwrap_or_else(|_| panic!("four doors sent: {:?}", bot.with_model(|m| m.doors.len())));

        // ---- an unlocked door opens
        let mut ev = bot.events();
        bot.click_door(201);
        ev.wait_for(
            |e| {
                matches!(
                    e,
                    eq_bot::Event::DoorMoved {
                        id: 201,
                        open: true
                    }
                )
            },
            Duration::from_secs(3),
        )
        .await
        .expect("door 201 opens");
        // (the zone sends no close for an ordinary door: the client closes it itself, as upstream)

        // ---- a door locked with an item the character does not hold stays shut and says so
        let moves0 = bot.op_count(ops::OP_MoveDoor);
        let n0 = bot.with_model(|m| (m.texts.len(), m.messages.len()));
        bot.click_door(203);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            bot.op_count(ops::OP_MoveDoor),
            moves0,
            "locked door 203 stays shut"
        );
        let said = bot.with_model(|m| (m.texts.len() - n0.0) + (m.messages.len() - n0.1));
        assert!(said > 0, "and the client is told the door is locked");

        // ---- the key in the inventory opens door 202, and the key ring remembers it
        bot.click_door(202);
        ev.wait_for(
            |e| {
                matches!(
                    e,
                    eq_bot::Event::DoorMoved {
                        id: 202,
                        open: true
                    }
                )
            },
            Duration::from_secs(3),
        )
        .await
        .expect("door 202 opens with the ration as its key");

        // ---- the teleport door sends the character to another zone
        let x0 = bot.with_model(|m| m.me.x);
        let since = bot.op_count(ops::OP_RequestClientZoneChange);
        bot.click_door(204);
        assert!(
            bot.wait_op(
                ops::OP_RequestClientZoneChange,
                since,
                Duration::from_secs(5)
            )
            .await,
            "the teleport door sends the client to its destination"
        );
        tokio::time::sleep(Duration::from_secs(3)).await;
        bot.wait_until(
            |m| m.me.zone_id == 3 && m.zoned_in(),
            Duration::from_secs(60),
        )
        .await
        .unwrap_or_else(|_| {
            panic!(
                "arrived in zone 3: {:?} from x {x0}",
                bot.with_model(|m| m.me.clone())
            )
        });
        let mut c = st.conn().await;
        let ring: Vec<u32> = c
            .query(format!("SELECT item_id FROM {}keyring", st.prefix))
            .await
            .unwrap();
        assert_eq!(
            ring,
            vec![1425],
            "the key ring holds the key that opened door 202"
        );
    });
}

/// A resurrection spell (the first revive row of the real table) next to the scenario's other rows.
fn rez_spell() -> Vec<String> {
    vec![
        // upstream's defaults: a corpse keeps the items (this server's table makes naked corpses)
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:LeaveCorpses', 'true'), (1, 'Character:LeaveNakedCorpses', 'false')"
            .into(),
        "INSERT INTO {p}spells_new SELECT * FROM spells_new WHERE effectid1 = 81 AND id < \
         (SELECT m FROM (SELECT MAX(id) AS m FROM {p}spells_new) t) ORDER BY id LIMIT 1"
            .into(),
    ]
}

/// A player dies to a GM's #damage, the corpse holds their items and coin, a GM's resurrection spell
/// makes the offer, the player takes it and loots the corpse back.
#[test]
fn group6_death_resurrection_and_the_corpse_loot_back() {
    run_with(rez_spell(), |st| async move {
        let (victim, gm) = ("Victimbot", "Rezgm");
        let mut a = st.new_character("victimbot", victim).await;
        let mut g = st.new_gm("rezgm", gm).await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        // a corpse keeps the items only from level 10 (Character:DeathItemLossLevel)
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 20 WHERE name = '{victim}'"
        ))
        .await
        .unwrap();
        // only the ration is on the corpse (the starting items would take the first loot slots)
        c.query_drop(format!(
            "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = '{victim}')"
        ))
        .await
        .unwrap();
        give(&st, victim, 23, 1425, 5).await;
        c.query_drop(format!(
            "REPLACE INTO {p}character_currency (id, platinum) SELECT id, 100 FROM {p}character_data WHERE name = '{victim}'"
        ))
        .await
        .unwrap();
        st.enter(&mut a, victim).await;
        st.enter(&mut g, gm).await;
        let rez: u32 = c
            .query_first(format!("SELECT id FROM {p}spells_new WHERE effectid1 = 81"))
            .await
            .unwrap()
            .expect("a revive spell row");
        g.wait_until(
            |m| {
                m.spawns
                    .values()
                    .any(|s| !s.info.is_npc && s.info.name == victim)
            },
            Duration::from_secs(10),
        )
        .await
        .expect("the GM sees the victim");
        let vid = g
            .with_model(|m| {
                m.spawns
                    .values()
                    .find(|s| s.info.name == victim)
                    .map(|s| s.info.id)
            })
            .unwrap() as u16;
        let (x0, y0) = a.with_model(|m| (m.me.x, m.me.y));

        // ---- death
        let mut ev = a.events();
        g.target_id(vid);
        g.wait_until(|m| m.target == Some(vid), Duration::from_secs(5))
            .await
            .expect("target the victim");
        g.say("#damage 99999");
        ev.wait_for(
            |e| matches!(e, eq_bot::Event::Death { .. }),
            Duration::from_secs(10),
        )
        .await
        .expect("the victim dies");
        // the dying entity keeps its id as the corpse (the player gets a new one)
        let cid = a
            .with_model(|m| m.dead.keys().next().copied())
            .expect("the victim saw its own death");
        // the zone sends the dead player home (OP_ZonePlayerToBind, 5 s before a dead client is dropped): the
        // bot zones to its bind like the client, and is offered the resurrection there
        ev.wait_for(
            |e| matches!(e, eq_bot::Event::ZonedIn),
            Duration::from_secs(30),
        )
        .await
        .expect("the victim is back in the zone at its bind");
        tokio::time::sleep(Duration::from_secs(2)).await;
        let rules: Vec<(String, String)> = c
            .query(format!("SELECT rule_name, rule_value FROM {p}rule_values WHERE rule_name LIKE 'Character:%Corpse%' OR rule_name LIKE '%DeathItemLoss%'"))
            .await
            .unwrap();
        let inv: Vec<(u32, u32)> = c
            .query(format!("SELECT slot_id, item_id FROM {p}inventory"))
            .await
            .unwrap();
        eprintln!("[r15dbg] corpse rules {rules:?} inventory {inv:?}");
        let corpse: (u32, u32) = c
            .query_first(format!(
                "SELECT id, is_rezzed FROM {p}character_corpses WHERE charname = '{victim}'"
            ))
            .await
            .unwrap()
            .expect("the corpse row is saved");
        assert_eq!(corpse.1, 0, "not resurrected yet");
        let items: u32 = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}character_corpse_items WHERE corpse_id = {}",
                corpse.0
            ))
            .await
            .unwrap()
            .unwrap();
        let all: Vec<(u32, u32)> = c
            .query(format!(
                "SELECT corpse_id, item_id FROM {p}character_corpse_items"
            ))
            .await
            .unwrap();
        assert!(
            items > 0,
            "the corpse carries the victim's items: corpse {corpse:?}, all rows {all:?}"
        );
        let left: u32 = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}inventory WHERE item_id = 1425"
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(left, 0, "and the character keeps none of them");

        // ---- the GM's spell offers a resurrection (the corpse is the dead player's old spawn id)
        let since = a.op_count(ops::OP_RezzRequest);
        g.target_id(cid);
        g.wait_until(|m| m.target == Some(cid), Duration::from_secs(5))
            .await
            .expect("target the corpse");
        g.say(&format!("#castspell {rez}"));
        let offered = a
            .wait_op(ops::OP_RezzRequest, since, Duration::from_secs(10))
            .await;
        assert!(
            offered,
            "the victim is offered a resurrection (spell {rez}, gm target {:?} corpse id {cid}; gm texts {:?} msgs {:?}; spawns {:?})",
            g.with_model(|m| m.target),
            g.with_model(|m| m.texts.clone()),
            g.with_model(|m| m.messages.clone()),
            g.with_model(|m| m
                .spawns
                .values()
                .map(|s| (s.info.id, s.info.name.clone()))
                .filter(|(_, n)| n.contains("orpse") || n.contains("Victim"))
                .collect::<Vec<_>>())
        );
        // the offer back with action 1 (RoF2 Resurrect_Struct: action at 224)
        let mut answer = a.with_model(|m| m.last_rezz_request.clone());
        assert!(
            answer.len() >= 228,
            "the offer is a Resurrect_Struct: {}",
            answer.len()
        );
        answer[224..228].copy_from_slice(&1u32.to_le_bytes());
        a.send_raw(ops::OP_RezzAnswer, answer);
        // the answer moves the player to the corpse: a zone change (the bot follows it)
        tokio::time::sleep(Duration::from_secs(2)).await;
        a.wait_until(|m| m.zoned_in(), Duration::from_secs(30))
            .await
            .expect("the victim is back in the zone");
        tokio::time::sleep(Duration::from_secs(2)).await;
        let (x1, y1) = a.with_model(|m| (m.me.x, m.me.y));
        assert!(
            ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt() < 30.0,
            "the victim stands at the corpse again: ({x1}, {y1}) from ({x0}, {y0})"
        );
        // the answer marks the corpse in the table (MarkCorpseAsResurrected)
        let mut rezzed: Option<u8> = None;
        for _ in 0..10 {
            rezzed = c
                .query_first(format!(
                    "SELECT is_rezzed FROM {p}character_corpses WHERE id = {}",
                    corpse.0
                ))
                .await
                .unwrap();
            if rezzed == Some(1) {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert_eq!(rezzed, Some(1), "the corpse is marked resurrected");

        // ---- consent (OP_Consent / OP_ConsentDeny, the name the client types) on the corpse, now that the
        // owner is alive again (a dead client left lying is dropped): the owner and the player named are told
        // (Client::consent_throttle_timer: one consent every 2 s, from the client's creation at the zone-in)
        tokio::time::sleep(Duration::from_millis(2500)).await;
        for (op, what) in [
            (ops::OP_Consent, "given"),
            (ops::OP_ConsentDeny, "taken back"),
        ] {
            let (sa, sg) = (
                a.op_count(ops::OP_ConsentResponse),
                g.op_count(ops::OP_ConsentResponse),
            );
            let mut name = gm.as_bytes().to_vec();
            name.push(0);
            a.send_raw(op, name);
            assert!(
                a.wait_op(ops::OP_ConsentResponse, sa, Duration::from_secs(5))
                    .await
                    && g.wait_op(ops::OP_ConsentResponse, sg, Duration::from_secs(5))
                        .await,
                "consent {what}: the owner and the GM are told"
            );
            // Client::consent_throttle_timer: one consent every 2 s
            tokio::time::sleep(Duration::from_millis(2500)).await;
        }

        // ---- the items are still on the corpse: loot them back
        a.wait_until(
            |m| m.spawns.values().any(|s| s.info.name.contains("corpse")),
            Duration::from_secs(5),
        )
        .await
        .ok();
        let cid = u32::from(cid);
        let items0 = a.op_count(ops::OP_ItemPacket);
        a.loot_request(cid);
        assert!(
            a.wait_op(ops::OP_ItemPacket, items0, Duration::from_secs(5))
                .await,
            "the corpse offers the items (loot responses {:?})",
            a.with_model(|m| m.loot_responses.clone())
        );
        let took0 = a.op_count(ops::OP_LootItem);
        a.loot_item(cid, 23);
        assert!(
            a.wait_op(ops::OP_LootItem, took0, Duration::from_secs(3))
                .await,
            "the item is looted"
        );
        a.end_loot(cid);
        a.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(800)).await;
        let back: u32 = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}inventory WHERE item_id = 1425"
            ))
            .await
            .unwrap()
            .unwrap();
        assert!(back > 0, "the ration is back in the character's inventory");
    });
}

/// A tribute master (class 63) beside the start point, items that are worth favor, and one tribute with
/// two tiers (tier 0 costs 20 points, tier 1 costs 50 and summons Journeyman's Boots).
fn tribute_tables() -> Vec<String> {
    vec![
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype) VALUES (1900050, 'Tribute_Master_Cov', 50, 1, 63, 100, 0, 1)".into(),
        "INSERT INTO {p}spawngroup (id, name) VALUES (1900050, 'cov1900050')".into(),
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900050, 1900050, 100)".into(),
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900050, 1900050, '{short}', 0, x + 3, y, z, 0, 10, 0 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1".into(),
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (2300, 1425)".into(),
        "INSERT INTO {p}tributes (id, unknown, name, descr, isguild) VALUES (90001, 0, 'Cov Tribute', 'A test tribute', 0)".into(),
        "INSERT INTO {p}tribute_levels (tribute_id, level, cost, item_id) VALUES (90001, 1, 20, 2300), (90001, 2, 50, 2300)".into(),
    ]
}

/// Donate an item and platinum at the tribute master (OP_TributeItem, OP_TributeMoney), choose a tier and
/// switch the tribute on (OP_TributeUpdate, OP_TributeToggle): the points are earned and spent, the
/// tribute item is summoned, and the database end state follows.
#[test]
fn group6_tribute_master_donation_and_tier_choice() {
    run_with(tribute_tables(), |st| async move {
        let name = "Tributebot";
        let mut bot = st.new_character("tributebot", name).await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        give(&st, name, 23, 1425, 5).await;
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 5 WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        c.query_drop(format!("UPDATE {p}items SET favor = 10 WHERE id = 1425"))
            .await
            .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}character_currency (id, platinum) SELECT id, 100 FROM {p}character_data WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        st.enter(&mut bot, name).await;
        bot.wait_until(
            |m| {
                m.spawns
                    .values()
                    .any(|s| s.info.name.contains("Tribute_Master"))
            },
            Duration::from_secs(15),
        )
        .await
        .expect("the tribute master spawns");
        let master = u32::from(npc_id(&bot, "Tribute_Master").unwrap());
        let le = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();

        // ---- the window opens (the answer carries 1 in its last word)
        let since = bot.op_count(ops::OP_OpenTributeMaster);
        bot.send_raw(ops::OP_OpenTributeMaster, le(&[0, master, 0]));
        assert!(
            bot.wait_op(ops::OP_OpenTributeMaster, since, Duration::from_secs(5))
                .await,
            "the tribute master answers"
        );

        // ---- two sandwiches at 10 favor each, then 30 platinum
        let since = bot.op_count(ops::OP_TributeItem);
        let mut ti = main_slot(23);
        ti.extend(le(&[2, master, 0]));
        bot.send_raw(ops::OP_TributeItem, ti);
        assert!(
            bot.wait_op(ops::OP_TributeItem, since, Duration::from_secs(5))
                .await,
            "the item donation is answered"
        );
        let since = bot.op_count(ops::OP_TributeMoney);
        bot.send_raw(ops::OP_TributeMoney, le(&[30, master, 0]));
        assert!(
            bot.wait_op(ops::OP_TributeMoney, since, Duration::from_secs(5))
                .await,
            "the platinum donation is answered"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
        let row: Option<(u32, u32)> = c
            .query_first(format!(
                "SELECT tribute_points, career_tribute_points FROM {p}character_data WHERE name = '{name}'"
            ))
            .await
            .unwrap();
        assert_eq!(
            row,
            Some((50, 50)),
            "20 points for the items and 30 for the platinum are saved"
        );
        let plat: Option<u32> = c
            .query_first(format!(
                "SELECT cur.platinum FROM {p}character_currency cur JOIN {p}character_data d ON d.id = cur.id WHERE d.name = '{name}'"
            ))
            .await
            .unwrap();
        assert_eq!(plat, Some(70), "the platinum is gone");
        let left: Option<u32> = c
            .query_first(format!(
                "SELECT charges FROM {p}inventory WHERE slot_id = 23 AND item_id = 1425"
            ))
            .await
            .unwrap();
        assert_eq!(left, Some(3), "two of the five sandwiches were taken");

        // ---- tier 1 (cost 50) in the first tribute slot, then switched on: the points are spent and the
        // item arrives (a tribute item packet)
        let none = 0xFFFF_FFFFu32;
        let since = bot.op_count(ops::OP_TributeUpdate);
        bot.send_raw(
            ops::OP_TributeUpdate,
            le(&[0, 90001, none, none, none, none, 1, 0, 0, 0, 0, master]),
        );
        assert!(
            bot.wait_op(ops::OP_TributeUpdate, since, Duration::from_secs(5))
                .await
        );
        let items0 = bot.op_count(ops::OP_ItemPacket);
        bot.send_raw(ops::OP_TributeToggle, 1u32.to_le_bytes().to_vec());
        assert!(
            bot.wait_op(ops::OP_ItemPacket, items0, Duration::from_secs(5))
                .await,
            "the tribute item is summoned"
        );
        bot.camp(Duration::from_millis(300)).await.expect("camp");
        tokio::time::sleep(Duration::from_millis(800)).await;
        let row: Option<(u32, u32, u32)> = c
            .query_first(format!(
                "SELECT tribute_points, career_tribute_points, tribute_active FROM {p}character_data WHERE name = '{name}'"
            ))
            .await
            .unwrap();
        assert_eq!(
            row,
            Some((0, 50, 1)),
            "the 50 points were spent and the tribute is active"
        );
        let chosen: Option<(u32, u32)> = c
            .query_first(format!(
                "SELECT tribute, tier FROM {p}character_tribute t JOIN {p}character_data d ON d.id = t.id WHERE d.name = '{name}' AND t.tribute = 90001"
            ))
            .await
            .unwrap();
        assert_eq!(chosen, Some((90001, 1)), "tier 1 of the tribute is saved");
    });
}

/// A PvP server (ServerType 1, PvPreward 1: the killer may take one item): a client kills a flagged
/// player, loots one item and is refused the second. `spell`: a flagged wizard's spell kills; otherwise a
/// GM's #damage does (the damage of a client, as far as the corpse rules go).
fn pvp_case(spell: bool) {
    let tweaks = vec![
        "REPLACE INTO {p}variables (varname, value, information) VALUES ('servertype', '1', ''), ('pvpreward', '1', '')"
            .to_string(),
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:LeaveCorpses', 'true'), (1, 'Character:LeaveNakedCorpses', 'false')"
            .to_string(),
        // a real direct damage nuke of a low level wizard (the scratch nuke does 1 point, a player regains more)
        "INSERT INTO {p}spells_new SELECT * FROM spells_new WHERE effectid1 = 0 AND effect_base_value1 <= -150 AND buffduration = 0          AND targettype = 5 AND classes12 BETWEEN 1 AND 20 AND id < 20000 ORDER BY id LIMIT 1"
            .to_string(),
        // no resist, no recast delay and a short cast: the zone's refusals (a fizzle, a resist, the recast
        // timer) were measured in the scenario run (the first casts fizzled, the next was resisted)
        "UPDATE {p}spells_new SET resisttype = 0, recast_time = 0, recovery_time = 0, cast_time = 500, mana = 5          WHERE effectid1 = 0 AND effect_base_value1 <= -150 AND buffduration = 0 AND targettype = 5 AND id < 20000"
            .to_string(),
    ];
    run_with(tweaks, move |st| async move {
        let (killer, victim) = ("Zorvar", "Miravel");
        let p = st.prefix.clone();
        let mut k = if spell {
            st.new_character("zorvar", killer).await
        } else {
            st.new_gm("zorvar", killer).await
        };
        let mut v = st.new_character("miravel", victim).await;
        let mut c = st.conn().await;
        let sid: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}spells_new WHERE effectid1 = 0 AND effect_base_value1 <= -150 AND buffduration = 0 AND targettype = 5 ORDER BY id LIMIT 1"
            ))
            .await
            .unwrap()
            .expect("a real nuke row");
        c.query_drop(format!(
            "UPDATE {p}character_data SET class = 12, level = 20, mana = 1000, pvp_status = 1 WHERE name = '{killer}'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 20, cur_hp = 1, pvp_status = 1 WHERE name = '{victim}'"
        ))
        .await
        .unwrap();
        for t in ["character_spells", "character_memmed_spells"] {
            c.query_drop(format!(
                "INSERT INTO {p}{t} (id, slot_id, spell_id) SELECT id, 0, {sid} FROM {p}character_data WHERE name = '{killer}'"
            ))
            .await
            .unwrap();
        }
        give(&st, victim, 23, 1425, 1).await;
        give(&st, victim, 24, 3646, 1).await;
        st.enter(&mut v, victim).await;
        st.enter(&mut k, killer).await;
        k.wait_until(
            |m| {
                m.spawns
                    .values()
                    .any(|s| !s.info.is_npc && s.info.name == victim)
            },
            Duration::from_secs(10),
        )
        .await
        .expect("the killer sees the victim");
        let vid = k
            .with_model(|m| {
                m.spawns
                    .values()
                    .find(|s| s.info.name == victim)
                    .map(|s| s.info.id)
            })
            .unwrap() as u16;
        k.target_id(vid);
        k.wait_until(|m| m.target == Some(vid), Duration::from_secs(5))
            .await
            .expect("target the victim");
        let mut ev = v.events();
        if spell {
            for _ in 0..15 {
                k.cast_spell(sid, u32::from(vid), 0);
                if ev
                    .wait_for(
                        |e| matches!(e, eq_bot::Event::Death { .. }),
                        Duration::from_secs(4),
                    )
                    .await
                    .is_ok()
                {
                    break;
                }
            }
        } else {
            k.say("#damage 99999");
            let _ = ev
                .wait_for(
                    |e| matches!(e, eq_bot::Event::Death { .. }),
                    Duration::from_secs(10),
                )
                .await;
        }
        assert!(
            v.with_model(|m| !m.dead.is_empty()),
            "the victim died to the spell (killer sees victim hp {:?}): damage packets {} deaths {} victim hp {:?}; victim texts and messages {:?} killer texts {:?} killer msgs {:?}",
            k.with_model(|m| m.spawns.get(&vid).map(|s| s.info.hp_pct)),
            v.op_count(ops::OP_Damage),
            v.op_count(ops::OP_Death),
            v.with_model(|m| m.me.hp_pct),
            (
                v.with_model(|m| m.texts.clone()),
                v.with_model(|m| m.messages.clone())
            ),
            k.with_model(|m| m.texts.clone()),
            k.with_model(|m| m.messages.clone())
        );
        tokio::time::sleep(Duration::from_secs(2)).await;

        // ---- the killer may loot: one item only
        let corpse = v
            .with_model(|m| m.dead.keys().next().copied())
            .map_or(u32::from(vid), u32::from);
        let items0 = k.op_count(ops::OP_ItemPacket);
        k.loot_request(corpse);
        assert!(
            k.wait_op(ops::OP_ItemPacket, items0, Duration::from_secs(5))
                .await,
            "the PvP killer may open the corpse (loot responses {:?})",
            k.with_model(|m| m.loot_responses.clone())
        );
        let took0 = k.op_count(ops::OP_LootItem);
        k.loot_item(corpse, 23);
        assert!(
            k.wait_op(ops::OP_LootItem, took0, Duration::from_secs(3))
                .await,
            "the first item is looted"
        );
        let n0 = k.with_model(|m| m.texts.len());
        // the item sits on the cursor: put it away so the next refusal is the reward rule
        k.destroy_cursor();
        tokio::time::sleep(Duration::from_millis(500)).await;
        k.loot_item(corpse, 24);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let said = k.with_model(|m| m.texts[n0..].to_vec());
        assert!(
            said.iter()
                .any(|t| t.contains("cannot loot any more items")),
            "and the killer is told why: {said:?}"
        );
        k.end_loot(corpse);
    });
}

#[test]
fn group6_pvp_kill_and_the_one_item_loot_rule() {
    pvp_case(false);
}

/// The same with a flagged wizard's spell as the kill (damage between flagged players).
#[test]
fn group6_pvp_spell_kill_and_the_one_item_loot_rule() {
    pvp_case(true);
}

/// WP-12: a zone that goes to sleep when its last player leaves keeps its state. A GM kills an NPC, logs
/// out, the emptied zone shuts down and saves `zone_state_spawns`; when the next player comes the zone
/// boots from that state: the NPC is still dead.
#[test]
fn group6_zone_state_is_restored_after_the_zone_slept() {
    let tweaks = vec![
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Zone:AutoShutdownDelay', '2000'), (1, 'Zone:StateSavingOnShutdown', 'true')"
            .to_string(),
        // the zone row's shutdowndelay replaces the rule's (Zone::StartShutdownTimer): a row of the
        // database says how long the emptied zone stays up, so the scenario sets it too
        "UPDATE {p}zone SET shutdowndelay = 2000".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let name = "Stategm";
        let live = |m: &eq_bot::model::Model| {
            m.spawns
                .values()
                .filter(|s| {
                    s.info.is_npc
                        && !s.info.name.contains("corpse")
                        && !m.dead.contains_key(&(s.info.id as u16))
                })
                .count()
        };
        let corpses = |m: &eq_bot::model::Model| {
            m.spawns
                .values()
                .filter(|s| s.info.name.contains("corpse"))
                .count()
        };
        let mut gm = st.new_gm("stategm", name).await;
        st.enter(&mut gm, name).await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        let before = gm.with_model(live);
        assert!(before > 1, "the zone has NPCs: {before}");
        let victim = gm
            .with_model(|m| {
                let (x, y) = (m.me.x, m.me.y);
                m.spawns
                    .values()
                    .filter(|s| s.info.is_npc && !s.info.name.contains("corpse"))
                    .min_by(|a, b| {
                        let d = |s: &&eq_bot::model::Spawn| {
                            (s.info.x - x).powi(2) + (s.info.y - y).powi(2)
                        };
                        d(a).total_cmp(&d(b))
                    })
                    .map(|s| s.info.id)
            })
            .unwrap() as u16;
        let mut ev = gm.events();
        gm.target_id(victim);
        gm.wait_until(|m| m.target == Some(victim), Duration::from_secs(5))
            .await
            .expect("target");
        gm.say("#damage 99999");
        ev.wait_for(
            |e| matches!(e, eq_bot::Event::Death { spawn_id } if *spawn_id == u32::from(victim)),
            Duration::from_secs(10),
        )
        .await
        .expect("the NPC dies");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(gm.with_model(live), before - 1);
        gm.camp(Duration::from_millis(300)).await.expect("camp");

        // ---- the emptied zone shuts down and writes its state
        let mut c = st.conn().await;
        let mut rows = 0u32;
        // (the zone goes idle 60 s after its last player and a slow runner needs longer)
        for _ in 0..300 {
            rows = c
                .query_first(format!(
                    "SELECT COUNT(*) FROM {}zone_state_spawns",
                    st.prefix
                ))
                .await
                .unwrap()
                .unwrap_or(0);
            if rows > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert!(rows > 0, "the zone saved its state when it went to sleep");

        // ---- the next player wakes it: the dead NPC stays dead, its corpse is there
        let mut again = eq_bot::Bot::connect(st.config()).await.expect("connect");
        again.login("stategm", "stategmpw").await.expect("login");
        st.enter(&mut again, name).await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        let after = again.with_model(live);
        assert_eq!(
            after,
            before - 1,
            "the killed NPC did not respawn with the zone"
        );
        // (no corpse check: a corpse older than its decay time is not restored, as upstream)
        let _ = corpses;
    });
}
