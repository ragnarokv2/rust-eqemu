//! The gmsay and Discord outputs of the log system in world (world_boot.cpp `GMSayHookCallBackProcessWorld`,
//! `DiscordWebhookMessageHandler`, `SendDiscordMessage`). The log call can come from any thread, so the hooks build
//! the lines and queue them on world's event channel; the world loop delivers them.

use crate::world::{Ev, World};
use eq_log::{CATEGORY_NAMES, Category};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

/// `AccountStatus::QuestTroupe`
const QUEST_TROUPE: i16 = 80;
/// `DiscordWebhookMessage_Struct`: the webhook id and a 2000 byte message
const DISCORD_MESSAGE_LEN: usize = 2000;

/// What the world handler emotes to the GMs of every zone (`None`: a chat message that would loop)
pub fn gmsay_lines(category: Category, func: &str, message: &str) -> Option<Vec<String>> {
    if message.contains("OP_SpecialMesg") {
        return None;
    }
    let mut end = message.len().min(4000);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    let message = message[..end].replace('%', ".");
    if message.contains('\n') {
        // std::getline: a last empty piece is not a piece
        let mut parts: Vec<&str> = message.split('\n').collect();
        if parts.len() > 1 && parts.last() == Some(&"") {
            parts.pop();
        }
        return Some(
            parts
                .iter()
                .enumerate()
                .map(|(i, p)| format!(" {}{p}", if i == 0 { " ---" } else { "" }))
                .collect(),
        );
    }
    Some(vec![format!(
        "[{}] [{func}] {message}",
        CATEGORY_NAMES[category as usize]
    )])
}

/// `WorldBoot::DiscordWebhookMessageHandler`'s text
fn discord_text(category: Category, message: &str) -> String {
    let name = CATEGORY_NAMES[category as usize];
    let body = if category == Category::MySQLQuery {
        format!("```sql\n{message}\n```")
    } else {
        format!("{message}\n")
    };
    format!("[**{name}**] **World** {body}")
}

/// Registers the Discord output, and the gmsay one when `Logging:WorldGMSayLogging` is on.
pub fn register(tx: &UnboundedSender<Ev>, gmsay: bool) {
    let log = eq_log::instance();
    if gmsay {
        let tx = tx.clone();
        log.set_gmsay_handler(Arc::new(move |c, func, msg| {
            if let Some(lines) = gmsay_lines(c, func, msg) {
                let _ = tx.send(Ev::LogGmsay {
                    color: u32::from(eq_log::gmsay_color(c)),
                    lines,
                });
            }
        }));
    }
    let tx = tx.clone();
    log.set_discord_handler(Arc::new(move |c, webhook_id, msg| {
        let _ = tx.send(Ev::LogDiscord {
            webhook_id: webhook_id as u32,
            text: discord_text(c, msg),
        });
    }));
}

impl World {
    /// One queued gmsay line: an emote to every zone, shown to the GMs there
    pub fn log_gmsay(&self, color: u32, lines: &[String]) {
        for l in lines {
            let p = crate::zones::emote_packet(b"", 0, QUEST_TROUPE, color, l.as_bytes());
            self.zones_send_all(crate::ops::EmoteMessage, &p);
        }
    }

    /// `WorldBoot::SendDiscordMessage`: to UCS when it is connected
    pub fn log_discord(&self, webhook_id: u32, text: &str) {
        let mut b = text.as_bytes().to_vec();
        b.truncate(DISCORD_MESSAGE_LEN - 1);
        b.resize(DISCORD_MESSAGE_LEN, 0);
        let mut p = webhook_id.to_le_bytes().to_vec();
        p.extend(b);
        self.ucs_send(crate::ops::DiscordWebhookMessage, &p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gmsay_lines_follow_the_world_handler() {
        let c = Category::Spells;
        let name = CATEGORY_NAMES[c as usize];
        assert_eq!(
            gmsay_lines(c, "f", "100% done"),
            Some(vec![format!("[{name}] [f] 100. done")])
        );
        assert_eq!(gmsay_lines(c, "f", "x OP_SpecialMesg y"), None);
        // the first line of several gets " ---" after the space, the others a space
        assert_eq!(
            gmsay_lines(c, "f", "a\nb\n"),
            Some(vec!["  ---a".into(), " b".into()])
        );
    }

    #[test]
    fn discord_text_names_the_world_and_fences_sql() {
        let n = CATEGORY_NAMES[Category::Spells as usize];
        assert_eq!(
            discord_text(Category::Spells, "hi"),
            format!("[**{n}**] **World** hi\n")
        );
        assert!(discord_text(Category::MySQLQuery, "q").ends_with("**World** ```sql\nq\n```"));
    }
}
