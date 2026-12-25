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
/// (0..=22), ordered by slot; rows outside the equipment range are skipped as in the C++. None when
/// they could not be read, which is not "no items".
pub async fn load_item_rows(db: &Db, bot_id: u32) -> Option<Vec<BotInventories>> {
    if bot_id == 0 {
        return Some(vec![]);
    }
    let rows = crate::db::ok(
        async {
            let mut c = db.conn().await?;
            db.repo::<BotInventories>()
                .get_where(&mut c, &format!("`bot_id` = {bot_id} ORDER BY `slot_id`"))
                .await
                .map(Some)
        }
        .await,
        "BotDatabase::LoadItems",
    )?;
    Some(rows.into_iter().filter(|e| e.slot_id <= 22).collect())
}

/// `EQ::invslot::EQUIPMENT_END`
const EQUIPMENT_END: u32 = 22;

/// `BotDatabase::LoadItemBySlot` (bot_database.cpp:1075): the item of a slot into `item_id`, left as it was for
/// no row; false for no bot or a slot past the equipment.
pub async fn load_item_by_slot(db: &Db, bot_id: u32, slot_id: u32, item_id: &mut u32) -> bool {
    if bot_id == 0 || slot_id > EQUIPMENT_END {
        return false;
    }
    let Ok(mut c) = db.conn().await else {
        return true;
    };
    let l = db
        .repo::<BotInventories>()
        .get_where(
            &mut c,
            &format!("`bot_id` = {bot_id} AND `slot_id` = {slot_id} LIMIT 1"),
        )
        .await
        .unwrap_or_default();
    if let Some(e) = l.first() {
        *item_id = e.item_id;
    }
    true
}

/// `BotDatabase::LoadItemSlots` (bot_database.cpp:1101): slot -> item of every row of the bot into `m`
/// (`emplace`: a slot already in `m` keeps its value; no range check).
pub async fn load_item_slots(
    db: &Db,
    bot_id: u32,
    m: &mut std::collections::BTreeMap<u16, u32>,
) -> bool {
    if bot_id == 0 {
        return false;
    }
    let Ok(mut c) = db.conn().await else {
        return true;
    };
    let l = db
        .repo::<BotInventories>()
        .get_where(&mut c, &format!("`bot_id` = {bot_id}"))
        .await
        .unwrap_or_default();
    for e in l {
        m.entry(e.slot_id as u16).or_insert(e.item_id);
    }
    true
}

/// `BotDatabase::DeleteItemBySlot` (bot_database.cpp:1178)
pub async fn delete_item_by_slot(db: &Db, bot_id: u32, slot_id: u32) -> bool {
    if bot_id == 0 || slot_id > EQUIPMENT_END {
        return false;
    }
    if let Ok(mut c) = db.conn().await {
        crate::db::ok(
            db.repo::<BotInventories>()
                .delete_where(
                    &mut c,
                    &format!("`bot_id` = {bot_id} AND `slot_id` = {slot_id}"),
                )
                .await,
            "bot item delete",
        );
    }
    true
}

/// `BotDatabase::SaveItemBySlot` (bot_database.cpp:1126): the row of an item in a slot (the slot's row
/// before it is deleted); true without an item, false for no bot or a slot past the equipment. The delete and
/// the insert are one transaction: a failed insert keeps the slot's row (the C++ has lost it then).
pub async fn save_item_by_slot(
    db: &Db,
    bot_id: u32,
    slot_id: u32,
    inst: Option<&crate::item_instance::ItemInstance>,
) -> bool {
    if bot_id == 0 || slot_id > EQUIPMENT_END {
        return false;
    }
    let Some(inst) = inst.filter(|i| i.id() != 0) else {
        return true;
    };
    move_item(db, bot_id, slot_id, Some(inst), None).await == Moved::Yes
}

