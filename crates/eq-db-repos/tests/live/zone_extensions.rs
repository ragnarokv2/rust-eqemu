//! Live fixtures for the extension headers in upstream 1d9cb5c.

use super::{with_scratch, zz};
use eq_db_repos::ext::account_features::LDoNTheme;
use eq_db_repos::ext::bazaar::{BuyerLineItem, BuyerLineTradeItem};
use eq_db_repos::ext::dynamic_zones::{CharacterDzLockout, DzLockoutEntry};
use eq_db_repos::ext::guild::GuildMembershipStats;
use eq_db_repos::ext::zone_spawns::ExpModifier;
use eq_db_repos::tables::{
    aa_ability::AaAbility,
    aa_ranks::AaRanks,
    account_flags::AccountFlags,
    adventure_stats::AdventureStats,
    base_data::BaseData,
    bot_data::BotData,
    bot_inspect_messages::BotInspectMessages,
    bot_inventories::BotInventories,
    bot_spell_settings::BotSpellSettings,
    buyer::Buyer,
    buyer_buy_lines::BuyerBuyLines,
    buyer_trade_items::BuyerTradeItems,
    char_recipe_list::{CharRecipeList, CharRecipeListRepository},
    character_alternate_abilities::CharacterAlternateAbilities,
    character_buffs::CharacterBuffs,
    character_corpses::CharacterCorpses,
    character_data::CharacterData,
    character_evolving_items::CharacterEvolvingItems,
    character_exp_modifiers::CharacterExpModifiers,
    character_expedition_lockouts::CharacterExpeditionLockouts,
    character_instance_safereturns::CharacterInstanceSafereturns,
    character_memmed_spells::CharacterMemmedSpells,
    character_parcels::CharacterParcels,
    character_peqzone_flags::CharacterPeqzoneFlags,
    character_spells::CharacterSpells,
    character_tasks::CharacterTasks,
    command_subsettings::CommandSubsettings,
    db_str::DbStr,
    dynamic_zone_lockouts::DynamicZoneLockouts,
    dynamic_zone_members::DynamicZoneMembers,
    dynamic_zones::DynamicZones,
    faction_list::FactionList,
    faction_values::FactionValues,
    grid::Grid,
    grid_entries::GridEntries,
    group_id::GroupId,
    group_leaders::GroupLeaders,
    guild_members::GuildMembers,
    guild_permissions::GuildPermissions,
    guild_ranks::GuildRanks,
    guild_tributes::GuildTributes,
    guilds::Guilds,
    instance_list::InstanceList,
    instance_list_player::InstanceListPlayer,
    inventory_snapshots::InventorySnapshots,
    lootdrop_entries::LootdropEntries,
    loottable_entries::LoottableEntries,
    merc_stance_entries::MercStanceEntries,
    merc_subtypes::MercSubtypes,
    merchantlist::Merchantlist,
    merchantlist_temp::MerchantlistTemp,
    mercs::Mercs,
    npc_types::NpcTypes,
    pets::Pets,
    raid_details::RaidDetails,
    raid_members::RaidMembers,
    respawn_times::RespawnTimes,
    skill_caps::SkillCaps,
    spawn2::Spawn2,
    spawnentry::Spawnentry,
    task_activities::TaskActivities,
    tasks::Tasks,
    trader::Trader,
    zone::Zone,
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

#[tokio::test]
async fn character_corpses() {
    with_scratch(&["character_corpses"], |pool| async move {
        let c = &mut pool.get_conn().await.unwrap();
        let repo = scratch::<CharacterCorpses>();

        // 1. Insert initial corpse
        let mut corpse = CharacterCorpses {
            id: 101,
            charid: 42,
            charname: "Testchar".into(),
            zone_id: 151,
            instance_id: 5,
            x: 100.0,
            y: 200.0,
            z: 300.0,
            heading: 45.0,
            time_of_death: 1000000,
            guild_consent_id: 0,
            is_rezzed: 0,
            is_buried: 0,
            was_at_graveyard: 0,
            is_locked: 0,
            entity_variables: "{}".into(),
            ..Default::default()
        };
        repo.insert_one(c, corpse.clone()).await.unwrap();

        // 2. get_decay_timer
        let dt = repo.get_decay_timer(c, 101).await.unwrap();
        assert!(dt > 0);

        // 3. bury_corpse
        assert_eq!(repo.bury_corpse(c, 101).await.unwrap(), 1);
        assert_eq!(repo.find_one(c, 101).await.unwrap().is_buried, 1);

        // 4. resurrect_corpse
        assert_eq!(repo.resurrect_corpse(c, 101).await.unwrap(), 1);
        assert_eq!(repo.find_one(c, 101).await.unwrap().is_rezzed, 1);

        // 5. send_to_graveyard
        let ret_id = repo
            .send_to_graveyard(c, 101, 202, 0, 10.0, 20.0, 30.0, 40.0)
            .await
            .unwrap();
        assert_eq!(ret_id, 101);
        let found = repo.find_one(c, 101).await.unwrap();
        assert_eq!((found.zone_id, found.was_at_graveyard), (202, 1));

        // 6. send_adventure_corpses_to_graveyard
        corpse.id = 102;
        corpse.instance_id = 99;
        corpse.was_at_graveyard = 0;
        repo.insert_one(c, corpse.clone()).await.unwrap();
        assert_eq!(
            repo.send_adventure_corpses_to_graveyard(c, 303, 99, 1.0, 2.0, 3.0, 4.0)
                .await
                .unwrap(),
            1
        );
        assert_eq!(repo.find_one(c, 102).await.unwrap().zone_id, 303);

        // 7. send_to_non_instance
        corpse.id = 103;
        corpse.instance_id = 55;
        repo.insert_one(c, corpse.clone()).await.unwrap();
        assert_eq!(repo.send_to_non_instance(c, 103).await.unwrap(), 1);
        assert_eq!(repo.find_one(c, 103).await.unwrap().instance_id, 0);

        // 8. set_guild_consent_id
        assert_eq!(repo.set_guild_consent_id(c, 42, 999).await.unwrap(), 3);
        assert_eq!(repo.find_one(c, 101).await.unwrap().guild_consent_id, 999);

        // 9. update_entity_variables
        assert_eq!(
            repo.update_entity_variables(c, 101, "{\"tested\":true}")
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            repo.find_one(c, 101).await.unwrap().entity_variables,
            "{\"tested\":true}"
        );

        // 10. unbury_corpse
        assert_eq!(
            repo.unbury_corpse(c, 101, 151, 1, 50.0, 60.0, 70.0, 80.0, Some(12345678))
                .await
                .unwrap(),
            1
        );
        let unburied = repo.find_one(c, 101).await.unwrap();
        assert_eq!(
            (
                unburied.is_buried,
                unburied.zone_id,
                unburied.instance_id,
                unburied.time_of_death
            ),
            (0, 151, 1, 12345678)
        );

        // 11. bury_instance & bury_instances
        corpse.id = 104;
        corpse.instance_id = 77;
        corpse.is_buried = 0;
        repo.insert_one(c, corpse.clone()).await.unwrap();
        assert_eq!(repo.bury_instance(c, 77).await.unwrap(), 1);
        assert_eq!(repo.find_one(c, 104).await.unwrap().is_buried, 1);

        corpse.id = 105;
        corpse.instance_id = 88;
        corpse.is_buried = 0;
        repo.insert_one(c, corpse.clone()).await.unwrap();
        assert_eq!(repo.bury_instances(c, &[88, 89]).await.unwrap(), 1);
        assert_eq!(repo.find_one(c, 105).await.unwrap().is_buried, 1);

        // 12. bury_decayed_corpses
        corpse.id = 106;
        corpse.time_of_death = 1000;
        corpse.is_buried = 0;
        repo.insert_one(c, corpse.clone()).await.unwrap();
        assert!(repo.bury_decayed_corpses(c, 100).await.unwrap() >= 1);
        assert_eq!(repo.find_one(c, 106).await.unwrap().is_buried, 1);
    })
    .await;
}

#[tokio::test]
async fn character_items_and_recipes() {
    with_scratch(
        &[
            "character_evolving_items",
            "character_parcels",
            "character_data",
            "char_recipe_list",
            "inventory_snapshots",
        ],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            // 1. CharacterEvolvingItems
            let evo = scratch::<CharacterEvolvingItems>();
            let item = CharacterEvolvingItems {
                id: 1001,
                character_id: 10,
                item_id: 500,
                activated: 1,
                equipped: 0,
                current_amount: 100,
                progression: 25.5,
                final_item_id: 600,
                deleted_at: 0,
            };
            evo.insert_one(c, item).await.unwrap();

            let updated = evo
                .set_current_amount_and_progression(c, 1001, 200, 50.0)
                .await
                .unwrap()
                .unwrap();
            assert_eq!((updated.current_amount, updated.progression), (200, 50.0));

            let eq_res = evo.set_equipped(c, 1001, true).await.unwrap().unwrap();
            assert_eq!(eq_res.equipped, 1);

            assert!(evo.update_char_id(c, 1001, 20).await.unwrap());
            assert_eq!(evo.find_one(c, 1001).await.unwrap().character_id, 20);

            let soft = evo
                .soft_delete(c, 1001, Some(99999))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(soft.deleted_at, 99999);

            // 2. CharacterParcels
            let parcels = scratch::<CharacterParcels>();
            let chars = scratch::<CharacterData>();
            chars
                .insert_one(
                    c,
                    CharacterData {
                        id: 20,
                        name: "ParcelReceiver".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            parcels
                .insert_one(
                    c,
                    CharacterParcels {
                        id: 1,
                        char_id: 20,
                        slot_id: 1,
                        item_id: 100,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            parcels
                .insert_one(
                    c,
                    CharacterParcels {
                        id: 2,
                        char_id: 20,
                        slot_id: 2,
                        item_id: 101,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();

            let info = parcels
                .get_parcel_count_and_character_name(c, chars.table_name(), "ParcelReceiver")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                (
                    info.character_name.as_str(),
                    info.char_id,
                    info.parcel_count
                ),
                ("ParcelReceiver", 20, 2)
            );

            let next_slot = parcels.get_next_free_parcel_slot(c, 20, 10).await.unwrap();
            assert_eq!(next_slot, 3);

            // 3. CharRecipeList
            let recipes = scratch::<CharRecipeList>();
            let entries = vec![
                CharRecipeList {
                    char_id: 20,
                    recipe_id: 101,
                    madecount: 1,
                },
                CharRecipeList {
                    char_id: 20,
                    recipe_id: 102,
                    madecount: 3,
                },
            ];
            assert_eq!(recipes.insert_update_many(c, &entries).await.unwrap(), 2);
            let all_recipes = recipes.all(c).await.unwrap();
            assert_eq!(all_recipes.len(), 2);
            assert_eq!(
                CharRecipeListRepository::get_char_recipe_list_entry(&all_recipes, 102)
                    .unwrap()
                    .madecount,
                3
            );

            // 4. InventorySnapshots
            let snaps = scratch::<InventorySnapshots>();
            snaps
                .insert_one(
                    c,
                    InventorySnapshots {
                        charid: 20,
                        time_index: 1,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            snaps
                .insert_one(
                    c,
                    InventorySnapshots {
                        charid: 20,
                        time_index: 2,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(snaps.count_inventory_snapshots(c).await.unwrap(), 2);
        },
    )
    .await;
}

#[tokio::test]
async fn account_and_features() {
    with_scratch(
        &["account_flags", "adventure_stats", "command_subsettings"],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            // 1. AccountFlags
            let flags = scratch::<AccountFlags>();
            assert_eq!(
                flags.replace_flag(c, 10, "TestFlag", "Val1").await.unwrap(),
                1
            );
            let all_flags = flags.all(c).await.unwrap();
            assert_eq!(all_flags.len(), 1);
            assert_eq!(all_flags[0].p_value, "Val1");
            assert_eq!(flags.clear_flag(c, 10, "TestFlag").await.unwrap(), 1);
            assert!(flags.all(c).await.unwrap().is_empty());

            // 2. AdventureStats
            let adv = scratch::<AdventureStats>();
            // Insert new record on win
            assert_eq!(
                adv.update_adventure_stats_entry(c, 100, LDoNTheme::Guk, true, false)
                    .await
                    .unwrap(),
                1
            );
            let stats = adv.find_one(c, 100).await.unwrap();
            assert_eq!(stats.guk_wins, 1);
            // Increment win
            assert_eq!(
                adv.update_adventure_stats_entry(c, 100, LDoNTheme::Guk, true, false)
                    .await
                    .unwrap(),
                1
            );
            assert_eq!(adv.find_one(c, 100).await.unwrap().guk_wins, 2);
            // Decrement win
            assert_eq!(
                adv.update_adventure_stats_entry(c, 100, LDoNTheme::Guk, true, true)
                    .await
                    .unwrap(),
                1
            );
            assert_eq!(adv.find_one(c, 100).await.unwrap().guk_wins, 1);

            // 3. CommandSubsettings
            let subsettings = scratch::<CommandSubsettings>();
            let all_sub = subsettings.get_all(c).await.unwrap();
            assert_eq!(
                all_sub.len(),
                eq_db_repos::ext::account_features::STATIC_COMMAND_SUBSETTINGS.len()
            );
        },
    )
    .await;
}

#[tokio::test]
async fn mercs_and_bots() {
    with_scratch(
        &[
            "merc_stance_entries",
            "merc_subtypes",
            "mercs",
            "bot_data",
            "bot_inspect_messages",
            "bot_inventories",
            "bot_spell_settings",
        ],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            // 1. MercStanceEntries
            let stances = scratch::<MercStanceEntries>();
            stances
                .insert_one(
                    c,
                    MercStanceEntries {
                        merc_stance_entry_id: 1,
                        class_id: 2,
                        proficiency_id: 1,
                        stance_id: 2,
                        isdefault: 0,
                    },
                )
                .await
                .unwrap();
            stances
                .insert_one(
                    c,
                    MercStanceEntries {
                        merc_stance_entry_id: 2,
                        class_id: 1,
                        proficiency_id: 1,
                        stance_id: 1,
                        isdefault: 1,
                    },
                )
                .await
                .unwrap();
            let ordered = stances.get_all_ordered(c).await.unwrap();
            assert_eq!(ordered.len(), 2);
            assert_eq!(ordered[0].class_id, 1);

            // 2. MercSubtypes
            let subtypes = scratch::<MercSubtypes>();
            subtypes
                .insert_one(
                    c,
                    MercSubtypes {
                        merc_subtype_id: 77,
                        class_id: 1,
                        tier_id: 3,
                        confidence_id: 1,
                    },
                )
                .await
                .unwrap();
            assert_eq!(subtypes.get_subtype(c, 1, 3).await.unwrap(), 77);
            assert_eq!(subtypes.get_subtype(c, 1, 99).await.unwrap(), 0);

            // 3. Mercs
            let mercs = scratch::<Mercs>();
            mercs
                .insert_one(
                    c,
                    Mercs {
                        MercID: 10,
                        OwnerCharacterID: 55,
                        Slot: 1,
                        Name: "A_Mercenary".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            let found_merc = mercs
                .get_mercenary_by_slot(c, 55, 1)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(found_merc.Name, "A_Mercenary");
            assert!(
                mercs
                    .get_mercenary_by_slot(c, 55, 2)
                    .await
                    .unwrap()
                    .is_none()
            );

            // 4. BotInspectMessages
            let bot_data = scratch::<BotData>();
            let inspect = scratch::<BotInspectMessages>();
            bot_data
                .insert_one(
                    c,
                    BotData {
                        bot_id: 1,
                        owner_id: 99,
                        name: "Bot1".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            bot_data
                .insert_one(
                    c,
                    BotData {
                        bot_id: 2,
                        owner_id: 99,
                        name: "Bot2".into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(
                inspect
                    .save_all_inspect_messages(c, bot_data.table_name(), 99, "A bot inspect")
                    .await
                    .unwrap(),
                2
            );
            assert_eq!(inspect.all(c).await.unwrap().len(), 2);
            assert_eq!(
                inspect
                    .delete_all_inspect_messages(c, bot_data.table_name(), 99)
                    .await
                    .unwrap(),
                2
            );
            assert!(inspect.all(c).await.unwrap().is_empty());

            // 5. BotInventories
            let bot_inv = scratch::<BotInventories>();
            bot_inv
                .insert_one(
                    c,
                    BotInventories {
                        inventories_index: 1,
                        bot_id: 1,
                        slot_id: 2,
                        inst_color: 0,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            bot_inv
                .insert_one(
                    c,
                    BotInventories {
                        inventories_index: 2,
                        bot_id: 1,
                        slot_id: 17,
                        inst_color: 0,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();

            assert_eq!(
                bot_inv
                    .update_item_colors(c, 1, 0x123456, "= 2")
                    .await
                    .unwrap(),
                1
            );
            assert_eq!(bot_inv.find_one(c, 1).await.unwrap().inst_color, 0x123456);

            assert_eq!(
                bot_inv
                    .save_all_armor_colors_by_slot(c, bot_data.table_name(), 99, 17, 0xABCDEF)
                    .await
                    .unwrap(),
                1
            );
            assert_eq!(bot_inv.find_one(c, 2).await.unwrap().inst_color, 0xABCDEF);

            assert_eq!(
                bot_inv
                    .save_all_armor_colors(c, bot_data.table_name(), 99, 0xFFFFFF)
                    .await
                    .unwrap(),
                2
            );
            assert_eq!(bot_inv.find_one(c, 1).await.unwrap().inst_color, 0xFFFFFF);

            // 6. BotSpellSettings
            let bss = scratch::<BotSpellSettings>();
            let setting = BotSpellSettings {
                id: 1,
                bot_id: 1,
                spell_id: 10,
                priority: 1,
                min_hp: 0,
                max_hp: 100,
                is_enabled: 1,
            };
            bss.insert_one(c, setting.clone()).await.unwrap();
            let mut updated_setting = setting;
            updated_setting.priority = 5;
            updated_setting.min_hp = 25;
            assert_eq!(
                bss.update_spell_setting(c, &updated_setting).await.unwrap(),
                1
            );
            let found_bss = bss.find_one(c, 1).await.unwrap();
            assert_eq!((found_bss.priority, found_bss.min_hp), (5, 25));
        },
    )
    .await;
}

#[tokio::test]
async fn spells_and_buffs() {
    with_scratch(
        &[
            "character_buffs",
            "character_spells",
            "character_memmed_spells",
        ],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            // 1. CharacterBuffs
            let buffs = scratch::<CharacterBuffs>();
            let b1 = CharacterBuffs {
                character_id: 10,
                slot_id: 0,
                spell_id: 100,
                caster_level: 50,
                caster_name: "Healer".into(),
                ticsremaining: 100,
                counters: 0,
                numhits: 0,
                melee_rune: 500,
                magic_rune: 0,
                persistent: 1,
                dot_rune: 0,
                caston_x: 10,
                caston_y: 20,
                caston_z: 30,
                ExtraDIChance: 0,
                instrument_mod: 10,
            };
            let b2 = CharacterBuffs {
                character_id: 10,
                slot_id: 1,
                spell_id: 101,
                caster_level: 50,
                caster_name: "Enchanter".into(),
                ticsremaining: 200,
                counters: 0,
                numhits: 0,
                melee_rune: 0,
                magic_rune: 300,
                persistent: 0,
                dot_rune: 0,
                caston_x: 10,
                caston_y: 20,
                caston_z: 30,
                ExtraDIChance: 0,
                instrument_mod: 10,
            };
            assert_eq!(
                buffs.save_character_buffs(c, 10, &[b1, b2]).await.unwrap(),
                2
            );
            let loaded = buffs.get_character_buffs(c, 10).await.unwrap();
            assert_eq!(loaded.len(), 2);
            assert_eq!(loaded[0].spell_id, 100);
            assert_eq!(loaded[1].spell_id, 101);

            // Empty slice deletes all
            assert_eq!(buffs.save_character_buffs(c, 10, &[]).await.unwrap(), 0);
            assert!(buffs.get_character_buffs(c, 10).await.unwrap().is_empty());

            // 2. CharacterSpells
            let spells = scratch::<CharacterSpells>();
            spells.save_character_spell(c, 10, 0, 50).await.unwrap();
            spells.save_character_spell(c, 10, 1, 51).await.unwrap();
            let loaded_spells = spells.get_character_spells(c, 10).await.unwrap();
            assert_eq!(loaded_spells.len(), 2);
            assert_eq!(loaded_spells[0].spell_id, 50);

            spells.delete_character_spell(c, 10, 0).await.unwrap();
            assert_eq!(spells.get_character_spells(c, 10).await.unwrap().len(), 1);

            let bulk = [
                CharacterSpells {
                    id: 10,
                    slot_id: 0,
                    spell_id: 101,
                },
                CharacterSpells {
                    id: 10,
                    slot_id: 1,
                    spell_id: 102,
                },
            ];
            spells.save_character_spells(c, 10, &bulk).await.unwrap();
            assert_eq!(spells.get_character_spells(c, 10).await.unwrap().len(), 2);

            spells.delete_character_spells(c, 10).await.unwrap();
            assert!(spells.get_character_spells(c, 10).await.unwrap().is_empty());

            // 3. CharacterMemmedSpells
            let memmed = scratch::<CharacterMemmedSpells>();
            memmed
                .save_character_memmed_spell(c, 10, 0, 500)
                .await
                .unwrap();
            memmed
                .save_character_memmed_spell(c, 10, 1, 501)
                .await
                .unwrap();
            let loaded_mem = memmed.get_character_memmed_spells(c, 10).await.unwrap();
            assert_eq!(loaded_mem.len(), 2);
            assert_eq!(loaded_mem[0].spell_id, 500);

            memmed
                .delete_character_memmed_spell(c, 10, 0)
                .await
                .unwrap();
            assert_eq!(
                memmed
                    .get_character_memmed_spells(c, 10)
                    .await
                    .unwrap()
                    .len(),
                1
            );

            let bulk_mem = [
                CharacterMemmedSpells {
                    id: 10,
                    slot_id: 0,
                    spell_id: 600,
                },
                CharacterMemmedSpells {
                    id: 10,
                    slot_id: 1,
                    spell_id: 601,
                },
            ];
            memmed
                .save_character_memmed_spells(c, 10, &bulk_mem)
                .await
                .unwrap();
            assert_eq!(
                memmed
                    .get_character_memmed_spells(c, 10)
                    .await
                    .unwrap()
                    .len(),
                2
            );

            memmed.delete_character_memmed_spells(c, 10).await.unwrap();
            assert!(
                memmed
                    .get_character_memmed_spells(c, 10)
                    .await
                    .unwrap()
                    .is_empty()
            );
        },
    )
    .await;
}

#[tokio::test]
async fn loot_and_merchants() {
    with_scratch(
        &[
            "merchantlist",
            "loottable_entries",
            "lootdrop_entries",
            "spawn2",
            "spawnentry",
            "npc_types",
        ],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            // 1. Merchantlist
            let ml = scratch::<Merchantlist>();
            ml.insert_one(
                c,
                Merchantlist {
                    merchantid: 1234,
                    slot: 1,
                    item: 1001,
                    faction_required: 0,
                    level_required: 1,
                    min_status: 0,
                    max_status: 0,
                    alt_currency_cost: 0,
                    classes_required: 65535,
                    probability: 100,
                    bucket_name: String::new(),
                    bucket_value: String::new(),
                    bucket_comparison: 0,
                    min_expansion: -1,
                    max_expansion: -1,
                    content_flags: String::new(),
                    content_flags_disabled: String::new(),
                },
            )
            .await
            .unwrap();
            ml.insert_one(
                c,
                Merchantlist {
                    merchantid: 1234,
                    slot: 2,
                    item: 1002,
                    faction_required: 0,
                    level_required: 1,
                    min_status: 0,
                    max_status: 0,
                    alt_currency_cost: 0,
                    classes_required: 65535,
                    probability: 100,
                    bucket_name: String::new(),
                    bucket_value: String::new(),
                    bucket_comparison: 0,
                    min_expansion: -1,
                    max_expansion: -1,
                    content_flags: String::new(),
                    content_flags_disabled: String::new(),
                },
            )
            .await
            .unwrap();

            let entries = ml.get_merchant_entries(c, 1234).await.unwrap();
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].item, 1001);

            // Zone query check with linked hierarchy
            let spawn2 = scratch::<Spawn2>();
            let spawnentry = scratch::<Spawnentry>();
            let npc_types = scratch::<NpcTypes>();

            spawn2
                .insert_one(
                    c,
                    Spawn2 {
                        id: 50,
                        spawngroupID: 60,
                        zone: "testzone".into(),
                        version: 0,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            spawnentry
                .insert_one(
                    c,
                    Spawnentry {
                        spawngroupID: 60,
                        npcID: 70,
                        chance: 100,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            npc_types
                .insert_one(
                    c,
                    NpcTypes {
                        id: 70,
                        name: "A_Merchant".into(),
                        merchant_id: 1234,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();

            let zone_merchants = ml
                .get_merchant_entries_for_zone(
                    c,
                    "testzone",
                    0,
                    spawn2.table_name(),
                    spawnentry.table_name(),
                    npc_types.table_name(),
                )
                .await
                .unwrap();
            assert_eq!(zone_merchants.len(), 2);

            ml.delete_merchant_entries(c, 1234).await.unwrap();
            assert!(ml.get_merchant_entries(c, 1234).await.unwrap().is_empty());

            // 2. LoottableEntries
            let lt = scratch::<LoottableEntries>();
            lt.insert_one(
                c,
                LoottableEntries {
                    loottable_id: 200,
                    lootdrop_id: 300,
                    multiplier: 1,
                    droplimit: 0,
                    mindrop: 0,
                    probability: 100.0,
                },
            )
            .await
            .unwrap();
            lt.insert_one(
                c,
                LoottableEntries {
                    loottable_id: 201,
                    lootdrop_id: 301,
                    multiplier: 1,
                    droplimit: 0,
                    mindrop: 0,
                    probability: 100.0,
                },
            )
            .await
            .unwrap();

            assert_eq!(lt.get_loottable_entries(c, 200).await.unwrap().len(), 1);
            assert_eq!(
                lt.get_loottable_entries_by_ids(c, &[200, 201])
                    .await
                    .unwrap()
                    .len(),
                2
            );
            assert!(
                lt.get_loottable_entries_by_ids(c, &[])
                    .await
                    .unwrap()
                    .is_empty()
            );

            // 3. LootdropEntries
            let ld = scratch::<LootdropEntries>();
            ld.insert_one(
                c,
                LootdropEntries {
                    lootdrop_id: 300,
                    item_id: 10,
                    item_charges: 1,
                    equip_item: 1,
                    chance: 50.0,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            ld.insert_one(
                c,
                LootdropEntries {
                    lootdrop_id: 301,
                    item_id: 20,
                    item_charges: 1,
                    equip_item: 1,
                    chance: 100.0,
                    ..Default::default()
                },
            )
            .await
            .unwrap();

            assert_eq!(ld.get_lootdrop_entries(c, 300).await.unwrap().len(), 1);
            assert_eq!(
                ld.get_lootdrop_entries_by_ids(c, &[300, 301])
                    .await
                    .unwrap()
                    .len(),
                2
            );
            assert!(
                ld.get_lootdrop_entries_by_ids(c, &[])
                    .await
                    .unwrap()
                    .is_empty()
            );
        },
    )
    .await;
}

#[tokio::test]
async fn alternate_advancement() {
    with_scratch(
        &["aa_ability", "aa_ranks", "character_alternate_abilities"],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            // 1. AaAbility
            let ab = scratch::<AaAbility>();
            ab.insert_one(
                c,
                AaAbility {
                    id: 1,
                    name: "Run3".into(),
                    category: 1,
                    classes: 1,
                    races: 1,
                    drakkin_heritage: 0,
                    deities: 0,
                    status: 0,
                    r#type: 0,
                    charges: 0,
                    grant_only: 0,
                    first_rank_id: 10,
                    enabled: 1,
                    reset_on_death: 0,
                    auto_grant_enabled: 0,
                },
            )
            .await
            .unwrap();
            ab.insert_one(
                c,
                AaAbility {
                    id: 2,
                    name: "DisabledAbility".into(),
                    category: 1,
                    classes: 1,
                    races: 1,
                    drakkin_heritage: 0,
                    deities: 0,
                    status: 0,
                    r#type: 0,
                    charges: 0,
                    grant_only: 0,
                    first_rank_id: 20,
                    enabled: 0,
                    reset_on_death: 0,
                    auto_grant_enabled: 0,
                },
            )
            .await
            .unwrap();

            let enabled = ab.get_enabled_abilities(c).await.unwrap();
            assert_eq!(enabled.len(), 1);
            assert_eq!(enabled[0].name, "Run3");

            let found = ab.get_ability_by_id(c, 1).await.unwrap().unwrap();
            assert_eq!(found.id, 1);
            assert!(ab.get_ability_by_id(c, 999).await.unwrap().is_none());

            // 2. AaRanks
            let ranks = scratch::<AaRanks>();
            ranks
                .insert_one(
                    c,
                    AaRanks {
                        id: 10,
                        upper_hotkey_sid: 0,
                        lower_hotkey_sid: 0,
                        title_sid: 0,
                        desc_sid: 0,
                        cost: 3,
                        level_req: 51,
                        spell: 0,
                        spell_type: 0,
                        recast_time: 0,
                        expansion: 1,
                        prev_id: 0,
                        next_id: 11,
                    },
                )
                .await
                .unwrap();

            let all = ranks.all_ranks(c).await.unwrap();
            assert_eq!(all.len(), 1);
            assert_eq!(ranks.get_ranks_by_ability_id(c, 10).await.unwrap().len(), 1);

            // 3. CharacterAlternateAbilities
            let caa = scratch::<CharacterAlternateAbilities>();
            let entries = [
                CharacterAlternateAbilities {
                    id: 42,
                    aa_id: 10,
                    aa_value: 3,
                    charges: 0,
                },
                CharacterAlternateAbilities {
                    id: 42,
                    aa_id: 20,
                    aa_value: 1,
                    charges: 0,
                },
            ];
            assert_eq!(caa.save_character_aa(c, &entries).await.unwrap(), 2);
            assert_eq!(caa.save_character_aa(c, &[]).await.unwrap(), 0);

            let char_aa = caa.get_character_aa(c, 42).await.unwrap();
            assert_eq!(char_aa.len(), 2);
            assert_eq!(char_aa[0].aa_id, 10);

            caa.delete_character_aa_ability(c, 42, 10).await.unwrap();
            assert_eq!(caa.get_character_aa(c, 42).await.unwrap().len(), 1);

            caa.delete_character_aa(c, 42).await.unwrap();
            assert!(caa.get_character_aa(c, 42).await.unwrap().is_empty());
        },
    )
    .await;
}

#[tokio::test]
async fn tasks_and_activities() {
    with_scratch(
        &["tasks", "task_activities", "character_tasks"],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            // 1. Tasks
            let tasks = scratch::<Tasks>();
            tasks
                .insert_one(
                    c,
                    Tasks {
                        id: 1,
                        title: "Kill Rats".into(),
                        enabled: 1,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            tasks
                .insert_one(
                    c,
                    Tasks {
                        id: 2,
                        title: "Disabled Task".into(),
                        enabled: 0,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();

            let enabled = tasks.get_enabled_tasks(c).await.unwrap();
            assert_eq!(enabled.len(), 1);
            assert_eq!(enabled[0].title, "Kill Rats");

            assert!(tasks.get_task_by_id(c, 1).await.unwrap().is_some());
            assert!(tasks.get_task_by_id(c, 999).await.unwrap().is_none());

            // 2. TaskActivities
            let act = scratch::<TaskActivities>();
            act.insert_one(
                c,
                TaskActivities {
                    taskid: 1,
                    activityid: 0,
                    step: 1,
                    activitytype: 1,
                    target_name: "a rat".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            act.insert_one(
                c,
                TaskActivities {
                    taskid: 1,
                    activityid: 1,
                    step: 2,
                    activitytype: 2,
                    target_name: "deliver rat tail".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

            let loaded_act = act.get_activities_by_task_id(c, 1).await.unwrap();
            assert_eq!(loaded_act.len(), 2);
            assert_eq!(
                act.get_activities_by_task_ids(c, &[1]).await.unwrap().len(),
                2
            );
            assert!(
                act.get_activities_by_task_ids(c, &[])
                    .await
                    .unwrap()
                    .is_empty()
            );

            // 3. CharacterTasks
            let ct = scratch::<CharacterTasks>();
            ct.insert_one(
                c,
                CharacterTasks {
                    charid: 42,
                    taskid: 1,
                    slot: 0,
                    r#type: 0,
                    acceptedtime: 1000,
                    was_rewarded: 0,
                },
            )
            .await
            .unwrap();
            ct.insert_one(
                c,
                CharacterTasks {
                    charid: 42,
                    taskid: 2,
                    slot: 1,
                    r#type: 0,
                    acceptedtime: 2000,
                    was_rewarded: 0,
                },
            )
            .await
            .unwrap();

            let char_tasks = ct.get_character_tasks(c, 42).await.unwrap();
            assert_eq!(char_tasks.len(), 2);

            assert_eq!(
                ct.delete_character_tasks_by_ids(c, 42, &[]).await.unwrap(),
                0
            );
            assert_eq!(
                ct.delete_character_tasks_by_ids(c, 42, &[1]).await.unwrap(),
                1
            );
            assert_eq!(ct.get_character_tasks(c, 42).await.unwrap().len(), 1);

            ct.delete_character_tasks(c, 42).await.unwrap();
            assert!(ct.get_character_tasks(c, 42).await.unwrap().is_empty());
        },
    )
    .await;
}

#[tokio::test]
async fn factions_and_pets() {
    with_scratch(
        &["faction_list", "faction_values", "pets"],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            // 1. FactionList
            let fl = scratch::<FactionList>();
            fl.insert_one(
                c,
                FactionList {
                    id: 10,
                    name: "Clerics of Underfoot".into(),
                    base: 0,
                },
            )
            .await
            .unwrap();
            fl.insert_one(
                c,
                FactionList {
                    id: 20,
                    name: "Miners Guild 249".into(),
                    base: 0,
                },
            )
            .await
            .unwrap();

            let factions = fl.get_all_factions(c).await.unwrap();
            assert_eq!(factions.len(), 2);
            assert_eq!(fl.get_max_faction_id(c).await.unwrap(), Some(20));

            // 2. FactionValues
            let fv = scratch::<FactionValues>();
            fv.set_character_faction(c, 42, 10, 100, 0).await.unwrap();
            fv.set_character_faction(c, 42, 20, -50, 1).await.unwrap();

            let vals = fv.get_character_factions(c, 42).await.unwrap();
            assert_eq!(vals.len(), 2);
            assert_eq!(vals[0], (10, 100));
            assert_eq!(vals[1], (20, -50));

            // Upsert updates value
            fv.set_character_faction(c, 42, 10, 150, 0).await.unwrap();
            let updated = fv.get_character_factions(c, 42).await.unwrap();
            assert_eq!(updated[0], (10, 150));

            // Remove temp factions
            fv.remove_temp_factions(c, 42).await.unwrap();
            assert_eq!(fv.get_character_factions(c, 42).await.unwrap().len(), 1);

            fv.delete_character_factions(c, 42).await.unwrap();
            assert!(fv.get_character_factions(c, 42).await.unwrap().is_empty());

            // 3. Pets
            let pets = scratch::<Pets>();
            pets.insert_one(
                c,
                Pets {
                    id: 1,
                    r#type: "s_pet_earth".into(),
                    petpower: 0,
                    npcID: 1000,
                    temp: 0,
                    petcontrol: 0,
                    petnaming: 0,
                    monsterflag: 0,
                    equipmentset: 0,
                },
            )
            .await
            .unwrap();
            pets.insert_one(
                c,
                Pets {
                    id: 2,
                    r#type: "s_pet_earth".into(),
                    petpower: 10,
                    npcID: 1001,
                    temp: 0,
                    petcontrol: 0,
                    petnaming: 0,
                    monsterflag: 0,
                    equipmentset: 0,
                },
            )
            .await
            .unwrap();

            let p0 = pets
                .get_powered_pet_entry(c, "s_pet_earth", 5)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(p0.npcID, 1000);

            let p10 = pets
                .get_powered_pet_entry(c, "s_pet_earth", 15)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(p10.npcID, 1001);

            assert!(
                pets.get_powered_pet_entry(c, "unknown_pet", 0)
                    .await
                    .unwrap()
                    .is_none()
            );
        },
    )
    .await;
}

#[tokio::test]
async fn content_files_and_peq_flags() {
    with_scratch(
        &["base_data", "db_str", "character_peqzone_flags"],
        |pool| async move {
            let c = &mut pool.get_conn().await.unwrap();

            // 1. BaseData
            let bd = scratch::<BaseData>();
            bd.insert_one(
                c,
                BaseData {
                    level: 1,
                    class_: 1,
                    hp: 20.0,
                    mana: 0.0,
                    end: 100.0,
                    hp_regen: 1.0,
                    end_regen: 1.0,
                    hp_fac: 1.0,
                    mana_fac: 0.0,
                    end_fac: 1.0,
                },
            )
            .await
            .unwrap();

            let bd_lines = bd.get_base_data_file_lines(c).await.unwrap();
            assert_eq!(bd_lines.len(), 1);
            assert!(bd_lines[0].starts_with("1^1^20"));

            // 2. DbStr
            let ds = scratch::<DbStr>();
            ds.insert_one(
                c,
                DbStr {
                    id: 1,
                    r#type: 0,
                    value: "Welcome to EverQuest".into(),
                },
            )
            .await
            .unwrap();

            let ds_lines = ds.get_db_str_file_lines(c).await.unwrap();
            assert_eq!(ds_lines.len(), 1);
            assert_eq!(ds_lines[0], "1^0^Welcome to EverQuest^0");

            // 3. CharacterPeqzoneFlags
            let cpz = scratch::<CharacterPeqzoneFlags>();
            cpz.insert_one(
                c,
                CharacterPeqzoneFlags {
                    id: 10,
                    zone_id: 50,
                },
            )
            .await
            .unwrap();

            assert_eq!(cpz.delete_flag(c, 10, 50).await.unwrap(), 1);
            assert_eq!(cpz.delete_flag(c, 10, 50).await.unwrap(), 0);
        },
    )
    .await;
}
