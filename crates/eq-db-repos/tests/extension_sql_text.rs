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

#[test]
fn character_corpses_queries() {
    let repo = Repo::<eq_db_repos::tables::character_corpses::CharacterCorpses>::new();
    assert_eq!(
        repo.bury_corpse_sql(42),
        "UPDATE `character_corpses` SET `is_buried` = 1 WHERE `id` = 42"
    );
    assert_eq!(
        repo.bury_decayed_corpses_sql(3600),
        "UPDATE `character_corpses` SET `is_buried` = 1 WHERE `is_buried` = 0 AND (UNIX_TIMESTAMP() - UNIX_TIMESTAMP(time_of_death)) > 3600 AND time_of_death != 0"
    );
    assert_eq!(
        repo.bury_instance_sql(5),
        "UPDATE `character_corpses` SET is_buried = 1, instance_id = 0 WHERE instance_id = 5"
    );
    assert_eq!(
        repo.bury_instances_sql(&[5, 6, 7]),
        "UPDATE `character_corpses` SET is_buried = 1, instance_id = 0 WHERE instance_id IN (5,6,7)"
    );
    assert_eq!(
        repo.get_decay_timer_sql(42),
        "SELECT (UNIX_TIMESTAMP() - UNIX_TIMESTAMP(time_of_death)) FROM `character_corpses` WHERE `id` = 42 AND `time_of_death` != 0"
    );
    assert_eq!(
        repo.resurrect_corpse_sql(42),
        "UPDATE `character_corpses` SET `is_rezzed` = 1 WHERE `id` = 42"
    );
    assert_eq!(
        repo.send_adventure_corpses_to_graveyard_sql(151, 5, 10.0, 20.0, 30.0, 40.0),
        "UPDATE `character_corpses` SET `zone_id` = 151, `instance_id` = 0, `x` = 10.00, `y` = 20.00, `z` = 30.00, `heading` = 40.00, `was_at_graveyard` = 1 WHERE `instance_id` = 5"
    );
    assert_eq!(
        repo.send_to_graveyard_sql(42, 151, 5, 10.0, 20.0, 30.0, 40.0),
        "UPDATE `character_corpses` SET `zone_id` = 151, `instance_id` = 5, `x` = 10.00, `y` = 20.00, `z` = 30.00, `heading` = 40.00, `was_at_graveyard` = 1 WHERE `id` = 42"
    );
    assert_eq!(
        repo.send_to_non_instance_sql(42),
        "UPDATE `character_corpses` SET `instance_id` = 0 WHERE `id` = 42"
    );
    assert_eq!(
        repo.set_guild_consent_id_sql(100, 200),
        "UPDATE `character_corpses` SET `guild_consent_id` = 200 WHERE `charid` = 100"
    );
    assert_eq!(
        repo.update_entity_variables_sql(42, "{\"key\":\"val'ue\"}"),
        "UPDATE `character_corpses` SET `entity_variables` = '{\\\"key\\\":\\\"val\\\'ue\\\"}' WHERE `id` = 42"
    );
}

#[test]
fn character_items_and_recipes_queries() {
    let cp = Repo::<eq_db_repos::tables::character_parcels::CharacterParcels>::new();
    assert_eq!(
        cp.get_parcel_count_and_character_name_sql("character_data", "Fippy"),
        "SELECT c.name, COUNT(p.id), c.id FROM character_data c LEFT JOIN `character_parcels` p ON p.char_id = c.id WHERE c.name = 'Fippy' LIMIT 1"
    );

    let crl = Repo::<eq_db_repos::tables::char_recipe_list::CharRecipeList>::new();
    let entries = vec![
        eq_db_repos::tables::char_recipe_list::CharRecipeList {
            char_id: 1,
            recipe_id: 10,
            madecount: 2,
        },
        eq_db_repos::tables::char_recipe_list::CharRecipeList {
            char_id: 1,
            recipe_id: 20,
            madecount: 5,
        },
    ];
    assert_eq!(
        crl.insert_update_many_sql(&entries),
        "INSERT INTO char_recipe_list (char_id, recipe_id, madecount) VALUES (1,10,2),(1,20,5) ON DUPLICATE KEY UPDATE char_id=char_id"
    );
    assert_eq!(
        eq_db_repos::tables::char_recipe_list::CharRecipeListRepository::get_char_recipe_list_entry(
            &entries, 20
        ),
        Some(&entries[1])
    );

    let snap = Repo::<eq_db_repos::tables::inventory_snapshots::InventorySnapshots>::new();
    assert_eq!(
        snap.count_inventory_snapshots_sql(),
        "SELECT COUNT(*) FROM (SELECT * FROM `inventory_snapshots` a GROUP BY `charid`, `time_index`) b"
    );
}

