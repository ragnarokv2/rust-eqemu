//! The gmsay and Discord outputs of the log system in the zone (zone.h `GMSayHookCallBackProcess` and
//! `DiscordWebhookMessageHandler`, registered by main.cpp and the zone's port assignment). The log call can come
//! from any thread, so the hooks build the lines and queue them; the zone loop delivers them.
//!
//! In a process that hosts the world too (`rust-server`) the Discord handler stays the world's (it is one per
//! process, like the C++ has one per program).

use crate::{Events, LinkEvent, Server};
use eq_log::{CATEGORY_NAMES, Category};
use std::sync::Arc;

const GMSAY: &str = "log_gmsay";
const DISCORD: &str = "log_discord";
/// `DiscordWebhookMessage_Struct`: the webhook id and a 2000 byte message
const DISCORD_MESSAGE_LEN: usize = 2000;
const OP_DISCORD_WEBHOOK_MESSAGE: u16 = 0x4008;

/// What the gmsay handler sends to the GMs: the lines of one log message (`None`: a chat message that would loop)
pub fn gmsay_lines(category: Category, func: &str, message: &str) -> Option<Vec<String>> {
    if message.contains("OP_SpecialMesg") {
        return None;
    }
    // cut to 4000 bytes (a client crash otherwise), at a character edge; '%' would break MessageStatus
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
        let mut out = vec![parts[0].to_string()];
        out.extend(parts[1..].iter().map(|p| format!("--- {p}")));
        return Some(out);
    }
    Some(vec![format!(
        "[{}] [{func}] {message}",
        CATEGORY_NAMES[category as usize]
    )])
}

/// `Discord::FormatDiscordMessage`
pub fn format_discord(category: Category, message: &str) -> String {
    if category == Category::MySQLQuery {
        format!("```sql\n{message}\n```")
    } else {
        format!("{message}\n")
    }
}

/// `Zone::DiscordWebhookMessageHandler`'s text
fn discord_text(category: Category, zone_short_name: &str, message: &str) -> String {
    let prefix = if zone_short_name.is_empty() {
        String::new()
    } else {
        format!(
            "[**{}**] **Zone** [**{zone_short_name}**] ",
            CATEGORY_NAMES[category as usize]
        )
    };
    prefix + &format_discord(category, message)
}

/// Registers the two outputs; they feed the zone's event queue.
pub fn register(events: &Events, hosted: bool) {
    let log = eq_log::instance();
    let ev = events.clone();
    log.set_gmsay_handler(Arc::new(move |c, func, msg| {
        let Some(lines) = gmsay_lines(c, func, msg) else {
            return;
        };
        let mut b = eq_log::gmsay_color(c).to_le_bytes().to_vec();
        for l in lines {
            b.extend(l.as_bytes());
            b.push(0);
        }
        let _ = ev.send((GMSAY, LinkEvent::Message(0, b)));
    }));
    if hosted {
        return;
    }
    let ev = events.clone();
    log.set_discord_handler(Arc::new(move |c, webhook_id, msg| {
        let zone = eq_log::instance().origination_zone();
        let mut b = (webhook_id as u32).to_le_bytes().to_vec();
        b.extend(discord_text(c, &zone, msg).as_bytes());
        let _ = ev.send((DISCORD, LinkEvent::Message(0, b)));
    }));
}

impl Server {
    /// A queued log line: to the GMs in the zone, or to a webhook by way of world
    pub(crate) fn log_relay_event(&mut self, name: &str, d: &[u8]) {
        if name == GMSAY {
            let Some((color, rest)) = d.split_first_chunk::<2>() else {
                return;
            };
            let color = u32::from(u16::from_le_bytes(*color));
            for line in rest.split(|b| *b == 0).filter(|l| !l.is_empty()) {
                self.message_status(0, crate::chat::STATUS_QUEST_TROUPE, color, line);
            }
        } else if let Some((id, text)) = d.split_first_chunk::<4>() {
            // Zone::SendDiscordMessage(webhook_id, message): strn0cpy(q->message, message, 2000)
            let mut p = id.to_vec();
            let mut b = text.to_vec();
            b.truncate(DISCORD_MESSAGE_LEN - 1);
            b.resize(DISCORD_MESSAGE_LEN, 0);
            p.extend(b);
            self.world.send(OP_DISCORD_WEBHOOK_MESSAGE, &p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gmsay_lines_follow_the_zone_handler() {
        let c = Category::Spells;
        let name = CATEGORY_NAMES[c as usize];
        assert_eq!(
            gmsay_lines(c, "f", "100% done"),
            Some(vec![format!("[{name}] [f] 100. done")])
        );
        assert_eq!(gmsay_lines(c, "f", "x OP_SpecialMesg y"), None);
        // a message with lines: the first as it is, the others behind "--- "; a trailing break is no line
        assert_eq!(
            gmsay_lines(c, "f", "a\nb\n\nc\n"),
            Some(vec![
                "a".into(),
                "--- b".into(),
                "--- ".into(),
                "--- c".into()
            ])
        );
        let long = "é".repeat(3000);
        let l = gmsay_lines(c, "f", &long).unwrap();
        assert!(l[0].len() <= 4000 + name.len() + 10);
    }

    #[test]
    fn discord_text_has_the_prefix_and_sql_fence() {
        assert_eq!(discord_text(Category::Spells, "", "hi"), "hi\n");
        assert_eq!(
            discord_text(Category::MySQLQuery, "qeynos", "select 1"),
            format!(
                "[**{}**] **Zone** [**qeynos**] ```sql\nselect 1\n```",
                CATEGORY_NAMES[Category::MySQLQuery as usize]
            )
        );
    }

    #[tokio::test]
    async fn queued_lines_reach_gms_and_the_world_link() {
        let (mut s, _): (Server, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = crate::client::Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.admin = 80;
        c.client_state = crate::client::ClientState::Connected;
        let gm = s.entity.add_client(c);
        let mut c = crate::client::Client::new("127.0.0.1:2".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        let player = s.entity.add_client(c);
        let mut b = 7u16.to_le_bytes().to_vec();
        b.extend(b"one\0two\0");
        s.log_relay_event(GMSAY, &b);
        assert_eq!(s.cl(gm).unwrap().outbox.len(), 2);
        assert!(s.cl(player).unwrap().outbox.is_empty());
        // a short or empty queue entry does nothing
        s.log_relay_event(GMSAY, &[1]);
        s.log_relay_event(DISCORD, &[1, 2]);
        assert_eq!(s.cl(gm).unwrap().outbox.len(), 2);
    }
}
