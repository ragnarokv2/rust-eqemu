//! `BotDatabase` (zone/bot_database.cpp): the `bot_data` and `bot_stances` rows of a bot, and the one-field
//! reads of `bot_data` (`GetOwnerID`, `GetBot*ByID`, `GetBotIDsByCharacterID`).

use eq_db_repos::tables::bot_data::BotData;
use eq_db_repos::tables::bot_inventories::BotInventories;
use eq_db_repos::tables::bot_stances::BotStances;

use crate::db::Db;

/// `BotDatabase::LoadBot`'s read: `BotDataRepository::FindOne`; None for no row (bot_id 0) or an error.
pub async fn find_bot(db: &Db, bot_id: u32) -> Option<BotData> {
    if bot_id == 0 {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let e = db.repo::<BotData>().find_one(&mut c, bot_id).await.ok()?;
    (e.bot_id != 0).then_some(e)
}

/// `BotDatabase::GetOwnerID` (bot_database.cpp:350): the owner's character id, 0 for no bot.
pub async fn get_owner_id(db: &Db, bot_id: u32) -> u32 {
    find_bot(db, bot_id).await.map_or(0, |e| e.owner_id)
}

/// `BotDatabase::GetBotClassByID` (2186): `Class::None` (0) for no bot.
pub async fn get_bot_class_by_id(db: &Db, bot_id: u32) -> u8 {
    find_bot(db, bot_id).await.map_or(0, |e| e.class_ as u8)
}

/// `BotDatabase::GetBotGenderByID` (2193): `Gender::Neuter` (2) for no bot.
pub async fn get_bot_gender_by_id(db: &Db, bot_id: u32) -> u8 {
    find_bot(db, bot_id).await.map_or(2, |e| e.gender as u8)
}

/// `BotDatabase::GetBotIDsByCharacterID` (2200): the bots of an owner, of one class when `class_id` is not 0.
pub async fn get_bot_ids_by_character_id(db: &Db, character_id: u32, class_id: u8) -> Vec<u32> {
    let Ok(mut c) = db.conn().await else {
        return vec![];
    };
    let class = if class_id != 0 {
        format!(" AND `class` = {class_id}")
    } else {
        String::new()
    };
    db.repo::<BotData>()
        .get_where(&mut c, &format!("`owner_id` = {character_id}{class}"))
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|e| e.bot_id)
        .collect()
}

/// `BotDatabase::GetBotLevelByID` (2227): 0 for no bot.
pub async fn get_bot_level_by_id(db: &Db, bot_id: u32) -> u8 {
    find_bot(db, bot_id).await.map_or(0, |e| e.level)
}

/// `BotDatabase::GetBotNameByID` (2234): empty for no bot.
pub async fn get_bot_name_by_id(db: &Db, bot_id: u32) -> String {
    find_bot(db, bot_id)
        .await
        .map_or_else(String::new, |e| e.name)
}

/// `BotDatabase::GetBotRaceByID` (2241): `Race::Doug` (0) for no bot.
pub async fn get_bot_race_by_id(db: &Db, bot_id: u32) -> u16 {
    find_bot(db, bot_id).await.map_or(0, |e| e.race as u16)
}

/// `BotDatabase::GetBotExtraHasteByID` (2248): 0 for no bot.
pub async fn get_bot_extra_haste_by_id(db: &Db, bot_id: u32) -> i32 {
    find_bot(db, bot_id).await.map_or(0, |e| e.extra_haste)
}

/// `BotDatabase::LoadInspectMessage` (bot_database.cpp:1592): the text of `bot_inspect_messages` cut to 255
/// bytes; None for a bot with no row (the message stays empty).
pub async fn load_inspect_message(db: &Db, bot_id: u32) -> Option<String> {
    if bot_id == 0 {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let e = db
        .repo::<eq_db_repos::tables::bot_inspect_messages::BotInspectMessages>()
        .find_one(&mut c, bot_id)
        .await
        .ok()?;
    if e.bot_id == 0 {
        return None;
    }
    let mut bytes = eq_db_repos::latin1_encode(&e.inspect_message);
    bytes.truncate(255);
    Some(eq_db_repos::latin1_decode(&bytes))
}

/// `BotDatabase::LoadStance`: the saved stance, None when the bot has no `bot_stances` row.
pub async fn load_stance(db: &Db, bot_id: u32) -> Option<u8> {
    let mut c = db.conn().await.ok()?;
    let l = db
        .repo::<BotStances>()
        .get_where(&mut c, &format!("`bot_id` = {bot_id} LIMIT 1"))
        .await
        .ok()?;
    l.first().map(|e| e.stance_id)
}

/// `BotDatabase::SaveStance`: `BotStancesRepository::ReplaceOne`.
pub async fn save_stance(db: &Db, bot_id: u32, stance_id: u8) -> bool {
    let Ok(mut c) = db.conn().await else {
        return false;
    };
    db.repo::<BotStances>()
        .replace_one(&mut c, &BotStances { bot_id, stance_id })
        .await
        .is_ok()
}

/// `BotDatabase::SaveBot`'s write: `BotDataRepository::UpdateOne` (false for no row or an error).
pub async fn update_bot(db: &Db, e: &BotData) -> bool {
    let Ok(mut c) = db.conn().await else {
        return false;
    };
    db.repo::<BotData>().update_one(&mut c, e).await.is_ok()
}

/// `BotDatabase::LoadItems` (bot_database.cpp): the `bot_inventories` rows of the equipment slots
/// (0..=22), ordered by slot; rows outside the equipment range are skipped as in the C++.
pub async fn load_item_rows(db: &Db, bot_id: u32) -> Vec<BotInventories> {
    if bot_id == 0 {
        return vec![];
    }
    let Ok(mut c) = db.conn().await else {
        return vec![];
    };
    db.repo::<BotInventories>()
        .get_where(&mut c, &format!("`bot_id` = {bot_id} ORDER BY `slot_id`"))
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.slot_id <= 22)
        .collect()
}

