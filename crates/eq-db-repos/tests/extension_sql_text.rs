//! Query shapes from upstream EQEmu 1d9cb5c's hand-written repository headers.

use eq_db_repos::Repo;
use eq_db_repos::tables::{
    character_data::CharacterData, guild_members::GuildMembers, guild_ranks::GuildRanks,
    instance_list::InstanceList, lootdrop_entries::LootdropEntries,
    merchantlist_temp::MerchantlistTemp, raid_details::RaidDetails, raid_members::RaidMembers,
    skill_caps::SkillCaps,
};
use mysql_async::Value;

#[test]
fn content_queries_and_npc_loot_defaults() {
    assert_eq!(
        Repo::<SkillCaps>::new().skill_cap_file_sql(),
        "SELECT CONCAT_WS('^', `class_id`, `skill_id`, `level`, `cap`, `class_`) FROM skill_caps ORDER BY `class_id`, `skill_id`, `level` ASC",
    );
    assert_eq!(
        Repo::<MerchantlistTemp>::new().clear_temporary_merchant_lists_sql(),
        "TRUNCATE merchantlist_temp",
    );
    assert_eq!(
        Repo::<LootdropEntries>::new().new_npc_entity(),
        LootdropEntries {
            lootdrop_id: 0,
            item_id: 0,
            item_charges: 1,
            equip_item: 1,
            chance: 0.0,
            disabled_chance: 0.0,
            trivial_min_level: 0,
            trivial_max_level: 0,
            multiplier: 0,
            npc_min_level: 0,
            npc_max_level: 0,
            min_expansion: 0,
            max_expansion: 0,
            content_flags: String::new(),
            content_flags_disabled: String::new(),
        },
    );
}

#[test]
fn raid_queries() {
    assert_eq!(
        Repo::<RaidDetails>::new().raid_marked_npc_sql(12, 34, 56, 78, 3),
        "UPDATE `raid_details` SET `marked_npc_3_entity_id` = '34',`marked_npc_3_zone_id` = '56',`marked_npc_3_instance_id` = '78' WHERE raidid = '12';",
    );
    let stmt = Repo::<RaidMembers>::new().raid_note_stmt(12, "Scout's note", "O'Neil");
    assert_eq!(
        stmt.sql,
        "UPDATE `raid_members` SET `note` = ? WHERE raidid = '12' AND name = ?;"
    );
    assert_eq!(
        stmt.params,
        [Value::from("Scout's note"), Value::from("O'Neil")]
    );
}

#[test]
fn guild_queries() {
    let members = Repo::<GuildMembers>::with_table("zz_members");
    let characters = Repo::<CharacterData>::with_table("zz_characters");
    assert_eq!(
        members.members_with_tribute_on_sql(&characters, 10),
        "SELECT gm.char_id, gm.guild_id, gm.tribute_enable, cd.`name`, cd.`level`, cd.deleted_at \
         FROM zz_members gm JOIN zz_characters cd ON cd.id = gm.char_id \
         WHERE ISNULL(cd.deleted_at) AND gm.tribute_enable = 1 AND gm.guild_id = '10';",
    );
    assert_eq!(
        members.guild_membership_stats_sql(10),
        "SELECT SUM(CASE WHEN gm.`rank` = 1 THEN 1 ELSE 0 END) AS RANK1, \
         SUM(CASE WHEN gm.`rank` = 2 THEN 1 ELSE 0 END) AS RANK2, \
         SUM(CASE WHEN gm.`rank` = 3 THEN 1 ELSE 0 END) AS RANK3, \
         SUM(CASE WHEN gm.`rank` = 4 THEN 1 ELSE 0 END) AS RANK4, \
         SUM(CASE WHEN gm.`rank` = 5 THEN 1 ELSE 0 END) AS RANK5, \
         SUM(CASE WHEN gm.`rank` = 6 THEN 1 ELSE 0 END) AS RANK6, \
         SUM(CASE WHEN gm.`rank` = 7 THEN 1 ELSE 0 END) AS RANK7, \
         SUM(CASE WHEN gm.`rank` = 8 THEN 1 ELSE 0 END) AS RANK8, \
         SUM(CASE WHEN gm.tribute_enable = 1 THEN 1 ELSE 0 END) AS TRIBUTE FROM zz_members gm WHERE gm.guild_id = '10';",
    );
    let stmt = Repo::<GuildRanks>::new().update_title_stmt(10, 2, "Officer's title");
    assert_eq!(
        stmt.sql,
        "UPDATE guild_ranks SET title = ? WHERE guild_id = '10' AND `rank` = '2'"
    );
    assert_eq!(stmt.params, [Value::from("Officer's title")]);
}