#[test]
fn account_and_features_queries() {
    let flags = Repo::<eq_db_repos::tables::account_flags::AccountFlags>::new();
    assert_eq!(
        flags.clear_flag_sql(10, "GM'Flag"),
        "DELETE FROM account_flags WHERE p_accid = 10 AND p_flag = 'GM\\'Flag'"
    );
    assert_eq!(
        flags.replace_flag_sql(10, "GM", "1"),
        "REPLACE INTO account_flags (p_accid, p_flag, p_value) VALUES (10, 'GM', '1')"
    );
}

#[test]
fn mercs_and_bots_queries() {
    let stance = Repo::<eq_db_repos::tables::merc_stance_entries::MercStanceEntries>::new();
    assert_eq!(
        stance.get_all_ordered_sql(),
        "SELECT merc_stance_entry_id, class_id, proficiency_id, stance_id, isdefault FROM merc_stance_entries ORDER BY `class_id`, `proficiency_id`, `stance_id`"
    );

    let subtype = Repo::<eq_db_repos::tables::merc_subtypes::MercSubtypes>::new();
    assert_eq!(
        subtype.get_subtype_sql(1, 2),
        "SELECT merc_subtype_id, class_id, tier_id, confidence_id FROM merc_subtypes WHERE `class_id` = 1 AND `tier_id` = 2 LIMIT 1"
    );

    let mercs = Repo::<eq_db_repos::tables::mercs::Mercs>::new();
    assert_eq!(
        mercs.get_mercenary_by_slot_sql(50, 1),
        "SELECT MercID, OwnerCharacterID, Slot, Name, TemplateID, SuspendedTime, IsSuspended, TimerRemaining, Gender, MercSize, StanceID, HP, Mana, Endurance, Face, LuclinHairStyle, LuclinHairColor, LuclinEyeColor, LuclinEyeColor2, LuclinBeardColor, LuclinBeard, DrakkinHeritage, DrakkinTattoo, DrakkinDetails FROM mercs WHERE `OwnerCharacterID` = 50 AND `Slot` = 1 LIMIT 1"
    );

    let bim = Repo::<eq_db_repos::tables::bot_inspect_messages::BotInspectMessages>::new();
    assert_eq!(
        bim.save_all_inspect_messages_sql("bot_data", 100, "Inspect'Message"),
        "INSERT INTO `bot_inspect_messages` (`bot_id`, `inspect_message`) SELECT `bot_id`, 'Inspect\\'Message' FROM `bot_data` WHERE `owner_id` = 100"
    );
    assert_eq!(
        bim.delete_all_inspect_messages_sql("bot_data", 100),
        "DELETE FROM `bot_inspect_messages` WHERE `bot_id` IN (SELECT `bot_id` FROM `bot_data` WHERE `owner_id` = 100)"
    );

    let binv = Repo::<eq_db_repos::tables::bot_inventories::BotInventories>::new();
    assert_eq!(
        binv.update_item_colors_sql(10, 0xFF00FF, "= 2"),
        "UPDATE `bot_inventories` SET `inst_color` = 16711935 WHERE `bot_id` = 10 AND `slot_id` = 2"
    );
    assert_eq!(
        binv.save_all_armor_colors_sql("bot_data", 100, 0xFF00FF),
        "UPDATE `bot_inventories` SET `inst_color` = 16711935 WHERE `slot_id` IN (2, 17, 7, 9, 10, 12, 18, 19) AND `bot_id` IN (SELECT `bot_id` FROM `bot_data` WHERE `owner_id` = 100)"
    );
    assert_eq!(
        binv.save_all_armor_colors_by_slot_sql("bot_data", 100, 2, 0xFF00FF),
        "UPDATE `bot_inventories` SET `inst_color` = 16711935 WHERE `slot_id` = 2 AND `bot_id` IN (SELECT `bot_id` FROM `bot_data` WHERE `owner_id` = 100)"
    );

    let bss = Repo::<eq_db_repos::tables::bot_spell_settings::BotSpellSettings>::new();
    let spell_setting = eq_db_repos::tables::bot_spell_settings::BotSpellSettings {
        id: 1,
        bot_id: 10,
        spell_id: 15,
        priority: 1,
        min_hp: 20,
        max_hp: 80,
        is_enabled: 1,
    };
    assert_eq!(
        bss.update_spell_setting_sql(&spell_setting),
        "UPDATE `bot_spell_settings` SET priority = 1, min_hp = 20, max_hp = 80, is_enabled = 1 WHERE `bot_id` = 10 AND `spell_id` = 15"
    );
}
