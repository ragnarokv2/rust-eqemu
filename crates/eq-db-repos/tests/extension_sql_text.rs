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