#[cfg(test)]
mod getter_tests {
    use super::*;
    use crate::itest;

    /// bot_database.cpp:350, 2186-2253: the one-field reads of `bot_data` and what each gives for a bot with
    /// no row (`Class::None`, `Gender::Neuter`, level 0, no name, `Race::Doug`, no haste, owner 0), and
    /// `GetBotIDsByCharacterID` with and without a class.
    #[tokio::test]
    async fn the_getters_read_one_field_and_default_without_a_row() {
        itest::with_scratch(&[], |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            for (id, owner, class, gender, race, level, name) in [
                (11u32, 5u32, 1u8, 0u8, 8u16, 30u8, "Tanka"),
                (12, 5, 2, 1, 1, 12, "Heala"),
                (13, 6, 1, 0, 2, 1, "Other"),
            ] {
                let sql = format!(
                    "INSERT INTO `{prefix}bot_data` (`bot_id`, `owner_id`, `name`, `class`, `gender`, `race`, `level`, `extra_haste`) VALUES ({id}, {owner}, '{name}', {class}, {gender}, {race}, {level}, 7)"
                );
                assert!(db.raw_ok(&sql).await.is_some(), "{sql}");
            }
            // LoadInspectMessage: no row, then a full length (255) text (the column holds no more)
            assert_eq!(load_inspect_message(&db, 11).await, None);
            let long = "x".repeat(255);
            let sql = format!(
                "INSERT INTO `{prefix}bot_inspect_messages` (`bot_id`, `inspect_message`) VALUES (11, '{long}')"
            );
            assert!(db.raw_ok(&sql).await.is_some(), "{sql}");
            assert_eq!(load_inspect_message(&db, 11).await.unwrap().len(), 255);
            assert_eq!(get_owner_id(&db, 11).await, 5);
            assert_eq!(get_bot_class_by_id(&db, 12).await, 2);
            assert_eq!(get_bot_gender_by_id(&db, 12).await, 1);
            assert_eq!(get_bot_level_by_id(&db, 11).await, 30);
            assert_eq!(get_bot_name_by_id(&db, 13).await, "Other");
            assert_eq!(get_bot_race_by_id(&db, 11).await, 8);
            assert_eq!(get_bot_extra_haste_by_id(&db, 11).await, 7);
            assert_eq!(get_bot_ids_by_character_id(&db, 5, 0).await, [11, 12]);
            assert_eq!(get_bot_ids_by_character_id(&db, 5, 2).await, [12]);
            assert!(get_bot_ids_by_character_id(&db, 99, 0).await.is_empty());
            // no row, and bot 0
            for id in [0, 999] {
                assert_eq!(
                    (
                        get_owner_id(&db, id).await,
                        get_bot_class_by_id(&db, id).await,
                        get_bot_gender_by_id(&db, id).await,
                        get_bot_level_by_id(&db, id).await,
                        get_bot_name_by_id(&db, id).await,
                        get_bot_race_by_id(&db, id).await,
                        get_bot_extra_haste_by_id(&db, id).await,
                    ),
                    (0, 0, 2, 0, String::new(), 0, 0)
                );
            }
        })
        .await;
    }
}

#[cfg(test)]
mod clone_tests {
    use super::*;
    use crate::bot::commands::db::{create_clone_bot, create_clone_bot_inventory};
    use crate::itest;

    /// bot_database.cpp:1698-1740: the clone is the `bot_data` row under a new name and id, and every
    /// `bot_inventories` row again for it with a new index; no rows is true; no name or id is false.
    #[tokio::test]
    async fn the_clone_copies_the_row_and_the_inventory() {
        itest::with_scratch(&[], |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            let sql = format!(
                "INSERT INTO `{prefix}bot_data` (`bot_id`, `owner_id`, `name`, `class`, `race`, `level`) VALUES (11, 5, 'Tanka', 1, 8, 30)"
            );
            assert!(db.raw_ok(&sql).await.is_some(), "{sql}");
            for (slot, item) in [(0, 1001), (13, 1002)] {
                let sql = format!(
                    "INSERT INTO `{prefix}bot_inventories` (`bot_id`, `slot_id`, `item_id`) VALUES (11, {slot}, {item})"
                );
                assert!(db.raw_ok(&sql).await.is_some(), "{sql}");
            }
            assert_eq!(create_clone_bot(&db, 0, "Copy").await, None);
            assert_eq!(create_clone_bot(&db, 11, "").await, None);
            let clone = create_clone_bot(&db, 11, "Copya").await.unwrap();
            assert_ne!(clone, 11);
            let e = find_bot(&db, clone).await.unwrap();
            assert_eq!((e.name.as_str(), e.owner_id, e.race, e.level), ("Copya", 5, 8, 30));
            assert!(!create_clone_bot_inventory(&db, 0, clone).await);
            assert!(!create_clone_bot_inventory(&db, 11, 0).await);
            // a bot with no items clones to true with nothing inserted
            assert!(create_clone_bot_inventory(&db, clone, 99).await);
            assert!(create_clone_bot_inventory(&db, 11, clone).await);
            let items = load_item_rows(&db, clone).await;
            assert_eq!(
                items.iter().map(|i| (i.slot_id, i.item_id)).collect::<Vec<_>>(),
                [(0, 1001), (13, 1002)]
            );
            assert_eq!(load_item_rows(&db, 11).await.len(), 2);
        })
        .await;
    }
}
