//! The `BotDatabase` queries the commands use (zone/bot_database.cpp): names, counts, the owner's list,
//! the insert of a new bot and the delete of a bot's rows.

use eq_db_repos::tables::bot_create_combinations::BotCreateCombinations;
use eq_db_repos::tables::bot_data::BotData;
use eq_db_repos::tables::bot_inventories::BotInventories;

use crate::db::Db;

/// One row of `BotDatabase::LoadBotsList` (`BotsAvailableList`).
pub struct BotListRow {
    pub class_: u8,
    pub level: u8,
    pub race: u16,
    pub gender: u8,
    pub owner_id: u32,
    pub name: String,
    pub owner_name: String,
}

/// `BotDatabase::GetRaceClassBitmask`: `bot_create_combinations` for the race, 0 for no row.
pub async fn race_class_bitmask(db: &Db, race: u16) -> u32 {
    let Ok(mut c) = db.conn().await else {
        return 0;
    };
    match db
        .repo::<BotCreateCombinations>()
        .find_one(&mut c, u32::from(race))
        .await
    {
        // NewEntity (no row) has race 0
        Ok(e) if e.race != 0 => e.classes,
        _ => 0,
    }
}

/// `BotDatabase::QueryBotCount`: false for no owner. `(bot_count, bot_class_count)`; the class count stays
/// 0 for a class that is no player class.
pub async fn bot_count(db: &Db, owner_id: u32, class_id: u8) -> Option<(u32, u32)> {
    if owner_id == 0 {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let r = db.repo::<BotData>();
    let n = r
        .count(
            &mut c,
            &format!("`owner_id` = {owner_id} AND `name` NOT LIKE '%-deleted-%'"),
        )
        .await
        .unwrap_or(0);
    let k = if (1..=16).contains(&class_id) {
        r.count(
            &mut c,
            &format!(
                "`owner_id` = {owner_id} AND `class` = {class_id} AND `name` NOT LIKE '%-deleted-%'"
            ),
        )
        .await
        .unwrap_or(0)
    } else {
        0
    };
    Some((n as u32, k as u32))
}

/// `BotDatabase::SaveNewBot`'s write: `BotDataRepository::InsertOne`; the new `bot_id`, None when it failed.
pub async fn insert_bot(db: &Db, e: BotData) -> Option<u32> {
    let mut c = db.conn().await.ok()?;
    let e = crate::db::ok(db.repo::<BotData>().insert_one(&mut c, e).await, "bot_data");
    (e.bot_id != 0).then_some(e.bot_id)
}

/// `BotDatabase::CreateCloneBot` (bot_database.cpp:1698): the `bot_data` row of `bot_id` inserted again under
/// the new name (a new id); the new id, None for no id, an empty name or a failed insert. A bot with no row
/// is cloned as `NewEntity` is (all zero), as `FindOne` gives upstream.
pub async fn create_clone_bot(db: &Db, bot_id: u32, clone_name: &str) -> Option<u32> {
    if bot_id == 0 || clone_name.is_empty() {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let mut e = crate::db::ok(
        db.repo::<BotData>().find_one(&mut c, bot_id).await,
        "bot_data",
    );
    // `insert_bot` takes a connection of its own
    drop(c);
    e.bot_id = 0;
    e.name = clone_name.to_string();
    insert_bot(db, e).await
}

/// `BotDatabase::CreateCloneBotInventory` (bot_database.cpp:1720): every `bot_inventories` row of `bot_id`
/// inserted again for `clone_id` (new `inventories_index`); true for no rows.
pub async fn create_clone_bot_inventory(db: &Db, bot_id: u32, clone_id: u32) -> bool {
    if bot_id == 0 || clone_id == 0 {
        return false;
    }
    let Ok(mut c) = db.conn().await else {
        return false;
    };
    let r = db.repo::<BotInventories>();
    let Ok(mut l) = r.get_where(&mut c, &format!("`bot_id` = {bot_id}")).await else {
        return false;
    };
    if l.is_empty() {
        return true;
    }
    for e in &mut l {
        e.inventories_index = 0;
        e.bot_id = clone_id;
    }
    r.insert_many(&mut c, &l).await.is_ok()
}

/// `BotDatabase::LoadBotID`: (bot_id, class) of the first bot of that name that is not deleted; (0, 0)
/// for none. Not by owner (upstream checks the owner in `Bot::Spawn`). None when the query failed.
pub async fn load_bot_id(db: &Db, name: &str) -> Option<(u32, u8)> {
    if name.is_empty() {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let l = db
        .repo::<BotData>()
        .get_where(
            &mut c,
            &format!(
                "`name` = '{}' AND `name` NOT LIKE '%-deleted-%' LIMIT 1",
                eq_db_repos::escape(name)
            ),
        )
        .await
        .ok()?;
    Some(l.first().map_or((0, 0), |e| (e.bot_id, e.class_ as u8)))
}

/// `BotDatabase::LoadBotsList(owner_id, bots_list, by_account)`: None for no owner id or a failed query.
pub async fn load_bots_list(
    db: &Db,
    owner_id: u32,
    owner_name: &str,
    by_account: bool,
) -> Option<Vec<BotListRow>> {
    if owner_id == 0 {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let filter = if by_account {
        format!(
            "`owner_id` IN (SELECT `id` FROM `{cd}` WHERE `account_id` = \
             (SELECT `account_id` FROM `{cd}` WHERE `id` = {owner_id})) AND `name` NOT LIKE '%-deleted-%'",
            cd = db.t("character_data")
        )
    } else {
        format!("`owner_id` = {owner_id} AND `name` NOT LIKE '%-deleted-%'")
    };
    let l = db.repo::<BotData>().get_where(&mut c, &filter).await.ok()?;
    Some(
        l.into_iter()
            .map(|e| BotListRow {
                class_: e.class_ as u8,
                level: e.level,
                race: e.race as u16,
                gender: e.gender as u8,
                owner_id: e.owner_id,
                // strn0cpy into char[64]
                name: e.name.chars().take(63).collect(),
                // `Database::GetCharNameByID` of the owner for the account list, "You" for the owner's own
                owner_name: if by_account {
                    owner_name.to_string()
                } else {
                    "You".to_string()
                },
            })
            .collect(),
    )
}

/// The `bot_heal_rotation_*`, pet, buff, timer, setting and blocked buff rows of a bot go in `Bot::DeleteBot`
/// (bot.cpp:1425) and `BotDatabase::Delete*`; `BotDatabase::DeleteBot` takes the `bot_data` row.
///
/// Not copied: `BotDatabase::DeleteItems` (bot_database.cpp) calls `BotInventoriesRepository::DeleteOne(bot_id)`,
/// which deletes the inventory row whose own index is the bot's id, another bot's item. The rows of this bot
/// are deleted by `bot_id` (`Bots:BotSoftDeletes` off, as upstream intends).
pub async fn delete_bot(db: &Db, bot_id: u32, name: &str, soft_deletes: bool) -> bool {
    if bot_id == 0 {
        return false;
    }
    let q = |sql: String| async move { db.raw_ok(&sql).await.is_some() };
    // DeleteHealRotation
    let hr = db
        .raw(&format!(
            "SELECT `heal_rotation_index` FROM `{}` WHERE `bot_id` = {bot_id} LIMIT 1",
            db.t("bot_heal_rotations")
        ))
        .await;
    if let Some(i) = hr
        .first()
        .and_then(|r| r.first())
        .and_then(|c| c.as_deref())
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(|s| s.parse::<u32>().ok())
    {
        for t in [
            "bot_heal_rotation_targets",
            "bot_heal_rotation_members",
            "bot_heal_rotations",
        ] {
            q(format!(
                "DELETE FROM `{}` WHERE `heal_rotation_index` = {i}",
                db.t(t)
            ))
            .await;
        }
    }
    if !q(format!(
        "DELETE FROM `{}` WHERE `bot_id` = {bot_id}",
        db.t("bot_heal_rotation_members")
    ))
    .await
        || !q(format!(
            "DELETE FROM `{}` WHERE `target_name` LIKE '{}'",
            db.t("bot_heal_rotation_targets"),
            eq_db_repos::escape(name)
        ))
        .await
    {
        return false;
    }
    // DeletePet: DeletePetItems, DeletePetBuffs, DeletePetStats
    let pet = db
        .raw(&format!(
            "SELECT `pets_index` FROM `{}` WHERE `bot_id` = {bot_id} LIMIT 1",
            db.t("bot_pets")
        ))
        .await;
    if let Some(i) = pet
        .first()
        .and_then(|r| r.first())
        .and_then(|c| c.as_deref())
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(|s| s.parse::<u32>().ok())
    {
        q(format!(
            "DELETE FROM `{}` WHERE `pets_index` = {i}",
            db.t("bot_pet_inventories")
        ))
        .await;
        q(format!(
            "DELETE FROM `{}` WHERE `pets_index` = {i}",
            db.t("bot_pet_buffs")
        ))
        .await;
        q(format!(
            "DELETE FROM `{}` WHERE `pets_index` = {i}",
            db.t("bot_pets")
        ))
        .await;
    }
    if !soft_deletes {
        for t in [
            "bot_inventories",
            "bot_timers",
            "bot_buffs",
            "bot_stances",
            "bot_settings",
            "bot_blocked_buffs",
        ] {
            q(format!(
                "DELETE FROM `{}` WHERE `bot_id` = {bot_id}",
                db.t(t)
            ))
            .await;
        }
    }
    q(format!(
        "DELETE FROM `{}` WHERE `bot_id` = {bot_id}",
        db.t("bot_data")
    ))
    .await
}

impl crate::Server {
    /// `Bot::AddBotStartingItems(race_id, class_id)` (bot.cpp:8843): the `bot_starting_items` rows of the race and
    /// class (and the content filter) that the bot can wear, inserted into `bot_inventories`.
    pub(crate) async fn bot_add_starting_items(&mut self, bot_id: u32, race: u16, class: u8) {
        use eq_db_repos::tables::bot_starting_items::BotStartingItems;
        if !crate::npc::is_player_race(race) || !(1..=16).contains(&class) {
            return;
        }
        let race_bit = crate::item_data::player_race_bit(race);
        let class_bit = crate::item_data::player_class_bit(u16::from(class));
        let filter = format!(
            "(races & {race_bit} OR races = 0) AND (classes & {class_bit} OR classes = 0) {}",
            self.content.filter_criteria()
        );
        let rows = match self.db.conn().await {
            Ok(mut c) => self
                .db
                .repo::<BotStartingItems>()
                .get_where(&mut c, &filter)
                .await
                .unwrap_or_default(),
            Err(_) => return,
        };
        if rows.is_empty() {
            return;
        }
        self.load_items(rows.iter().map(|r| r.item_id).collect())
            .await;
        let any_race = self.rules.b("Bots:AllowBotEquipAnyRaceGear");
        let mut out = vec![];
        for e in rows {
            let Some(item) = self.get_item(e.item_id) else {
                continue;
            };
            // Mob::CanClassEquipItem, Mob::CanRaceEquipItem (the base race is the race of a new bot)
            let class_ok = item.Classes == 65535 || item.Classes & u32::from(class_bit) != 0;
            let race_ok = item.Races == 65535 || item.Races & u32::from(race_bit) != 0;
            if class_ok && (race_ok || any_race) {
                out.push(BotInventories {
                    bot_id,
                    slot_id: e.slot_id as u32,
                    item_id: e.item_id,
                    inst_charges: u16::from(e.item_charges),
                    augment_1: e.augment_one,
                    augment_2: e.augment_two,
                    augment_3: e.augment_three,
                    augment_4: e.augment_four,
                    augment_5: e.augment_five,
                    augment_6: e.augment_six,
                    ..Default::default()
                });
            }
        }
        if out.is_empty() {
            return;
        }
        if let Ok(mut c) = self.db.conn().await {
            crate::db::ok(
                self.db
                    .repo::<BotInventories>()
                    .insert_many(&mut c, &out)
                    .await,
                "bot inventory insert",
            );
        }
    }
}
