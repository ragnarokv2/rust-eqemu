//! Live fixtures for the extension headers in upstream 1d9cb5c.

use super::{with_scratch, zz};
use eq_db_repos::ext::bazaar::{BuyerLineItem, BuyerLineTradeItem};
use eq_db_repos::ext::dynamic_zones::{CharacterDzLockout, DzLockoutEntry};
use eq_db_repos::ext::guild::GuildMembershipStats;
use eq_db_repos::ext::zone_spawns::ExpModifier;
use eq_db_repos::tables::{
    buyer::Buyer, buyer_buy_lines::BuyerBuyLines, buyer_trade_items::BuyerTradeItems,
    character_data::CharacterData, character_exp_modifiers::CharacterExpModifiers,
    character_expedition_lockouts::CharacterExpeditionLockouts,
    character_instance_safereturns::CharacterInstanceSafereturns,
    dynamic_zone_lockouts::DynamicZoneLockouts, dynamic_zone_members::DynamicZoneMembers,
    dynamic_zones::DynamicZones, grid::Grid, grid_entries::GridEntries, group_id::GroupId,
    group_leaders::GroupLeaders, guild_members::GuildMembers, guild_permissions::GuildPermissions,
    guild_ranks::GuildRanks, guild_tributes::GuildTributes, guilds::Guilds,
    instance_list::InstanceList, instance_list_player::InstanceListPlayer,
    lootdrop_entries::LootdropEntries, merchantlist_temp::MerchantlistTemp, npc_types::NpcTypes,
    raid_details::RaidDetails, raid_members::RaidMembers, respawn_times::RespawnTimes,
    skill_caps::SkillCaps, spawn2::Spawn2, trader::Trader, zone::Zone,
    zone_state_spawns::ZoneStateSpawns,
};
use eq_db_repos::{Entity, Repo};
use mysql_async::prelude::Queryable;

fn scratch<T: Entity>() -> Repo<T> {
    Repo::with_table(zz(T::TABLE))
}

