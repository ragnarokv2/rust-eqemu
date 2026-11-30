//! Live fixtures for the extension headers in upstream 1d9cb5c.

use super::{with_scratch, zz};
use eq_db_repos::ext::guild::GuildMembershipStats;
use eq_db_repos::tables::{
    character_data::CharacterData, character_instance_safereturns::CharacterInstanceSafereturns,
    group_id::GroupId, group_leaders::GroupLeaders, guild_members::GuildMembers,
    guild_permissions::GuildPermissions, guild_ranks::GuildRanks, guild_tributes::GuildTributes,
    guilds::Guilds, instance_list::InstanceList, instance_list_player::InstanceListPlayer,
    lootdrop_entries::LootdropEntries, merchantlist_temp::MerchantlistTemp,
    raid_details::RaidDetails, raid_members::RaidMembers, skill_caps::SkillCaps,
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
