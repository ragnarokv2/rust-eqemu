//! `BotDatabase` (zone/bot_database.cpp): the `bot_data` and `bot_stances` rows of a bot.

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

/// `EQ::invslot::EQUIPMENT_END`
const EQUIPMENT_END: u32 = 22;

/// `BotDatabase::LoadItemBySlot`: the item id in the slot, `Some(0)` for none; None for no bot id, a slot over
/// the equipment or a failed read.
pub async fn load_item_by_slot(db: &Db, bot_id: u32, slot_id: u32) -> Option<u32> {
    if bot_id == 0 || slot_id > EQUIPMENT_END {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let l = db
        .repo::<BotInventories>()
        .get_where(
            &mut c,
            &format!("`bot_id` = {bot_id} AND `slot_id` = {slot_id} LIMIT 1"),
        )
        .await
        .ok()?;
    Some(l.first().map_or(0, |e| e.item_id))
}

/// `BotDatabase::LoadItemSlots`: slot to item id of every row (the slots over the equipment included); None for
/// no bot id or a failed read.
pub async fn load_item_slots(db: &Db, bot_id: u32) -> Option<std::collections::BTreeMap<u16, u32>> {
    if bot_id == 0 {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let l = db
        .repo::<BotInventories>()
        .get_where(&mut c, &format!("`bot_id` = {bot_id}"))
        .await
        .ok()?;
    let mut m = std::collections::BTreeMap::new();
    for e in l {
        // std::map::emplace keeps the first row of a slot
        m.entry(e.slot_id as u16).or_insert(e.item_id);
    }
    Some(m)
}

/// `BotDatabase::DeleteItemBySlot`: false for no bot id or a slot over the equipment.
pub async fn delete_item_by_slot(db: &Db, bot_id: u32, slot_id: u32) -> bool {
    if bot_id == 0 || slot_id > EQUIPMENT_END {
        return false;
    }
    if let Ok(mut c) = db.conn().await {
        let _ = db
            .repo::<BotInventories>()
            .delete_where(
                &mut c,
                &format!("`bot_id` = {bot_id} AND `slot_id` = {slot_id}"),
            )
            .await;
    }
    true
}

/// `BotDatabase::SaveItemBySlot(bot, slot_id, inst)`: the row of the item, with its charges (-1: `INT16_MAX`), color,
/// attunement, custom data, ornamentation and augments, replacing what the slot had. No item is success.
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
    delete_item_by_slot(db, bot_id, slot_id).await;
    let aug = inst.augment_ids();
    let Ok(mut c) = db.conn().await else {
        return false;
    };
    let e = BotInventories {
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
        ornament_hero_model: inst.ornament_hero_model as i32,
        augment_1: aug[0],
        augment_2: aug[1],
        augment_3: aug[2],
        augment_4: aug[3],
        augment_5: aug[4],
        augment_6: aug[5],
        ..Default::default()
    };
    db.repo::<BotInventories>()
        .insert_one(&mut c, e)
        .await
        .is_ok_and(|r| r.inventories_index != 0)
}

/// `BotDatabase::SaveEquipmentColor(bot_id, slot_id, color)`: one slot, or every armor slot for -2.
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
    let Ok(mut c) = db.conn().await else {
        return false;
    };
    db.repo::<BotInventories>()
        .update_item_colors(&mut c, bot_id, color, &clause)
        .await
        .is_ok()
}

/// `BotDatabase::SaveAllArmorColorBySlot(owner_id, slot_id, rgb)`: the slot of every bot of the owner.
pub async fn save_all_armor_color_by_slot(db: &Db, owner_id: u32, slot_id: i16, rgb: u32) -> bool {
    if owner_id == 0 {
        return false;
    }
    if let Ok(mut c) = db.conn().await {
        let _ = db
            .repo::<BotInventories>()
            .save_all_armor_colors_by_slot(&mut c, &db.t("bot_data"), owner_id, slot_id, rgb)
            .await;
    }
    true
}

/// `BotDatabase::SaveAllArmorColors(owner_id, rgb)`: every armor slot of every bot of the owner.
pub async fn save_all_armor_colors(db: &Db, owner_id: u32, rgb: u32) -> bool {
    if owner_id == 0 {
        return false;
    }
    let Ok(mut c) = db.conn().await else {
        return false;
    };
    db.repo::<BotInventories>()
        .save_all_armor_colors(&mut c, &db.t("bot_data"), owner_id, rgb)
        .await
        .is_ok()
}
