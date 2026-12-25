//! A bot's blocked buff list (zone/bot.cpp:12437-12750 `Bot::SetBotBlockedBuff`, `Bot::SetBotBlockedPetBuff`,
//! `Bot::IsBlockedBuff`, `Bot::IsBlockedPetBuff`, `Bot::CleanBotBlockedBuffs`, `Bot::CopyBotBlockedBuffs`,
//! `Bot::CopyBotBlockedPetBuffs`;
//! bot_database.cpp:2466-2571 `LoadBotBlockedBuffs`, `SaveBotBlockedBuffs`, `DeleteBotBlockedBuffs`). The lists of
//! beneficial spells a bot (and its pet) does not want landed on it. `Bots:AllowBotBlockedBuffs` turns them on.

use eq_db_repos::tables::bot_blocked_buffs::BotBlockedBuffs as Row;

use crate::Server;

/// `BotBlockedBuffs`
#[derive(Clone, Debug, PartialEq)]
pub struct BlockedBuff {
    pub bot_id: u32,
    pub spell_id: u32,
    pub blocked: bool,
    pub blocked_pet: bool,
}

impl Server {
    fn bot_blocked_list(&self, bot: u16) -> Option<&Vec<BlockedBuff>> {
        Some(&self.entity.npcs.get(&bot)?.bot.as_deref()?.blocked_buffs)
    }

