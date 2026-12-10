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
