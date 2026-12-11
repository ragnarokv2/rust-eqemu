//! `BotDatabase::LoadBotBlockedBuffs` and `SaveBotBlockedBuffs` (zone/bot_database.cpp:2466, 2499) and the bot's own
//! list of blocked buffs (`Bot::IsBlockedBuff`, `IsBlockedPetBuff`, `CleanBotBlockedBuffs`, zone/bot.cpp:12664-12740),
//! read with `Bots:AllowBotBlockedBuffs`.

use eq_db_repos::tables::bot_blocked_buffs::BotBlockedBuffs;

use crate::Server;
use crate::db::Db;

/// `BotBlockedBuffs`: the buff `spell_id` is blocked on the bot (`blocked`) and on its pet (`blocked_pet`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BotBlockedBuff {
    pub spell_id: u32,
    pub blocked: bool,
    pub blocked_pet: bool,
}

/// `Bot::CleanBotBlockedBuffs`: entries of an invalid spell, or blocked for neither, go.
pub fn clean(list: &mut Vec<BotBlockedBuff>, is_valid: &dyn Fn(u32) -> bool) {
    list.retain(|b| is_valid(b.spell_id) && (b.blocked || b.blocked_pet));
}

/// `Bot::IsBlockedBuff` (`pet` false) and `Bot::IsBlockedPetBuff` (`pet` true): the first entry of the spell
/// answers; false for an invalid spell or none.
pub fn is_blocked(
    list: &mut Vec<BotBlockedBuff>,
    spell_id: u32,
    pet: bool,
    is_valid: &dyn Fn(u32) -> bool,
) -> bool {
    if !is_valid(spell_id) {
        return false;
    }
    clean(list, is_valid);
    list.iter()
        .find(|b| b.spell_id == spell_id)
        .is_some_and(|b| if pet { b.blocked_pet } else { b.blocked })
}

/// The rows `SaveBotBlockedBuffs` writes: the entries blocked for either.
pub(crate) fn save_rows(bot_id: u32, list: &[BotBlockedBuff]) -> Vec<BotBlockedBuffs> {
    list.iter()
        .filter(|b| b.blocked || b.blocked_pet)
        .map(|b| BotBlockedBuffs {
            bot_id,
            spell_id: b.spell_id,
            blocked: u8::from(b.blocked),
            blocked_pet: u8::from(b.blocked_pet),
        })
        .collect()
}

/// `BotDatabase::LoadBotBlockedBuffs`: the rows of the bot, None for an error.
pub async fn load(db: &Db, bot_id: u32) -> Vec<BotBlockedBuff> {
    let Ok(mut c) = db.conn().await else {
        return vec![];
    };
    db.repo::<BotBlockedBuffs>()
        .get_where(&mut c, &format!("`bot_id` = {bot_id}"))
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|e| BotBlockedBuff {
            spell_id: e.spell_id,
            blocked: e.blocked != 0,
            blocked_pet: e.blocked_pet != 0,
        })
        .collect()
}

/// `BotDatabase::SaveBotBlockedBuffs`: the old rows go (`DeleteBotBlockedBuffs`), then the blocked entries are
/// inserted; false when the insert fails (the rows are deleted again).
pub async fn save(db: &Db, bot_id: u32, list: &[BotBlockedBuff]) -> bool {
    if bot_id == 0 {
        return false;
    }
    let table = db.t("bot_blocked_buffs");
    db.raw_ok(&format!("DELETE FROM `{table}` WHERE `bot_id` = {bot_id}"))
        .await;
    let rows = save_rows(bot_id, list);
    if rows.is_empty() {
        return true;
    }
    let Ok(mut c) = db.conn().await else {
        return false;
    };
    if db
        .repo::<BotBlockedBuffs>()
        .insert_many(&mut c, &rows)
        .await
        .is_ok_and(|n| n > 0)
    {
        return true;
    }
    db.raw_ok(&format!("DELETE FROM `{table}` WHERE `bot_id` = {bot_id}"))
        .await;
    false
}

impl Server {
    /// `Bot::IsBlockedBuff` / `IsBlockedPetBuff` of the bot `id`.
    pub(crate) fn bot_is_blocked_buff(&mut self, id: u16, spell_id: u32, pet: bool) -> bool {
        let spells = &self.spells;
        let valid = |s: u32| spells.is_valid(s);
        self.entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
            .is_some_and(|b| is_blocked(&mut b.blocked_buffs, spell_id, pet, &valid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(spell_id: u32, blocked: bool, blocked_pet: bool) -> BotBlockedBuff {
        BotBlockedBuff {
            spell_id,
            blocked,
            blocked_pet,
        }
    }

    /// bot.cpp:12664-12740: the first entry of the spell answers; entries blocked for neither, or of an invalid
    /// spell, are dropped before every answer; an invalid spell is never blocked.
    #[test]
    fn the_lists_answer_for_the_bot_and_its_pet() {
        let valid = |s: u32| s != 9;
        let mut l = vec![
            b(1, true, false),
            b(2, false, true),
            b(3, false, false),
            b(9, true, true),
        ];
        assert!(is_blocked(&mut l, 1, false, &valid));
        assert!(!is_blocked(&mut l, 1, true, &valid));
        assert!(!is_blocked(&mut l, 2, false, &valid));
        assert!(is_blocked(&mut l, 2, true, &valid));
        assert_eq!(
            l.len(),
            2,
            "the entry of neither and the invalid spell went"
        );
        assert!(!is_blocked(&mut l, 9, false, &valid));
        assert!(!is_blocked(&mut l, 4, false, &valid));
    }

    /// bot_database.cpp:2499-2554: only the entries blocked for either are written.
    #[test]
    fn only_the_blocked_entries_are_saved() {
        let rows = save_rows(
            7,
            &[b(1, true, false), b(2, false, false), b(3, false, true)],
        );
        assert_eq!(
            rows.iter()
                .map(|r| (r.bot_id, r.spell_id, r.blocked, r.blocked_pet))
                .collect::<Vec<_>>(),
            [(7, 1, 1, 0), (7, 3, 0, 1)]
        );
    }

    /// bot_database.cpp:2466-2554 through a scratch copy of `bot_blocked_buffs`: the rows load as entries; a save
    /// replaces them with the blocked ones only (an empty save leaves none).
    #[tokio::test]
    async fn the_rows_round_trip() {
        crate::itest::with_scratch(&[], |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            assert!(!save(&db, 0, &[]).await);
            assert!(
                save(
                    &db,
                    5,
                    &[b(10, true, false), b(11, false, false), b(12, false, true)]
                )
                .await
            );
            let l = load(&db, 5).await;
            assert_eq!(l.len(), 2);
            assert!(l.contains(&b(10, true, false)) && l.contains(&b(12, false, true)));
            assert!(load(&db, 6).await.is_empty());
            // a new save replaces the old rows
            assert!(save(&db, 5, &[b(13, true, true)]).await);
            assert_eq!(load(&db, 5).await, [b(13, true, true)]);
            assert!(save(&db, 5, &[]).await);
            assert!(load(&db, 5).await.is_empty());
        })
        .await;
    }
}