    /// `Bot::CleanBotBlockedBuffs`: an invalid spell, or an entry that blocks nothing, goes.
    pub(crate) fn bot_clean_blocked_buffs(&mut self, bot: u16) {
        let valid: Vec<bool> = self
            .bot_blocked_list(bot)
            .map(|l| l.iter().map(|b| self.spells.is_valid(b.spell_id)).collect())
            .unwrap_or_default();
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            let mut i = 0;
            b.blocked_buffs.retain(|e| {
                i += 1;
                valid[i - 1] && (e.blocked || e.blocked_pet)
            });
        }
    }

    /// `Bot::SetBotBlockedBuff` (`pet` false) and `Bot::SetBotBlockedPetBuff` (`pet` true).
    // used by ^blockedbuffs and ^blockedpetbuffs (the commands worker)
    #[allow(dead_code)]
    pub(crate) fn bot_set_blocked_buff(&mut self, bot: u16, spell_id: u16, block: bool, pet: bool) {
        if !self.spells.is_valid(u32::from(spell_id)) {
            let text = if pet {
                "Failed to set blocked pet buff."
            } else {
                "Failed to set blocked buff."
            };
            self.bot_owner_message(bot, text);
            return;
        }
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            let id = b.bot_id;
            match b
                .blocked_buffs
                .iter_mut()
                .find(|e| e.spell_id == u32::from(spell_id))
            {
                Some(e) if pet => e.blocked_pet = block,
                Some(e) => e.blocked = block,
                None => b.blocked_buffs.push(BlockedBuff {
                    bot_id: id,
                    spell_id: u32::from(spell_id),
                    blocked: !pet && block,
                    blocked_pet: pet && block,
                }),
            }
        }
        self.bot_clean_blocked_buffs(bot);
    }

    /// `Bot::IsBlockedBuff` (`pet` false) and `Bot::IsBlockedPetBuff` (`pet` true).
    pub(crate) fn bot_is_blocked_buff(&mut self, bot: u16, spell_id: i32, pet: bool) -> bool {
        if !u32::try_from(spell_id).is_ok_and(|s| self.spells.is_valid(s)) {
            let text = if pet {
                "Failed to get blocked pet buff."
            } else {
                "Failed to get blocked buff."
            };
            self.bot_owner_message(bot, text);
            return false;
        }
        self.bot_clean_blocked_buffs(bot);
        self.bot_blocked_list(bot)
            .and_then(|l| l.iter().find(|e| e.spell_id as i32 == spell_id))
            .is_some_and(|e| if pet { e.blocked_pet } else { e.blocked })
    }

    /// `Bot::CopyBotBlockedBuffs` (`pet` false) and `Bot::CopyBotBlockedPetBuffs` (`pet` true): both clear the whole
    /// list of `to` first, and copy the one flag only (an upstream quirk).
    // used by ^clone (the commands worker)
    #[allow(dead_code)]
    pub(crate) fn bot_copy_blocked_buffs(&mut self, from: u16, to: u16, pet: bool) {
        let list = self.bot_blocked_list(from).cloned().unwrap_or_default();
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&to)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.blocked_buffs.clear();
        }
        for e in list {
            let flag = if pet { e.blocked_pet } else { e.blocked };
            self.bot_set_blocked_buff(to, e.spell_id as u16, flag, pet);
        }
    }

    /// `BotDatabase::LoadBotBlockedBuffs` (called by `Bot::Bot` with `Bots:AllowBotBlockedBuffs` on): a list with
    /// no rows leaves the list as it is.
    pub(crate) async fn bot_load_blocked_buffs(&mut self, bot: u16) {
        if !self.rules.b("Bots:AllowBotBlockedBuffs") {
            return;
        }
        let Some(bot_id) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| b.bot_id)
        else {
            return;
        };
        let rows = match self.db.conn().await {
            Ok(mut c) => self
                .db
                .repo::<Row>()
                .get_where(&mut c, &format!("`bot_id` = {bot_id}"))
                .await
                .unwrap_or_default(),
            Err(_) => vec![],
        };
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.blocked_buffs.clear();
            if !rows.is_empty() {
                b.blocked_buffs = rows
                    .iter()
                    .map(|r| BlockedBuff {
                        bot_id: r.bot_id,
                        spell_id: r.spell_id,
                        blocked: r.blocked != 0,
                        blocked_pet: r.blocked_pet != 0,
                    })
                    .collect();
            }
        }
    }

    /// `BotDatabase::SaveBotBlockedBuffs` (called by `Bot::Save` with `Bots:AllowBotBlockedBuffs` on): the rows are
    /// replaced by the entries that block something.
    pub(crate) async fn bot_save_blocked_buffs(&mut self, bot: u16) -> bool {
        if !self.rules.b("Bots:AllowBotBlockedBuffs") {
            return true;
        }
        let Some((bot_id, list)) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| (b.bot_id, b.blocked_buffs.clone()))
        else {
            return false;
        };
        // DeleteBotBlockedBuffs: false for no id
        if bot_id == 0 {
            return false;
        }
        let Ok(mut c) = self.db.conn().await else {
            return false;
        };
        let repo = self.db.repo::<Row>();
        crate::db::ok(
            repo.delete_where(&mut c, &format!("`bot_id` = {bot_id}"))
                .await,
            "bot blocked buffs delete",
        );
        let rows: Vec<Row> = list
            .iter()
            .filter(|e| e.blocked || e.blocked_pet)
            .map(|e| Row {
                bot_id,
                spell_id: e.spell_id,
                blocked: u8::from(e.blocked),
                blocked_pet: u8::from(e.blocked_pet),
            })
            .collect();
        if rows.is_empty() {
            return true;
        }
        crate::db::ok(
            repo.delete_where(&mut c, &format!("`bot_id` = {bot_id}"))
                .await,
            "bot blocked buffs delete",
        );
        if crate::db::ok(
            repo.insert_many(&mut c, &rows).await,
            "bot blocked buffs insert",
        ) == 0
        {
            crate::db::ok(
                repo.delete_where(&mut c, &format!("`bot_id` = {bot_id}"))
                    .await,
                "bot blocked buffs delete",
            );
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::spells::casting::tests::world;
    use crate::spell_effects::tests::spell;

    /// bot.cpp:12642-12750: the list per bot, the flags apart, entries that block nothing or name no spell gone;
    /// `Bot::IsBlockedBuff` on a bot target and on the pet of a bot (spells.cpp:4043) follow `Bots:AllowBotBlockedBuffs`;
    /// the copies clear the whole list of the target first and copy one flag.
    #[tokio::test]
    async fn a_bot_blocks_the_buffs_it_lists() {
        let (mut s, bot, _, _) = world().await;
        s.spells.insert_for_test(spell(500, 0, 1, 0, false));
        s.spells.insert_for_test(spell(501, 0, 1, 0, false));
        s.rules.set("Bots:AllowBotBlockedBuffs", "true");
        s.bot_set_blocked_buff(bot, 500, true, false);
        s.bot_set_blocked_buff(bot, 501, true, true);
        assert!(s.bot_is_blocked_buff(bot, 500, false) && !s.bot_is_blocked_buff(bot, 500, true));
        assert!(s.bot_is_blocked_buff(bot, 501, true) && !s.bot_is_blocked_buff(bot, 501, false));
        assert!(s.is_blocked_buff(bot, 500));
        s.rules.set("Bots:AllowBotBlockedBuffs", "false");
        assert!(!s.is_blocked_buff(bot, 500));
        s.rules.set("Bots:AllowBotBlockedBuffs", "true");
        // an unblocked entry is cleaned away; an invalid spell is refused
        s.bot_set_blocked_buff(bot, 500, false, false);
        s.bot_set_blocked_buff(bot, 9999, true, false);
        let l = &s.entity.npcs[&bot].bot.as_deref().unwrap().blocked_buffs;
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].spell_id, 501);
    }
}
