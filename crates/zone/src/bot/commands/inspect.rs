//! `^botinspectmessage` (zone/bot_commands/bot_bot.cpp:618).
//!
//! Upstream bugs not copied (the message of the player is lost, or the command fails without a word):
//! `BotDatabase::SaveInspectMessage` deletes the bot's row and returns true without inserting the new text, and
//! `BotInspectMessagesRepository::SaveAllInspectMessages` is `INSERT .. VALUES (SELECT ..)`, which MySQL refuses,
//! so `all` never saved. Here the text is inserted (for one bot: `REPLACE`; for all: `INSERT .. SELECT`).

use super::actionable::AbType;
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::gmcmd::Sep;

impl Server {
    /// `bot_command_inspect_message`
    pub(crate) async fn bot_command_inspect_message(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(
            id,
            "bot_command_inspect_message",
            &sep.a(0),
            "botinspectmessage",
        ) {
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(id, chat::WHITE, &format!("usage: {arg0} [set | clear] ([actionable: target | byname | ownergroup | ownerraid | targetgroup | namesgroup | healrotationmembers | healrotationtargets | mmr | byclass | byrace | spawned] ([actionable_name]))"));
            self.bot_msg(id, chat::WHITE, "Notes:");
            // ClientVersion() >= SoF: the zone only serves RoF2
            self.bot_msg(
                id,
                chat::WHITE,
                "- Self-inspect and type your bot's inspect message",
            );
            self.bot_msg(
                id,
                chat::WHITE,
                "- Close the self-inspect window to update the server",
            );
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("- Type '{arg0} set' to set the bot's inspect message"),
            );
            return;
        }
        let arg1 = sep.a(1);
        let set = arg1.eq_ignore_ascii_case("set");
        if !set && !arg1.eq_ignore_ascii_case("clear") {
            self.bot_msg(
                id,
                chat::WHITE,
                "This command requires a [set | clear] argument",
            );
            return;
        }
        let (t, sbl) = self.bot_populate_sbl(id, &sep.a(2), u32::MAX, Some(&sep.a(3)), 0);
        if t == AbType::None {
            return;
        }
        // memcpy of the client's InspectMessage_Struct (text[256])
        let mut text = if set {
            self.inspect_message_of(id).await
        } else {
            vec![]
        };
        text.truncate(255);
        if let Some(z) = text.iter().position(|&b| b == 0) {
            text.truncate(z);
        }
        let msg = eq_db_repos::latin1_decode(&text);
        let table = self.db.t("bot_inspect_messages");
        let mut count = 0;
        for &b in &sbl {
            if let Some(o) = self
                .entity
                .npcs
                .get_mut(&b)
                .and_then(|n| n.bot.as_deref_mut())
            {
                o.orders.inspect_message = text.clone();
            }
            if t != AbType::All {
                let bot_id = self.entity.npcs[&b].bot.as_deref().map_or(0, |s| s.bot_id);
                if bot_id == 0 {
                    return;
                }
                // (DeleteInspectMessage, then the insert upstream forgets: a data-loss guard, see the header)
                self.db
                    .raw_ok(&format!("DELETE FROM `{table}` WHERE `bot_id` = {bot_id}"))
                    .await;
                if !msg.is_empty()
                    && self
                        .db
                        .raw_ok(&format!(
                            "INSERT INTO `{table}` (`bot_id`, `inspect_message`) VALUES ({bot_id}, '{}')",
                            eq_db_repos::escape(&msg)
                        ))
                        .await
                        .is_none()
                {
                    return;
                }
            }
            count += 1;
        }
        if t == AbType::All {
            let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
                return;
            };
            let bots = self.db.t("bot_data");
            self.db
                .raw_ok(&format!(
                    "DELETE FROM `{table}` WHERE `bot_id` IN (SELECT `bot_id` FROM `{bots}` WHERE `owner_id` = {cid})"
                ))
                .await;
            if !msg.is_empty()
                && self
                    .db
                    .raw_ok(&format!(
                        "INSERT INTO `{table}` (`bot_id`, `inspect_message`) SELECT `bot_id`, '{}' FROM `{bots}` WHERE `owner_id` = {cid}",
                        eq_db_repos::escape(&msg)
                    ))
                    .await
                    .is_none()
            {
                return;
            }
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "{} all of your bot inspect messages",
                    if set { "Set" } else { "Cleared" }
                ),
            );
        } else {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "{} {count} of your spawned bot inspect messages",
                    if set { "Set" } else { "Cleared" }
                ),
            );
        }
    }
}