#[test]
fn instance_queries() {
    let repo = Repo::<InstanceList>::new();
    assert_eq!(
        repo.update_duration_sql(10, 120),
        "UPDATE `instance_list` SET `duration` = 120, `expire_at` = (`duration` + `start_time`) WHERE `id` = 10",
    );
    assert_eq!(
        repo.remaining_time_sql(10),
        "SELECT (`expire_at` - UNIX_TIMESTAMP()) AS `remaining` FROM `instance_list` WHERE `id` = 10",
    );
}

#[test]
fn bazaar_queries() {
    let buyer = Repo::<eq_db_repos::tables::buyer::Buyer>::new();
    assert_eq!(
        buyer.get_welcome_message_sql(42),
        "SELECT `welcome_message` FROM `buyer` WHERE `char_id` = '42' LIMIT 1"
    );

    let trade_items = Repo::<eq_db_repos::tables::buyer_trade_items::BuyerTradeItems>::new();
    assert_eq!(
        trade_items.get_trade_items_sql(42, "buyer_buy_lines"),
        "SELECT bti.id, bti.buyer_buy_lines_id, bti.item_id, bti.item_qty, bti.item_icon, bti.item_name FROM `buyer_trade_items` AS bti INNER JOIN `buyer_buy_lines` AS bbl ON bti.buyer_buy_lines_id = bbl.id WHERE bbl.char_id = '42'"
    );

    let buy_lines = Repo::<eq_db_repos::tables::buyer_buy_lines::BuyerBuyLines>::new();
    assert_eq!(
        buy_lines.get_welcome_data_sql("buyer"),
        "SELECT COUNT(DISTINCT char_id), COUNT(char_id) FROM `buyer`"
    );

    let trader = Repo::<eq_db_repos::tables::trader::Trader>::new();
    assert_eq!(
        trader.get_welcome_data_sql(),
        "SELECT COUNT(DISTINCT char_id), COUNT(char_id) FROM `trader`"
    );
    assert_eq!(
        trader.get_distinct_traders_sql(Some(1), Some(50), "character_data"),
        "SELECT DISTINCT(t.char_id), t.char_zone_id, t.char_zone_instance_id, t.char_entity_id, c.name FROM `trader` AS t JOIN `character_data` AS c ON t.char_id = c.id WHERE t.char_zone_instance_id = 1 ORDER BY t.char_zone_instance_id ASC LIMIT 50"
    );
    assert_eq!(
        trader.get_trader_item_sql(10, 1001, 5000),
        "SELECT t.char_id, t.item_id, t.item_sn, t.item_charges, t.item_cost, t.slot_id, t.char_entity_id FROM `trader` AS t WHERE t.char_entity_id = 10 AND t.item_id = 1001 AND t.item_cost = 5000 LIMIT 1"
    );
}