#[tokio::test]
async fn zone_content() {
    with_scratch(
        &["lootdrop_entries", "merchantlist_temp", "skill_caps"],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            let loot = scratch::<LootdropEntries>();
            let entry = loot.new_npc_entity();
            assert_eq!(
                (entry.item_charges, entry.equip_item, entry.multiplier),
                (1, 1, 0)
            );
            assert_eq!(
                (
                    entry.npc_max_level,
                    entry.min_expansion,
                    entry.max_expansion
                ),
                (0, 0, 0)
            );
            loot.insert_one(c, entry.clone()).await.unwrap();
            assert_eq!(loot.all(c).await.unwrap(), [entry]);

            let merchant = scratch::<MerchantlistTemp>();
            merchant
                .insert_one(
                    c,
                    MerchantlistTemp {
                        npcid: 1,
                        slot: 1,
                        itemid: 10,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(merchant.count(c, "").await.unwrap(), 1);
            merchant.clear_temporary_merchant_lists(c).await.unwrap();
            assert!(merchant.all(c).await.unwrap().is_empty());

            let skills = scratch::<SkillCaps>();
            let mut rows = Vec::new();
            for (class_id, skill_id, level, cap) in
                [(2, 1, 1, 90), (1, 2, 1, 40), (1, 1, 2, 30), (1, 1, 1, 10)]
            {
                rows.push(SkillCaps {
                    class_id,
                    skill_id,
                    level,
                    cap,
                    class_: class_id,
                    ..Default::default()
                });
            }
            skills.insert_many(c, &rows).await.unwrap();
            assert_eq!(
                skills.get_skill_cap_file_lines(c).await.unwrap(),
                ["1^1^1^10^1", "1^1^2^30^1", "1^2^1^40^1", "2^1^1^90^2"]
            );
        },
    )
    .await;
}

#[tokio::test]
async fn groups_and_raids() {
    with_scratch(
        &["group_id", "group_leaders", "raid_details", "raid_members"],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();
            let groups = scratch::<GroupId>();
            groups
                .insert_one(
                    c,
                    GroupId {
                        group_id: 10,
                        name: "Member".into(),
                        character_id: 1,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(groups.count(c, "").await.unwrap(), 1);
            groups.clear_all_groups(c).await.unwrap();
            assert!(groups.all(c).await.unwrap().is_empty());

            let leaders = scratch::<GroupLeaders>();
            leaders
                .insert_one(
                    c,
                    GroupLeaders {
                        gid: 10,
                        leadername: "Leader".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            let mut aa = [0, 0xf7, 0x2c, 0xd0, 0xff];
            assert_eq!(
                leaders.update_leadership_aa(c, &mut aa, 11).await.unwrap(),
                0
            );
            assert_eq!(aa, [0, 0xf7, 0x2c, 0xd0, 0xff]);
            assert_eq!(
                leaders.update_leadership_aa(c, &mut aa, 10).await.unwrap(),
                1
            );
            assert_eq!(aa, [b'0', b'\'', b'\\', 0, 0x2f]);
            let leader = leaders.find_one(c, 10).await.unwrap();
            assert_eq!(leader.leadershipaa, aa);
            assert_eq!(leader.leadername, "Leader");
            leaders.clear_all_group_leaders(c).await.unwrap();
            assert!(leaders.all(c).await.unwrap().is_empty());

            let raids = scratch::<RaidDetails>();
            raids
                .insert_one(
                    c,
                    RaidDetails {
                        raidid: 20,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(
                raids
                    .update_raid_marked_npc(c, 20, 123, 321, 10, 2)
                    .await
                    .unwrap(),
                1
            );
            let raid = raids.find_one(c, 20).await.unwrap();
            assert_eq!(
                (
                    raid.marked_npc_2_entity_id,
                    raid.marked_npc_2_zone_id,
                    raid.marked_npc_2_instance_id
                ),
                (123, 321, 10)
            );
            assert_eq!(raid.marked_npc_1_entity_id, 0);
            assert_eq!(
                raids
                    .update_raid_marked_npc(c, 99, 123, 321, 10, 2)
                    .await
                    .unwrap(),
                0
            );
            raids.clear_all_raid_details(c).await.unwrap();
            assert!(raids.all(c).await.unwrap().is_empty());

            let members = scratch::<RaidMembers>();
            let name = "O'Neil";
            let note = "Scout's route \\ east";
            let a = members
                .insert_one(
                    c,
                    RaidMembers {
                        raidid: 20,
                        charid: 1,
                        name: name.into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            let b = members
                .insert_one(
                    c,
                    RaidMembers {
                        raidid: 21,
                        charid: 2,
                        name: "Other".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(
                members.update_raid_note(c, 21, note, name).await.unwrap(),
                0
            );
            assert_eq!(
                members.update_raid_note(c, 20, note, name).await.unwrap(),
                1
            );
            assert_eq!(
                members.update_raid_assister(c, 20, name, 1).await.unwrap(),
                1
            );
            assert_eq!(members.update_raid_marker(c, 20, name, 1).await.unwrap(), 1);
            let row = members.find_one(c, a.id).await.unwrap();
            assert_eq!(
                (row.note.as_str(), row.is_assister, row.is_marker),
                (note, 1, 1)
            );
            let row = members.find_one(c, b.id).await.unwrap();
            assert_eq!(
                (row.note.as_str(), row.is_assister, row.is_marker),
                ("", 0, 0)
            );
            members.clear_all_raids(c).await.unwrap();
            assert!(members.all(c).await.unwrap().is_empty());
        },
    )
    .await;
}

#[tokio::test]
async fn guilds_and_tribute() {
    let tables = [
        "guilds",
        "guild_tributes",
        "guild_permissions",
        "guild_ranks",
        "guild_members",
        "character_data",
    ];
    with_scratch(&tables, |pool| async move {
        let c = &mut pool.get_conn().await.unwrap();
        let guilds = scratch::<Guilds>();
        guilds.insert_one(c, Guilds { id: 10, name: "Guild".into(), ..Default::default() }).await.unwrap();
        assert_eq!(guilds.update_favor(c, 10, 40).await.unwrap(), 1);
        assert_eq!(guilds.update_favor(c, 11, 40).await.unwrap(), 0);
        assert_eq!(guilds.find_one(c, 10).await.unwrap().favor, 40);

        let tributes = scratch::<GuildTributes>();
        tributes.insert_one(c, GuildTributes { guild_id: 10, ..Default::default() }).await.unwrap();
        assert_eq!(tributes.update_enabled(c, 10, 1).await.unwrap(), 1);
        assert_eq!(tributes.update_time_remaining(c, 10, 20).await.unwrap(), 1);
        let row = tributes.find_one(c, 10).await.unwrap();
        assert_eq!((row.enabled, row.time_remaining), (1, 20));

        let permissions = scratch::<GuildPermissions>();
        permissions.insert_many(c, &[
            GuildPermissions { guild_id: 49_999, perm_id: 5, permission: 12, ..Default::default() },
            GuildPermissions { guild_id: 50_000, perm_id: 5, permission: 12, ..Default::default() },
        ]).await.unwrap();
        let loaded = permissions.load_all(c).await.unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded["49999-5"].permission, 12);

        let ranks = scratch::<GuildRanks>();
        ranks.insert_many(c, &[
            GuildRanks { guild_id: 10, rank_: 1, title: "Leader".into() },
            GuildRanks { guild_id: 10, rank_: 2, title: "Officer".into() },
            GuildRanks { guild_id: 50_000, rank_: 1, title: "Hidden".into() },
        ]).await.unwrap();
        let title = "Guard's lead";
        assert_eq!(ranks.update_title(c, 10, 1, title).await.unwrap(), 1);
        assert_eq!(ranks.update_title(c, 10, 1, title).await.unwrap(), 1);
        assert_eq!(ranks.update_title(c, 10, 3, title).await.unwrap(), 0);
        let loaded = ranks.load_all(c).await.unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded["10-1"], title);
        assert_eq!(loaded["10-2"], "Officer");

        let characters = scratch::<CharacterData>();
        // Only the fields the upstream tribute join reads are needed.
        c.query_drop(format!(
            "INSERT INTO {} (id, name, level, deleted_at) VALUES (1, 'Guard', 11, NULL), (2, 'Retired', 22, NOW()), (3, 'Offline', 33, NULL), (4, 'Elsewhere', 44, NULL)",
            characters.table_name()
        )).await.unwrap();

        let members = scratch::<GuildMembers>();
        members.insert_many(c, &[
            GuildMembers { char_id: 1, guild_id: 10, rank_: 2, ..Default::default() },
            GuildMembers { char_id: 2, guild_id: 10, rank_: 3, tribute_enable: 1, ..Default::default() },
            GuildMembers { char_id: 3, guild_id: 10, rank_: 8, ..Default::default() },
            GuildMembers { char_id: 4, guild_id: 11, rank_: 8, tribute_enable: 1, online: 2, ..Default::default() },
        ]).await.unwrap();
        assert_eq!(members.update_enabled(c, 11, 1, 2).await.unwrap(), 0);
        assert_eq!(members.update_enabled(c, 10, 1, 2).await.unwrap(), 1);
        assert_eq!(members.update_favor(c, 11, 1, 500).await.unwrap(), 0);
        assert_eq!(members.update_favor(c, 10, 1, 500).await.unwrap(), 1);
        assert_eq!(members.update_member_rank(c, 1, 1).await.unwrap(), 1);
        assert_eq!(members.update_online(c, 1, true).await.unwrap(), 1);
        assert_eq!(members.update_banker_flag(c, 1, true).await.unwrap(), 1);
        assert_eq!(members.update_alt_flag(c, 1, true).await.unwrap(), 1);
        assert_eq!(members.update_note(c, 1, "Guard's note").await.unwrap(), 1);
        let row = members.find_one(c, 1).await.unwrap();
        assert_eq!((row.total_tribute, row.online, row.banker, row.alt), (500, 1, 1, 1));
        assert_eq!(row.public_note, "Guard's note");
        assert!(row.last_tribute > 0);

        let enabled = members.get_members_with_tribute_on(c, &characters, 10).await.unwrap();
        assert_eq!(enabled.len(), 1);
        let row = &enabled[0];
        assert_eq!((row.char_id, row.guild_id, row.tribute_enable, row.char_name.as_str(), row.char_level), (1, 10, 1, "Guard", 11));
        assert_eq!(
            members.get_guild_membership_stats(c, 10).await.unwrap(),
            GuildMembershipStats { leaders: 1, officers: 1, recruits: 1, tribute_enabled: 2, ..Default::default() },
        );
        assert_eq!(members.get_guild_membership_stats(c, 99).await.unwrap(), GuildMembershipStats::default());

        members.clear_online_status(c).await.unwrap();
        assert_eq!(members.find_one(c, 1).await.unwrap().online, 0);
        assert_eq!(members.find_one(c, 4).await.unwrap().online, 2);
    }).await;
}

#[tokio::test]
async fn instances() {
    with_scratch(
        &[
            "instance_list",
            "instance_list_player",
            "character_instance_safereturns",
        ],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();
            let instances = scratch::<InstanceList>();
            let start_time: u32 = c
                .query_first("SELECT UNIX_TIMESTAMP()")
                .await
                .unwrap()
                .unwrap();
            instances
                .insert_one(
                    c,
                    InstanceList {
                        id: 10,
                        start_time,
                        duration: 1,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(instances.update_duration(c, 10, 100).await.unwrap(), 1);
            let instance = instances.find_one(c, 10).await.unwrap();
            assert_eq!(
                (instance.duration, instance.expire_at),
                (100, u64::from(start_time) + 100)
            );
            assert!(
                (90..=100).contains(
                    &instances
                        .get_remaining_time_by_instance_id(c, 10)
                        .await
                        .unwrap()
                )
            );
            assert_eq!(
                instances
                    .get_remaining_time_by_instance_id(c, 11)
                    .await
                    .unwrap(),
                0
            );

            let players = scratch::<InstanceListPlayer>();
            assert_eq!(players.insert_or_update_many(c, &[]).await.unwrap(), 0);
            let rows = [
                InstanceListPlayer { id: 10, charid: 1 },
                InstanceListPlayer { id: 10, charid: 2 },
            ];
            assert_eq!(players.insert_or_update_many(c, &rows).await.unwrap(), 2);
            assert_eq!(players.insert_or_update_many(c, &rows).await.unwrap(), 2);
            assert!(players.replace_instance_player(c, &rows[0]).await.unwrap());
            assert_eq!(
                players
                    .get_where(c, "id = 10 ORDER BY charid")
                    .await
                    .unwrap(),
                rows
            );

            let returns = scratch::<CharacterInstanceSafereturns>();
            let mut entry = CharacterInstanceSafereturns {
                character_id: 1,
                instance_zone_id: 2,
                instance_id: 10,
                safe_zone_id: 3,
                safe_x: 0.1234567,
                safe_y: -2.5,
                safe_z: 3.75,
                safe_heading: 42.0,
                ..Default::default()
            };
            assert_eq!(
                returns.insert_one_or_update(c, &mut entry).await.unwrap(),
                entry
            );
            let id = entry.id;
            assert_ne!(id, 0);
            assert_eq!(returns.find_one(c, id).await.unwrap().safe_x, 0.123457);
            entry.safe_zone_id = 4;
            entry.instance_id = 11;
            entry.safe_heading = 12.0;
            assert_eq!(
                returns.insert_one_or_update(c, &mut entry).await.unwrap(),
                entry
            );
            assert_eq!(returns.count(c, "").await.unwrap(), 1);
            let saved = returns.find_one(c, id).await.unwrap();
            assert_eq!(
                (saved.safe_zone_id, saved.instance_id, saved.safe_heading),
                (4, 11, 12.0)
            );
        },
    )
    .await;
}

#[tokio::test]
async fn bazaar() {
    with_scratch(
        &[
            "buyer",
            "buyer_buy_lines",
            "buyer_trade_items",
            "trader",
            "character_data",
        ],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            let buyers = scratch::<Buyer>();
            let buy_lines = scratch::<BuyerBuyLines>();
            let trade_items = scratch::<BuyerTradeItems>();
            let traders = scratch::<Trader>();
            let chars = scratch::<CharacterData>();

            // Setup characters
            chars
                .insert_one(
                    c,
                    CharacterData {
                        id: 10,
                        name: "BuyerBob".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            chars
                .insert_one(
                    c,
                    CharacterData {
                        id: 20,
                        name: "TraderAlice".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();

            // 1. Buyer basic operations
            let b1 = Buyer {
                id: 1,
                char_id: 10,
                char_name: "BuyerBob".into(),
                welcome_message: "Hello bazaar".into(),
                transaction_date: 1000,
                char_zone_id: 151,
                char_zone_instance_id: 0,
                ..Default::default()
            };
            buyers.insert_one(c, b1).await.unwrap();

            assert_eq!(
                buyers.get_welcome_message(c, 10).await.unwrap(),
                "Hello bazaar"
            );
            assert!(
                buyers
                    .update_welcome_message(c, 10, "Welcome all")
                    .await
                    .unwrap()
            );
            assert_eq!(
                buyers.get_welcome_message(c, 10).await.unwrap(),
                "Welcome all"
            );

            assert_eq!(buyers.get_transaction_date(c, 10).await.unwrap(), 1000);
            assert_eq!(
                buyers.update_transaction_date(c, 10, 2000).await.unwrap(),
                1
            );
            assert_eq!(buyers.get_transaction_date(c, 10).await.unwrap(), 2000);

            // 2. BuyerBuyLines & BuyerTradeItems
            let welcome = buy_lines
                .get_welcome_data(c, buyers.table_name())
                .await
                .unwrap();
            assert_eq!(welcome.count_of_buyers, 1);
            assert_eq!(welcome.count_of_items, 1);

            let line_item = BuyerLineItem {
                slot: 1,
                item_id: 500,
                item_cost: 150,
                item_quantity: 3,
                item_icon: 10,
                item_name: "Magic Gem".into(),
                trade_items: vec![BuyerLineTradeItem {
                    item_id: 600,
                    item_quantity: 2,
                    item_icon: 11,
                    item_name: "Barter Token".into(),
                }],
            };

            let bl_id = buy_lines
                .create_buy_line(
                    c,
                    &line_item,
                    10,
                    buyers.table_name(),
                    trade_items.table_name(),
                )
                .await
                .unwrap();
            assert_ne!(bl_id, 0);

            let retrieved_lines = buy_lines
                .get_buy_lines(c, 10, trade_items.table_name())
                .await
                .unwrap();
            assert_eq!(retrieved_lines.len(), 1);
            assert_eq!(retrieved_lines[0].item_name, "Magic Gem");
            assert_eq!(retrieved_lines[0].trade_items.len(), 1);
            assert_eq!(retrieved_lines[0].trade_items[0].item_id, 600);

            let trades = trade_items
                .get_trade_items(c, 10, buy_lines.table_name())
                .await
                .unwrap();
            assert_eq!(trades.len(), 1);
            assert_eq!(trades[0].item_name, "Barter Token");

            let modified = BuyerLineItem {
                slot: 1,
                item_id: 500,
                item_cost: 200,
                item_quantity: 5,
                item_icon: 12,
                item_name: "Magic Gem".into(),
                trade_items: vec![],
            };
            assert_eq!(
                buy_lines
                    .modify_buy_line(c, &modified, 10, trade_items.table_name())
                    .await
                    .unwrap(),
                1
            );

            let search_res = buy_lines
                .search_buy_lines(
                    c,
                    "Gem",
                    10,
                    151,
                    0,
                    buyers.table_name(),
                    trade_items.table_name(),
                )
                .await
                .unwrap();
            assert_eq!(search_res.no_items, 1);
            assert_eq!(search_res.buy_line[0].item_cost, 200);
            assert_eq!(search_res.buy_line[0].buyer_name, "BuyerBob");

            // 3. Delete buy line
            assert!(
                buy_lines
                    .delete_buy_line(c, 10, Some(1), trade_items.table_name())
                    .await
                    .unwrap()
            );
            assert!(
                buy_lines
                    .get_buy_lines(c, 10, trade_items.table_name())
                    .await
                    .unwrap()
                    .is_empty()
            );

            // 4. Delete buyer
            buyers
                .insert_one(
                    c,
                    Buyer {
                        id: 2,
                        char_id: 11,
                        char_name: "BuyerTwo".into(),
                        char_zone_id: 151,
                        char_zone_instance_id: 5,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert!(
                buyers
                    .delete_buyer(c, 11, buy_lines.table_name(), trade_items.table_name())
                    .await
                    .unwrap()
            );
            assert!(
                buyers
                    .get_where(c, "char_id = 11")
                    .await
                    .unwrap()
                    .is_empty()
            );

            // 5. Delete buyers
            buyers
                .insert_one(
                    c,
                    Buyer {
                        id: 3,
                        char_id: 12,
                        char_name: "BuyerThree".into(),
                        char_zone_id: 151,
                        char_zone_instance_id: 99,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert!(
                buyers
                    .delete_buyers(c, 151, 99, buy_lines.table_name(), trade_items.table_name())
                    .await
                    .unwrap()
            );
            assert!(
                buyers
                    .get_where(c, "char_id = 12")
                    .await
                    .unwrap()
                    .is_empty()
            );

            // 6. Trader operations
            let t1 = Trader {
                id: 1,
                char_id: 20,
                item_id: 1001,
                item_sn: 777,
                item_charges: 10,
                item_cost: 5000,
                slot_id: 1,
                char_entity_id: 88,
                char_zone_id: 151,
                char_zone_instance_id: 1,
                active_transaction: 0,
                listing_date: 500,
                ..Default::default()
            };
            traders.insert_one(c, t1).await.unwrap();

            let tw = traders.get_welcome_data(c).await.unwrap();
            assert_eq!(tw.count_of_traders, 1);
            assert_eq!(tw.count_of_items, 1);

            let dt = traders
                .get_distinct_traders(c, Some(1), Some(10), chars.table_name())
                .await
                .unwrap();
            assert_eq!(dt.count, 1);
            assert_eq!(dt.traders[0].trader_name, "TraderAlice");

            let ti = traders.get_trader_item(c, 88, 1001, 5000).await.unwrap();
            assert!(ti.is_some());
            let ti = ti.unwrap();
            assert_eq!(ti.item_sn, 777);

            let by_sn = traders.get_item_by_serial_number(c, 777, 20).await.unwrap();
            assert!(by_sn.is_some());

            assert_eq!(traders.update_quantity(c, 20, 777, 20).await.unwrap(), 1);
            let updated_sn = traders
                .get_item_by_serial_number(c, 777, 20)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(updated_sn.item_charges, 20);

            assert_eq!(traders.update_item(c, 20, 6000, 1001, 0).await.unwrap(), 2);
            let updated_price = traders
                .get_item_by_serial_number(c, 777, 20)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(updated_price.item_cost, 6000);

            assert_eq!(
                traders.update_active_transaction(c, 1, true).await.unwrap(),
                1
            );
            let updated_tx = traders.find_one(c, 1).await.unwrap();
            assert_eq!(updated_tx.active_transaction, 1);

            let by_inst_sn = traders
                .get_trader_by_instance_and_serial_number(c, 1, 777, chars.table_name())
                .await
                .unwrap();
            assert!(by_inst_sn.is_some());
            assert_eq!(by_inst_sn.unwrap().trader_name, "TraderAlice");

            let bz_details = traders
                .get_bazaar_trader_details(c, "1=1", chars.table_name())
                .await
                .unwrap();
            assert_eq!(bz_details.len(), 1);
            assert_eq!(bz_details[0].trader_name, "TraderAlice");

            assert_eq!(traders.delete_many_traders(c, &[1]).await.unwrap(), 1);
            assert!(traders.all(c).await.unwrap().is_empty());
        },
    )
    .await;
}

#[tokio::test]
async fn dynamic_zones() {
    with_scratch(
        &[
            "dynamic_zones",
            "dynamic_zone_members",
            "dynamic_zone_lockouts",
            "character_expedition_lockouts",
            "instance_list",
            "character_data",
        ],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            let dzs = scratch::<DynamicZones>();
            let members = scratch::<DynamicZoneMembers>();
            let lockouts = scratch::<DynamicZoneLockouts>();
            let char_lockouts = scratch::<CharacterExpeditionLockouts>();
            let instances = scratch::<InstanceList>();
            let chars = scratch::<CharacterData>();

            let now_ts = eq_db_repos::now() as u32;

            instances
                .insert_one(
                    c,
                    InstanceList {
                        id: 50,
                        zone: 151,
                        version: 0,
                        is_global: 0,
                        start_time: now_ts,
                        duration: 7200,
                        never_expires: 0,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();

            dzs.insert_one(
                c,
                DynamicZones {
                    id: 1,
                    instance_id: 50,
                    r#type: 1,
                    uuid: "uuid-dz-1".into(),
                    name: "Temple Expedition".into(),
                    leader_id: 10,
                    min_players: 1,
                    max_players: 6,
                    ..Default::default()
                },
            )
            .await
            .unwrap();

            // 1. DynamicZones queries & updates
            let active = dzs
                .all_with_instance_not_expired(c, instances.table_name())
                .await
                .unwrap();
            assert_eq!(active.len(), 1);
            assert_eq!(active[0].name, "Temple Expedition");
            assert_eq!(active[0].duration, 7200);

            assert_eq!(
                dzs.update_compass(c, 1, 151, 1.0, 2.0, 3.0).await.unwrap(),
                1
            );
            assert_eq!(
                dzs.update_safe_return(c, 1, 151, 4.0, 5.0, 6.0, 45.0)
                    .await
                    .unwrap(),
                1
            );
            assert_eq!(
                dzs.update_zone_in(c, 1, 151, 7.0, 8.0, 9.0, 90.0, true)
                    .await
                    .unwrap(),
                1
            );
            assert_eq!(dzs.update_leader_id(c, 1, 20).await.unwrap(), 1);
            assert_eq!(dzs.update_locked(c, 1, true).await.unwrap(), 1);
            assert_eq!(dzs.update_replay_on_join(c, 1, true).await.unwrap(), 1);
            assert_eq!(dzs.update_switch_id(c, 1, 42).await.unwrap(), 1);

            let dz1 = dzs.find_one(c, 1).await.unwrap();
            assert_eq!(dz1.leader_id, 20);
            assert_eq!(dz1.is_locked, 1);
            assert_eq!(dz1.add_replay, 1);
            assert_eq!(dz1.dz_switch_id, 42);
            assert_eq!(dz1.has_zone_in, 1);

            // 2. DynamicZoneMembers
            chars
                .insert_one(
                    c,
                    CharacterData {
                        id: 100,
                        name: "PaladinBob".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();

            assert_eq!(members.add_member(c, 1, 100).await.unwrap(), 1);
            assert_eq!(
                members
                    .get_count_where(c, "dynamic_zone_id = 1")
                    .await
                    .unwrap(),
                1
            );

            let with_names = members.all_with_names(c, chars.table_name()).await.unwrap();
            assert_eq!(with_names.len(), 1);
            assert_eq!(with_names[0].character_name, "PaladinBob");

            let counts = dzs
                .all_dz_instance_player_counts(c, instances.table_name(), members.table_name())
                .await
                .unwrap();
            assert_eq!(counts.len(), 1);
            assert_eq!(counts[0].member_count, 1);

            let char_dz = dzs
                .get_characters_with_dz(
                    c,
                    &["PaladinBob"],
                    1,
                    chars.table_name(),
                    members.table_name(),
                )
                .await
                .unwrap();
            assert_eq!(char_dz.len(), 1);
            assert_eq!(char_dz[0].dz_id, 1);

            // Delete member
            members.remove_member(c, 1, 100).await.unwrap();
            assert_eq!(
                members
                    .get_count_where(c, "dynamic_zone_id = 1")
                    .await
                    .unwrap(),
                0
            );

            // Stale IDs (since DZ has no members now)
            let stale = dzs
                .get_stale_ids(c, instances.table_name(), members.table_name())
                .await
                .unwrap();
            assert_eq!(stale, vec![1]);

            // Insert multiple members
            let mems = [
                DynamicZoneMembers {
                    id: 10,
                    dynamic_zone_id: 1,
                    character_id: 101,
                },
                DynamicZoneMembers {
                    id: 11,
                    dynamic_zone_id: 1,
                    character_id: 102,
                },
            ];
            assert_eq!(members.insert_or_update_many(c, &mems).await.unwrap(), 2);

            assert_eq!(
                members
                    .delete_by_many_instances(c, &[50], dzs.table_name())
                    .await
                    .unwrap(),
                2
            );

            // 3. DynamicZoneLockouts
            let d_lockouts = [DzLockoutEntry {
                uuid: "lock-uuid-1".into(),
                event_name: "BossDefeated".into(),
                expire_time: (now_ts + 3600) as i64,
                duration: 3600,
            }];
            assert_eq!(
                lockouts.insert_lockouts(c, 1, &d_lockouts).await.unwrap(),
                1
            );
            assert_eq!(lockouts.count(c, "").await.unwrap(), 1);

            // 4. CharacterExpeditionLockouts
            let c_lockouts = [CharacterDzLockout {
                char_id: 100,
                expire_time: (now_ts + 3600) as i64,
                duration: 3600,
                event_name: "BossDefeated".into(),
                uuid: "lock-uuid-1".into(),
                expedition_name: "Temple Expedition".into(),
            }];
            assert_eq!(
                char_lockouts
                    .insert_lockouts(c, 100, &c_lockouts)
                    .await
                    .unwrap(),
                1
            );

            let by_char = char_lockouts
                .get_lockouts_by_character(c, 100)
                .await
                .unwrap();
            assert_eq!(by_char.len(), 1);
            assert_eq!(by_char[0].event_name, "BossDefeated");

            let by_chars = char_lockouts
                .get_lockouts_by_characters(c, &[100], "Temple Expedition", "ReplayTimer")
                .await
                .unwrap();
            assert!(by_chars.contains_key(&100));

            let by_names = char_lockouts
                .get_lockouts_by_names(
                    c,
                    &["PaladinBob"],
                    "Temple Expedition",
                    "BossDefeated",
                    chars.table_name(),
                )
                .await
                .unwrap();
            assert_eq!(by_names.len(), 1);

            assert_eq!(
                char_lockouts
                    .add_lockout_duration(c, &[100], &c_lockouts[0], 600)
                    .await
                    .unwrap(),
                2 // ON DUPLICATE KEY UPDATE affects 2
            );
        },
    )
    .await;
}

#[tokio::test]
async fn zone_spawns() {
    with_scratch(
        &[
            "respawn_times",
            "spawn2",
            "grid",
            "grid_entries",
            "zone_state_spawns",
            "zone",
            "npc_types",
            "character_exp_modifiers",
        ],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            let respawns = scratch::<RespawnTimes>();
            let spawn2 = scratch::<Spawn2>();
            let grids = scratch::<Grid>();
            let grid_entries = scratch::<GridEntries>();
            let zone_states = scratch::<ZoneStateSpawns>();
            let zones = scratch::<Zone>();
            let npcs = scratch::<NpcTypes>();
            let exp_mods = scratch::<CharacterExpModifiers>();

            // 1. RespawnTimes
            respawns
                .insert_one(
                    c,
                    RespawnTimes {
                        id: 10,
                        start: 1000,
                        duration: 500,
                        expire_at: 1500,
                        instance_id: 1,
                    },
                )
                .await
                .unwrap();

            assert_eq!(
                respawns.get_time_remaining(c, 10, 1, 1200).await.unwrap(),
                300
            );
            assert_eq!(
                respawns.get_time_remaining(c, 10, 1, 1600).await.unwrap(),
                0
            );

            assert_eq!(respawns.clear_instance_timers(c, 1).await.unwrap(), 1);
            assert!(respawns.all(c).await.unwrap().is_empty());

            respawns
                .insert_one(
                    c,
                    RespawnTimes {
                        id: 11,
                        start: 10,
                        duration: 10,
                        expire_at: 20, // in the distant past
                        instance_id: 0,
                    },
                )
                .await
                .unwrap();
            assert_eq!(respawns.clear_expired_respawn_timers(c).await.unwrap(), 1);
            assert!(respawns.all(c).await.unwrap().is_empty());

            // 2. Spawn2
            spawn2
                .insert_one(
                    c,
                    Spawn2 {
                        id: 50,
                        spawngroupID: 100,
                        zone: "bazaar".into(),
                        pathgrid: 5,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(spawn2.get_pathgrid_by_spawn2_id(c, 50).await.unwrap(), 5);
            assert_eq!(
                spawn2.set_pathgrid_by_spawn2_id(c, 50, 12).await.unwrap(),
                1
            );
            assert_eq!(spawn2.get_pathgrid_by_spawn2_id(c, 50).await.unwrap(), 12);

            // 3. Grid
            grids
                .insert_one(
                    c,
                    Grid {
                        id: 1,
                        zoneid: 151,
                        r#type: 1,
                        type2: 2,
                    },
                )
                .await
                .unwrap();
            grids
                .insert_one(
                    c,
                    Grid {
                        id: 2,
                        zoneid: 151,
                        r#type: 1,
                        type2: 2,
                    },
                )
                .await
                .unwrap();

            assert_eq!(grids.get_zone_grids(c, 151).await.unwrap().len(), 2);
            assert_eq!(grids.get_highest_grid(c, 151).await.unwrap(), 2);

            // 4. GridEntries
            grid_entries
                .insert_one(
                    c,
                    GridEntries {
                        gridid: 1,
                        zoneid: 151,
                        number: 1,
                        x: 10.0,
                        y: 20.0,
                        z: 30.0,
                        heading: 0.0,
                        pause: 5,
                        centerpoint: 0,
                    },
                )
                .await
                .unwrap();
            grid_entries
                .insert_one(
                    c,
                    GridEntries {
                        gridid: 1,
                        zoneid: 151,
                        number: 2,
                        x: 40.0,
                        y: 50.0,
                        z: 60.0,
                        heading: 90.0,
                        pause: 10,
                        centerpoint: 0,
                    },
                )
                .await
                .unwrap();

            let entries = grid_entries.get_zone_grid_entries(c, 151).await.unwrap();
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].number, 1);
            assert_eq!(entries[1].number, 2);

            assert_eq!(
                grid_entries.get_highest_waypoint(c, 151, 1).await.unwrap(),
                2
            );
            assert_eq!(grid_entries.get_next_waypoint(c, 151, 1).await.unwrap(), 3);

            // 5. ZoneStateSpawns
            zone_states
                .insert_one(
                    c,
                    ZoneStateSpawns {
                        id: 1,
                        zone_id: 151,
                        instance_id: 1,
                        hp: 0,
                        mana: 0,
                        endurance: 0,
                        loot_data: String::new(),
                        entity_variables: String::new(),
                        buffs: String::new(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(zone_states.purge_invalid_zone_states(c).await.unwrap(), 1);
            assert!(zone_states.all(c).await.unwrap().is_empty());
            assert_eq!(zone_states.purge_old_zone_states(c, 30).await.unwrap(), 0);

            // 6. Zone
            zones
                .insert_one(
                    c,
                    Zone {
                        zoneidnumber: 151,
                        version: 0,
                        short_name: "bazaar".into(),
                        long_name: "The Bazaar".into(),
                        timezone: 0,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert!(zones.set_time_zone(c, 151, 0, 5).await.unwrap());
            let z_row = zones
                .get_where(c, "zoneidnumber = 151 AND version = 0")
                .await
                .unwrap();
            assert_eq!(z_row[0].timezone, 5);

            // 7. NpcTypes
            npcs.insert_one(
                c,
                NpcTypes {
                    id: 151001,
                    name: "a_trader".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            assert_eq!(
                npcs.get_open_id_in_zone_range(c, 151).await.unwrap(),
                151002
            );

            // 8. CharacterExpModifiers
            assert_eq!(
                exp_mods.get_exp_modifier(c, 1, 151, 0).await.unwrap(),
                ExpModifier::default()
            );
            let custom_mod = ExpModifier {
                aa_modifier: 1.5,
                exp_modifier: 2.0,
            };
            assert!(
                exp_mods
                    .set_exp_modifier(c, 1, 151, 0, custom_mod)
                    .await
                    .unwrap()
                    > 0
            );
            assert_eq!(
                exp_mods.get_exp_modifier(c, 1, 151, 0).await.unwrap(),
                custom_mod
            );
        },
    )
    .await;
}