fn item_row(
    bot_id: u32,
    slot_id: u32,
    inst: &crate::item_instance::ItemInstance,
) -> BotInventories {
    let aug = inst.augment_ids();
    BotInventories {
        bot_id,
        slot_id,
        item_id: inst.id(),
        inst_charges: if inst.charges >= 0 {
            inst.charges as u16
        } else {
            i16::MAX as u16
        },
        inst_color: inst.color,
        inst_no_drop: u8::from(inst.attuned),
        inst_custom_data: inst.custom_data_string(),
        ornament_icon: inst.ornament_icon,
        ornament_id_file: inst.ornament_idfile,
        ornament_hero_model: inst.ornament_hero_model(-1) as i32,
        augment_1: aug[0],
        augment_2: aug[1],
        augment_3: aug[2],
        augment_4: aug[3],
        augment_5: aug[4],
        augment_6: aug[5],
        ..Default::default()
    }
}

/// What a write of a bot's slot came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Moved {
    Yes,
    No,
    /// the COMMIT got no reply and the row cannot be read
    Unknown,
}

/// The bot's row of a slot is replaced (`Some`) or deleted (`None`) and, with `owner` (character id, save),
/// the owner's inventory slot or cursor is written, all in one transaction. A crash or a failed write leaves
/// both tables as they were, so an item that moves is never in both or in neither. (The C++ writes them one by
/// one, and takes the item from the client also when the bot's row did not save.)
pub(crate) async fn move_item(
    db: &Db,
    bot_id: u32,
    slot_id: u32,
    inst: Option<&crate::item_instance::ItemInstance>,
    owner: Option<(u32, &crate::inventory::InvOp)>,
) -> Moved {
    if bot_id == 0 || slot_id > EQUIPMENT_END {
        return Moved::No;
    }
    let Ok(mut c) = db.conn().await else {
        return Moved::No;
    };
    if eq_db_repos::repo::query_affected(&mut c, "START TRANSACTION")
        .await
        .is_err()
    {
        return Moved::No;
    }
    let repo = db.repo::<BotInventories>();
    // taking an item off the bot needs its row (the table has no unique key: more than one goes too): a row already gone means the item was taken before
    let mut ok = repo
        .delete_where(
            &mut c,
            &format!("`bot_id` = {bot_id} AND `slot_id` = {slot_id}"),
        )
        .await
        .is_ok_and(|rows| inst.is_some() || rows >= 1);
    if let Some(inst) = inst {
        ok = ok
            && repo
                .insert_one(&mut c, item_row(bot_id, slot_id, inst))
                .await
                .is_ok_and(|e| e.inventories_index != 0);
    }
    if let Some((char_id, op)) = owner {
        ok = ok
            && match op {
                crate::inventory::InvOp::Slot(s, i) => db
                    .save_inventory(&mut c, char_id, i.as_ref(), *s)
                    .await
                    .is_ok(),
                crate::inventory::InvOp::Cursor(cur) => {
                    matches!(db.save_cursor(&mut c, char_id, cur).await, Ok(true))
                }
                op => crate::inventory::write_op(db, &mut c, char_id, op)
                    .await
                    .is_ok(),
            };
    }
    let end = if ok { "COMMIT" } else { "ROLLBACK" };
    let answered = eq_db_repos::repo::query_affected(&mut c, end).await.is_ok();
    #[cfg(test)]
    let answered = answered && !LOSE_REPLY.get();
    if !ok {
        return Moved::No; // nothing was committed: a ROLLBACK, asked for or the server's own
    }
    if answered {
        return Moved::Yes;
    }
    // no reply to a COMMIT says nothing about it: the bot's row does (the owner's side is in the same
    // transaction). The zone waits here as the queued saves wait to be tried again.
    for attempt in 0..crate::writer::TRIES {
        if attempt > 0 {
            let wait = crate::writer::BACKOFF_MS << (attempt - 1);
            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        }
        match row_holds(db, bot_id, slot_id, inst).await {
            Some(true) => return Moved::Yes,
            Some(false) => return Moved::No,
            None => {}
        }
    }
    Moved::Unknown
}