#[test]
fn dynamic_zone_queries() {
    let dz = Repo::<eq_db_repos::tables::dynamic_zones::DynamicZones>::new();
    assert!(
        dz.select_dynamic_zone_join_instance_sql("instance_list")
            .starts_with("SELECT dynamic_zones.id, dynamic_zones.uuid, dynamic_zones.name")
    );
    assert_eq!(
        dz.update_compass_sql(1, 151, 10.5, 20.0, -5.0).unwrap(),
        "UPDATE `dynamic_zones` SET compass_zone_id = 151, compass_x = 10.500000, compass_y = 20.000000, compass_z = -5.000000 WHERE `id` = 1"
    );
    assert_eq!(
        dz.update_leader_id_sql(5, 100).unwrap(),
        "UPDATE `dynamic_zones` SET leader_id = 100 WHERE `id` = 5"
    );

    let dz_members = Repo::<eq_db_repos::tables::dynamic_zone_members::DynamicZoneMembers>::new();
    assert_eq!(
        dz_members.delete_by_instance_sql(10, "dynamic_zones"),
        "DELETE dynamic_zone_members FROM `dynamic_zone_members` AS dynamic_zone_members INNER JOIN `dynamic_zones` AS dynamic_zones ON dynamic_zone_members.dynamic_zone_id = dynamic_zones.id WHERE dynamic_zones.instance_id = 10"
    );
    assert_eq!(
        dz_members
            .delete_by_many_instances_sql(&[10, 20], "dynamic_zones")
            .unwrap(),
        "DELETE dynamic_zone_members FROM `dynamic_zone_members` AS dynamic_zone_members INNER JOIN `dynamic_zones` AS dynamic_zones ON dynamic_zone_members.dynamic_zone_id = dynamic_zones.id WHERE dynamic_zones.instance_id IN (10,20)"
    );
}

#[test]
fn zone_spawn_queries() {
    let rt = Repo::<eq_db_repos::tables::respawn_times::RespawnTimes>::new();
    assert_eq!(
        rt.clear_expired_respawn_timers_sql(),
        "DELETE FROM `respawn_times` WHERE `expire_at` < UNIX_TIMESTAMP(NOW())"
    );
    assert_eq!(
        rt.clear_instance_timers_sql(42),
        "DELETE FROM `respawn_times` WHERE `instance_id` = 42"
    );

    let sp2 = Repo::<eq_db_repos::tables::spawn2::Spawn2>::new();
    assert_eq!(
        sp2.get_pathgrid_by_spawn2_id_sql(99),
        "SELECT `pathgrid` FROM `spawn2` WHERE `id` = 99"
    );
    assert_eq!(
        sp2.set_pathgrid_by_spawn2_id_sql(99, 12),
        "UPDATE `spawn2` SET `pathgrid` = 12 WHERE `id` = 99"
    );

    let grid = Repo::<eq_db_repos::tables::grid::Grid>::new();
    assert_eq!(
        grid.get_highest_grid_sql(151),
        "SELECT COALESCE(MAX(`id`), 0) FROM `grid` WHERE `zoneid` = 151"
    );

    let ge = Repo::<eq_db_repos::tables::grid_entries::GridEntries>::new();
    assert_eq!(
        ge.get_highest_waypoint_sql(151, 10),
        "SELECT COALESCE(MAX(`number`), 0) FROM `grid_entries` WHERE `zoneid` = 151 AND `gridid` = 10"
    );

    let z = Repo::<eq_db_repos::tables::zone::Zone>::new();
    assert_eq!(
        z.set_time_zone_sql(151, 0, 5),
        "UPDATE `zone` SET `timezone` = 5 WHERE `zoneidnumber` = 151 AND `version` = 0"
    );

    let npc = Repo::<eq_db_repos::tables::npc_types::NpcTypes>::new();
    assert_eq!(
        npc.get_open_id_in_zone_range_sql(151000, 151999),
        "SELECT MAX(`id`) FROM `npc_types` WHERE `id` BETWEEN 151000 AND 151999"
    );

    let exp = Repo::<eq_db_repos::tables::character_exp_modifiers::CharacterExpModifiers>::new();
    assert_eq!(
        exp.get_exp_modifier_sql(1, 151, 0),
        "SELECT `aa_modifier`, `exp_modifier` FROM `character_exp_modifiers` WHERE `character_id` = 1 AND (`zone_id` = 151 OR `zone_id` = 0) AND (`instance_version` = 0 OR `instance_version` = -1) ORDER BY `zone_id` DESC, `instance_version` DESC LIMIT 1"
    );
}
