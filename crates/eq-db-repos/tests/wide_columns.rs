//! Columns held as 64-bit: a value past the 32-bit range survives the repo's encode (`values`) and
//! decode (`from_row`) unchanged. Holds whether the column is INT or BIGINT in the database.

use eq_db_repos::repo::{Cells, Entity};
use eq_db_repos::tables::bot_data::BotData;
use eq_db_repos::tables::bot_pets::BotPets;
use eq_db_repos::tables::character_pet_info::CharacterPetInfo;
use eq_db_repos::tables::mail::Mail;
use eq_db_repos::tables::quest_globals::QuestGlobals;
use eq_db_repos::tables::respawn_times::RespawnTimes;
use mysql_async::Value;
use mysql_common::constants::ColumnType;
use mysql_common::packets::Column;
use mysql_common::row::new_row;
use std::sync::Arc;

/// 3,000,000,000 is past i32::MAX; 2,200,000,000 seconds is 2039-09-18.
const BIG_HP: i64 = 3_000_000_000;
const AFTER_2038: i64 = 2_200_000_000;

/// The text-protocol row the server would return for `e` (every cell as bytes).
fn round_trip<E: Entity>(e: &E) -> E {
    let cells: Vec<Value> = e
        .values()
        .into_iter()
        .map(|v| match v {
            Value::Int(i) => Value::Bytes(i.to_string().into_bytes()),
            Value::UInt(i) => Value::Bytes(i.to_string().into_bytes()),
            v => v,
        })
        .collect();
    let cols: Arc<[Column]> = cells
        .iter()
        .map(|_| Column::new(ColumnType::MYSQL_TYPE_VAR_STRING))
        .collect();
    E::from_row(&Cells(&new_row(cells, cols)))
}

#[test]
fn saved_hp_and_mana_past_i32_round_trip() {
    let p = CharacterPetInfo {
        hp: BIG_HP,
        mana: BIG_HP + 1,
        ..Default::default()
    };
    assert_eq!(round_trip(&p), p);
    let p = BotPets {
        hp: BIG_HP,
        mana: BIG_HP + 1,
        ..Default::default()
    };
    assert_eq!(round_trip(&p), p);
    let b = BotData {
        hp: BIG_HP,
        mana: BIG_HP + 1,
        ..Default::default()
    };
    assert_eq!(round_trip(&b), b);
}

#[test]
fn unix_seconds_past_2038_round_trip() {
    let m = Mail {
        timestamp: AFTER_2038,
        ..Default::default()
    };
    assert_eq!(round_trip(&m), m);
    let q = QuestGlobals {
        expdate: AFTER_2038,
        ..Default::default()
    };
    assert_eq!(round_trip(&q), q);
    let r = RespawnTimes {
        start: AFTER_2038,
        ..Default::default()
    };
    assert_eq!(round_trip(&r), r);
}