/// Whether the bot's slot holds what was to be written, every column of the row; None when it cannot be read.
async fn row_holds(
    db: &Db,
    bot_id: u32,
    slot_id: u32,
    inst: Option<&crate::item_instance::ItemInstance>,
) -> Option<bool> {
    #[cfg(test)]
    if FAIL_READ.get() {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let rows = db
        .repo::<BotInventories>()
        .get_where(
            &mut c,
            &format!("`bot_id` = {bot_id} AND `slot_id` = {slot_id}"),
        )
        .await
        .ok()?;
    let want = inst.map(|i| item_row(bot_id, slot_id, i));
    Some(match (rows.first(), want) {
        (None, None) => true,
        (Some(row), Some(mut want)) => {
            want.inventories_index = row.inventories_index;
            *row == want
        }
        _ => false,
    })
}

// A unit test's lost reply: the COMMIT is applied and the server's answer never arrives.
#[cfg(test)]
thread_local! {
    pub(crate) static LOSE_REPLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// and the rows cannot be read back either
    pub(crate) static FAIL_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `BotDatabase::SaveEquipmentColor` (bot_database.cpp:1196): the colour of one equipment slot of a bot, or of
/// the seven armour slots for slot -2 (`BotInventoriesRepository::UpdateItemColors`).
pub async fn save_equipment_color(db: &Db, bot_id: u32, slot_id: i16, color: u32) -> bool {
    if bot_id == 0 {
        return false;
    }
    let all = slot_id == -2;
    if !(0..=EQUIPMENT_END as i16).contains(&slot_id) && !all {
        return false;
    }
    // slotHead, slotArms, slotWrist1, slotHands, slotChest, slotLegs, slotFeet
    let clause = if all {
        "IN (2, 7, 9, 12, 17, 18, 19)".to_string()
    } else {
        format!("= {slot_id}")
    };
    db.raw_ok(&format!(
        "UPDATE `{}` SET `inst_color` = {color} WHERE `bot_id` = {bot_id} AND `slot_id` {clause}",
        db.t("bot_inventories")
    ))
    .await
    .is_some()
}

/// `BotDatabase::SaveAllArmorColorBySlot` (bot_database.cpp:1678): the colour of one slot of every bot of the
/// owner; true whatever the update gave.
pub async fn save_all_armor_color_by_slot(db: &Db, owner_id: u32, slot_id: i16, rgb: u32) -> bool {
    if owner_id == 0 {
        return false;
    }
    db.raw_ok(&format!(
        "UPDATE `{}` SET `inst_color` = {rgb} WHERE `slot_id` = {slot_id} AND `bot_id` IN (SELECT `bot_id` FROM `{}` WHERE `owner_id` = {owner_id})",
        db.t("bot_inventories"),
        db.t("bot_data")
    ))
    .await;
    true
}

/// `BotDatabase::SaveAllArmorColors` (bot_database.cpp:1689): the colour of seven armour slots (Head, Chest,
/// Arms, Wrist1, Wrist2, Hands, Legs) of every bot of the owner. Upstream lists eight slots for seven `{}` and
/// the extra one lands in the owner's place (`owner_id = 19`: another player's bots); here the owner is the owner.
pub async fn save_all_armor_colors(db: &Db, owner_id: u32, rgb: u32) -> bool {
    if owner_id == 0 {
        return false;
    }
    db.raw_ok(&format!(
        "UPDATE `{}` SET `inst_color` = {rgb} WHERE `slot_id` IN (2, 17, 7, 9, 10, 12, 18) AND `bot_id` IN (SELECT `bot_id` FROM `{}` WHERE `owner_id` = {owner_id})",
        db.t("bot_inventories"),
        db.t("bot_data")
    ))
    .await
    .is_some()
}

#[cfg(test)]
mod inventory_tests {
    use super::*;
    use crate::itest;

    /// bot_database.cpp:1075-1228, 1678-1696: the one-slot reads and writes of `bot_inventories`, the colour
    /// updates, and the owner-wide colour calls.
    #[tokio::test]
    async fn the_slot_reads_writes_and_colours() {
        itest::with_scratch(&[], |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            for (id, owner) in [(11, 5), (12, 5), (13, 19)] {
                let sql = format!(
                    "INSERT INTO `{prefix}bot_data` (`bot_id`, `owner_id`, `name`) VALUES ({id}, {owner}, 'Bot{id}x')"
                );
                assert!(db.raw_ok(&sql).await.is_some(), "{sql}");
                for slot in [2, 13, 17] {
                    let sql = format!(
                        "INSERT INTO `{prefix}bot_inventories` (`bot_id`, `slot_id`, `item_id`) VALUES ({id}, {slot}, {})",
                        1000 + slot
                    );
                    assert!(db.raw_ok(&sql).await.is_some(), "{sql}");
                }
            }
            let prefix = &prefix;
            let color = |bot: u32, slot: u32| {
                let db = &db;
                async move {
                    let r = db
                        .raw(&format!(
                            "SELECT `inst_color` FROM `{prefix}bot_inventories` WHERE `bot_id` = {bot} AND `slot_id` = {slot}"
                        ))
                        .await;
                    String::from_utf8(r[0][0].clone().unwrap()).unwrap()
                }
            };
            let mut item = 7;
            assert!(!load_item_by_slot(&db, 0, 2, &mut item).await);
            assert!(!load_item_by_slot(&db, 11, 23, &mut item).await);
            assert!(load_item_by_slot(&db, 11, 3, &mut item).await);
            assert_eq!(item, 7, "no row leaves the value");
            assert!(load_item_by_slot(&db, 11, 2, &mut item).await);
            assert_eq!(item, 1002);
            let mut m = std::collections::BTreeMap::new();
            assert!(!load_item_slots(&db, 0, &mut m).await);
            assert!(load_item_slots(&db, 11, &mut m).await);
            assert_eq!(m.into_iter().collect::<Vec<_>>(), [(2, 1002), (13, 1013), (17, 1017)]);
            assert!(!delete_item_by_slot(&db, 11, 23).await);
            assert!(delete_item_by_slot(&db, 11, 13).await);
            assert!(delete_item_by_slot(&db, 11, 13).await);
            let mut m = std::collections::BTreeMap::new();
            load_item_slots(&db, 11, &mut m).await;
            assert_eq!(m.len(), 2);
            assert!(save_item_by_slot(&db, 11, 5, None).await, "no item is true");
            assert!(!save_item_by_slot(&db, 0, 5, None).await);
            // one slot
            assert!(save_equipment_color(&db, 11, 2, 77).await);
            assert_eq!((color(11, 2).await, color(11, 17).await), ("77".into(), "0".into()));
            assert!(!save_equipment_color(&db, 0, 2, 1).await);
            assert!(!save_equipment_color(&db, 11, 23, 1).await);
            assert!(!save_equipment_color(&db, 11, -1, 1).await);
            // -2: the seven armour slots of that bot only
            assert!(save_equipment_color(&db, 11, -2, 88).await);
            assert_eq!((color(11, 2).await, color(11, 17).await), ("88".into(), "88".into()));
            assert_eq!(color(12, 17).await, "0");
            // owner-wide, one slot
            assert!(!save_all_armor_color_by_slot(&db, 0, 2, 5).await);
            assert!(save_all_armor_color_by_slot(&db, 5, 2, 99).await);
            assert_eq!((color(11, 2).await, color(12, 2).await, color(13, 2).await), ("99".into(), "99".into(), "0".into()));
            // the owner's bots only, the seven slots (not 13, not another owner's)
            assert!(!save_all_armor_colors(&db, 0, 5).await);
            assert!(save_all_armor_colors(&db, 5, 55).await);
            assert_eq!(
                (color(11, 17).await, color(12, 17).await, color(13, 17).await, color(12, 13).await),
                ("55".into(), "55".into(), "0".into(), "0".into())
            );
        })
        .await;
    }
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
            let items = load_item_rows(&db, clone).await.unwrap();
            assert_eq!(
                items.iter().map(|i| (i.slot_id, i.item_id)).collect::<Vec<_>>(),
                [(0, 1001), (13, 1002)]
            );
            assert_eq!(load_item_rows(&db, 11).await.unwrap().len(), 2);
        })
        .await;
    }
}
