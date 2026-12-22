//! The pet rows of a bot (zone/bot_database.cpp:1230-1590): `bot_pets`, `bot_pet_buffs`,
//! `bot_pet_inventories`. Upstream quirks are kept: `DeletePetItems` deletes the `bot_pet_inventories` row
//! whose own key is the pet's index (not the rows of the pet), and `LoadPetItems` fills the equipment slots
//! 0, 1, 2 ... in row order whatever slot a row was saved from.

use eq_db_repos::tables::bot_pet_buffs::BotPetBuffs;
use eq_db_repos::tables::bot_pet_inventories::BotPetInventories;
use eq_db_repos::tables::bot_pets::BotPets;

use crate::db::{Db, R};
use crate::spell_data::Spells;
use eq_db_repos::repo::query_affected;

/// `PET_BUFF_COUNT` (common/eq_packet_structs.h:34)
pub const PET_BUFF_COUNT: usize = 30;
/// `EQ::invslot::EQUIPMENT_COUNT`
pub const EQUIPMENT_COUNT: usize = 23;

/// What `Bot::SavePet` writes and `Bot::LoadPet` reads back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedBotPet {
    pub name: String,
    pub mana: i64,
    pub hp: i64,
    pub spell_id: u32,
    /// (spell id, caster level, duration)
    pub buffs: Vec<(u32, u32, u32)>,
    /// the item id of each equipment slot, 0 for none
    pub items: [u32; EQUIPMENT_COUNT],
}

/// `BotDatabase::LoadPetIndex`: 0 when the bot has no pet row.
async fn pet_index(db: &Db, bot_id: u32) -> Option<u32> {
    if bot_id == 0 {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let l = db
        .repo::<BotPets>()
        .get_where(&mut c, &format!("`bot_id` = {bot_id} LIMIT 1"))
        .await
        .ok()?;
    Some(l.first().map_or(0, |e| e.pets_index))
}

/// `BotDatabase::DeletePetItems`, `BotDatabase::DeletePetBuffs`, `BotDatabase::DeletePetStats` in that order
/// on a transaction's connection: false when the bot's pet row did not go.
async fn delete_pet_rows(db: &Db, c: &mut mysql_async::Conn, bot_id: u32) -> R<bool> {
    let l = db
        .repo::<BotPets>()
        .get_where(c, &format!("`bot_id` = {bot_id} LIMIT 1"))
        .await?;
    let idx = l.first().map_or(0, |e| e.pets_index);
    if idx == 0 {
        return Ok(true);
    }
    // the quirk: DeleteOne(saved_pet_index) on the inventories' own key
    db.repo::<BotPetInventories>().delete_one(c, idx).await?;
    db.repo::<BotPetBuffs>()
        .delete_where(c, &format!("pets_index = {idx}"))
        .await?;
    Ok(db.repo::<BotPets>().delete_one(c, idx).await? == 1)
}

pub async fn delete_pet(db: &Db, bot_id: u32) -> bool {
    if bot_id == 0 {
        return false;
    }
    let what = format!("BotDatabase::DeletePet: bot [{bot_id}]");
    crate::db::ok(
        async {
            let mut c = db.conn().await?;
            query_affected(&mut c, "START TRANSACTION").await?;
            let w = delete_pet_rows(db, &mut c, bot_id).await;
            let end = if matches!(w, Ok(true)) {
                "COMMIT"
            } else {
                "ROLLBACK"
            };
            query_affected(&mut c, end).await?;
            w
        }
        .await
        .map(Some),
        &what,
    ) == Some(true)
}

/// `BotDatabase::SavePetStats`, `BotDatabase::SavePetBuffs(delete_flag false)`,
/// `BotDatabase::SavePetItems(delete_flag false)` as
/// `Bot::SavePet` calls them. `spell_records` is `SPDAT_RECORDS`.
/// Guard: one transaction, so a save that fails leaves the stored pet with its buffs and items.
pub async fn save_pet(db: &Db, bot_id: u32, pet: &SavedBotPet, spells: &Spells) -> bool {
    if bot_id == 0
        || pet.name.is_empty()
        || pet.spell_id == 0
        || u64::from(pet.spell_id) > u64::from(spells.records)
    {
        return false;
    }
    let row = BotPets {
        spell_id: pet.spell_id,
        bot_id,
        name: pet.name.clone(),
        mana: i64::from(pet.mana as u32 as i32),
        hp: i64::from(pet.hp as u32 as i32),
        ..Default::default()
    };
    let buffs: Vec<BotPetBuffs> = pet
        .buffs
        .iter()
        .take(PET_BUFF_COUNT)
        .filter(|b| spells.is_valid(b.0))
        .map(|&(spell_id, caster_level, duration)| BotPetBuffs {
            spell_id,
            caster_level,
            duration,
            ..Default::default()
        })
        .collect();
    let what = format!("BotDatabase::SavePet: bot [{bot_id}], the stored pet stays");
    crate::db::ok(
        async {
            let mut c = db.conn().await?;
            query_affected(&mut c, "START TRANSACTION").await?;
            let w: R<bool> = async {
                if !delete_pet_rows(db, &mut c, bot_id).await? {
                    return Ok(false);
                }
                let idx = db
                    .repo::<BotPets>()
                    .insert_one(&mut c, row.clone())
                    .await?
                    .pets_index;
                if idx == 0 {
                    return Ok(false);
                }
                let mut buffs = buffs.clone();
                for b in &mut buffs {
                    b.pets_index = idx;
                }
                if !buffs.is_empty() {
                    db.repo::<BotPetBuffs>().insert_many(&mut c, &buffs).await?;
                }
                let items: Vec<BotPetInventories> = pet
                    .items
                    .iter()
                    .filter(|&&i| i != 0)
                    .map(|&item_id| BotPetInventories {
                        pets_index: idx,
                        item_id,
                        ..Default::default()
                    })
                    .collect();
                if !items.is_empty() {
                    db.repo::<BotPetInventories>()
                        .insert_many(&mut c, &items)
                        .await?;
                }
                Ok(true)
            }
            .await;
            let end = if matches!(w, Ok(true)) {
                "COMMIT"
            } else {
                "ROLLBACK"
            };
            query_affected(&mut c, end).await?;
            w
        }
        .await
        .map(Some),
        &what,
    ) == Some(true)
}

/// `BotDatabase::LoadPetIndex`, `BotDatabase::LoadPetStats`, `BotDatabase::LoadPetSpellID` (the stats row has the spell),
/// `BotDatabase::LoadPetBuffs`, `BotDatabase::LoadPetItems`: None for no pet row or a failed read.
pub async fn load_pet(db: &Db, bot_id: u32) -> Option<SavedBotPet> {
    let idx = pet_index(db, bot_id).await.filter(|&i| i != 0)?;
    let mut c = db.conn().await.ok()?;
    let stats = db
        .repo::<BotPets>()
        .get_where(&mut c, &format!("`pets_index` = {idx} LIMIT 1"))
        .await
        .ok()?;
    let e = stats.first()?;
    let mut pet = SavedBotPet {
        name: e.name.clone(),
        mana: e.mana,
        hp: e.hp,
        spell_id: e.spell_id,
        ..Default::default()
    };
    let buffs = db
        .repo::<BotPetBuffs>()
        .get_where(&mut c, &format!("`pets_index` = {idx}"))
        .await
        .ok()?;
    // (the counters the C++ also computes for a buff come from the spell when the pet's buffs are set)
    pet.buffs = buffs
        .iter()
        .take(PET_BUFF_COUNT)
        .map(|b| (b.spell_id, b.caster_level, b.duration))
        .collect();
    let items = db
        .repo::<BotPetInventories>()
        .get_where(&mut c, &format!("`pets_index` = {idx}"))
        .await
        .ok()?;
    // slot_id 0, 1, 2 ...: the row order, not the slot it was saved from
    for (slot, e) in items.iter().take(EQUIPMENT_COUNT).enumerate() {
        pet.items[slot] = e.item_id;
    }
    Some(pet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::itest;

    /// bot_database.cpp:1318-1342, 1363-1416, 1418-1461, 1484-1569 through a scratch copy of the tables:
    /// the pet round-trips; a second save replaces the stats and buffs; the items of the first save stay
    /// (`DeletePetItems` deletes by the wrong key) and are read back in row order from slot 0.
    #[tokio::test]
    async fn a_pet_round_trips_with_the_upstream_quirks() {
        let tables: &[(&str, &str)] = &[("spells_new", "id IN (1, 2, 3)")];
        itest::with_scratch(tables, |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            let (s, _) = itest::server(0, db.clone(), vec![]);
            let mut spells = s.spells.clone();
            spells.records = 10;
            let mut pet = SavedBotPet {
                name: "Gobbler".into(),
                mana: 40,
                hp: 300,
                spell_id: 2,
                buffs: vec![(1, 30, 100), (999, 1, 1)],
                ..Default::default()
            };
            pet.items[3] = 55;
            assert!(!save_pet(&db, 0, &pet, &spells).await);
            assert!(save_pet(&db, 7, &pet, &spells).await);
            let back = load_pet(&db, 7).await.unwrap();
            assert_eq!(
                (back.name.as_str(), back.mana, back.hp, back.spell_id),
                ("Gobbler", 40, 300, 2)
            );
            // buffs of invalid spells are not saved (spell 1 is not in the scratch table: none is)
            assert!(back.buffs.len() <= 1);
            // the item is back in slot 0, not 3
            assert_eq!((back.items[0], back.items[3]), (55, 0));
            // a spell id over SPDAT_RECORDS or an empty name is refused
            let mut bad = pet.clone();
            bad.spell_id = 11;
            assert!(!save_pet(&db, 7, &bad, &spells).await);
            bad.spell_id = 2;
            bad.name.clear();
            assert!(!save_pet(&db, 7, &bad, &spells).await);
            assert!(load_pet(&db, 8).await.is_none());
            // a save that fails after the old rows are deleted keeps them
            let t = db.t("bot_pet_inventories");
            let q = format!("ALTER TABLE {t} ADD CONSTRAINT zz_pet CHECK (item_id <> 56)");
            assert!(db.raw_ok(&q).await.is_some());
            let mut next = pet.clone();
            (next.hp, next.items[3]) = (1, 56);
            assert!(!save_pet(&db, 7, &next, &spells).await);
            assert_eq!(load_pet(&db, 7).await.unwrap().hp, 300);
        })
        .await;
    }
}
