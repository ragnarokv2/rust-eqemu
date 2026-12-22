//! #databuckets (zone/gm_commands/databuckets.cpp, upstream 1d9cb5c): delete, edit and view rows of the
//! `data_buckets` table. The bucket is addressed by its key and its character, NPC and bot ids (0 = not
//! used). The Delete saylink is plain text.

use crate::Server;
use crate::gmcmd::{Sep, to_int};

const USAGE: [&str; 5] = [
    "Usage: #databuckets delete [Key] [Character ID] [NPC ID] [Bot ID]",
    "Usage: #databuckets edit [Key] [Character ID] [NPC ID] [Bot ID] [Value] [Expires]",
    "Usage: #databuckets view [Partial Key] [Character ID] [NPC ID] [Bot ID]",
    "Note: Character ID, NPC ID, and Bot ID are optional if not needed, if needed they are required for specificity",
    "Note: Edit requires Character ID, NPC ID, Bot ID, and Value, Expires is optional and does not modify the existing expiration time if not provided",
];

impl Server {
    pub(crate) async fn run_command_rest12(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_databuckets" => self.cmd_databuckets(id, sep).await,
            _ => return false,
        }
        true
    }

    async fn cmd_databuckets(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Self| {
            for m in USAGE {
                s.gm_msg(id, m);
            }
        };
        let arguments = sep.argnum;
        let sub = sep.a(1).to_lowercase();
        if arguments == 0 || !["delete", "edit", "view"].contains(&sub.as_str()) {
            usage(self);
            return;
        }
        let t = self.db.t("data_buckets");
        let n = |i: usize| -> u32 {
            if sep.is_number(i) {
                to_int(&sep.a(i)) as u32
            } else {
                0
            }
        };
        match sub.as_str() {
            "delete" => {
                if arguments < 2 {
                    usage(self);
                    return;
                }
                let key = sep.a(2);
                let (cid, nid, bid) = (n(3), n(4), n(5));
                let sql = format!(
                    "DELETE FROM {t} WHERE `key` = '{}' AND character_id = {cid} AND npc_id = {nid} AND bot_id = {bid}",
                    eq_db_repos::escape(&key)
                );
                if self.db.raw_ok(&sql).await.is_none() {
                    self.gm_msg(
                        id,
                        &format!("An error occurred deleting data bucket '{key}'."),
                    );
                    return;
                }
                self.gm_msg(id, &format!("Data bucket '{key}' deleted."));
            }
            "edit" => {
                if arguments < 6 {
                    usage(self);
                    return;
                }
                let (key, value) = (sep.a(2), sep.a(6));
                let (cid, nid, bid) = (n(3), n(4), n(5));
                let has_expires = arguments > 6;
                let expires = if arguments > 6 && sep.is_number(7) {
                    n(7)
                } else {
                    0
                };
                let at = if expires > 0 {
                    crate::unix_now() + i64::from(expires)
                } else {
                    0
                };
                let (k, v) = (eq_db_repos::escape(&key), eq_db_repos::escape(&value));
                let existing = self
                    .db
                    .raw(&format!(
                        "SELECT id FROM {t} WHERE `key` = '{k}' AND character_id = {cid} AND npc_id = {nid} AND bot_id = {bid} LIMIT 1"
                    ))
                    .await;
                if let Some(row) = existing.first().and_then(|r| r[0].clone()) {
                    let row = String::from_utf8_lossy(&row).into_owned();
                    let set_expires = if has_expires {
                        format!(", expires = {at}")
                    } else {
                        String::new()
                    };
                    if !self
                        .gm_write(
                            id,
                            &format!(
                                "UPDATE {t} SET `value` = '{v}'{set_expires} WHERE id = {row}"
                            ),
                        )
                        .await
                    {
                        return;
                    }
                } else {
                    if !self.gm_write(id, &format!(
                            "INSERT INTO {t} (`key`, `value`, expires, account_id, character_id, npc_id, bot_id, zone_id, instance_id) VALUES ('{k}', '{v}', {at}, 0, {cid}, {nid}, {bid}, 0, 0)"
                        )).await {
                        return;
                    }
                }
                let shown = if expires == 0 {
                    "Never".to_string()
                } else {
                    expires.to_string()
                };
                self.gm_msg(
                    id,
                    &format!(
                        "Bucket Edited | Key: {key} Value: {value} Expires: {shown} Character ID: {cid} NPC ID: {nid} Bot ID: {bid}"
                    ),
                );
            }
            _ => {
                if arguments < 2 {
                    usage(self);
                    return;
                }
                let key = sep.a(2);
                let mut filter = format!("`key` LIKE '%{}%'", eq_db_repos::escape(&key));
                for (col, v) in [("character_id", n(3)), ("npc_id", n(4)), ("bot_id", n(5))] {
                    if v != 0 {
                        filter += &format!(" AND `{col}` = {v}");
                    }
                }
                let rows = self
                    .db
                    .raw(&format!(
                        "SELECT id, `key`, `value`, expires, character_id, npc_id, bot_id FROM {t} WHERE {filter} LIMIT 50"
                    ))
                    .await;
                if rows.is_empty() {
                    self.gm_msg(id, &format!("No data buckets found matching '{key}'."));
                    return;
                }
                let text = |v: &Option<Vec<u8>>| {
                    String::from_utf8_lossy(v.as_deref().unwrap_or(b"")).into_owned()
                };
                let mut table = vec![vec![
                    "ID".to_string(),
                    "Key".to_string(),
                    "Value".to_string(),
                    "Expires".to_string(),
                    "Character ID".to_string(),
                    "NPC ID".to_string(),
                    "Bot ID".to_string(),
                ]];
                for (i, r) in rows.iter().enumerate() {
                    let expires = text(&r[3]);
                    let shown = if expires == "0" {
                        "Never".to_string()
                    } else {
                        expires
                    };
                    table.push(vec![
                        text(&r[0]),
                        text(&r[1]),
                        text(&r[2]),
                        shown,
                        text(&r[4]),
                        text(&r[5]),
                        text(&r[6]),
                    ]);
                    let (k, v, c, np, b) = (
                        text(&r[1]),
                        text(&r[2]),
                        text(&r[4]),
                        text(&r[5]),
                        text(&r[6]),
                    );
                    self.gm_msg(
                        id,
                        &format!(
                            "Bucket {} | Key: {k} | Value: {v} | Character ID: {c} NPC ID: {np} Bot ID: {b} | [#databuckets delete {k} {c} {np} {b}]",
                            i + 1
                        ),
                    );
                }
                self.send_popup(id, "Data Buckets", &Self::table(&table));
                let count = rows.len();
                self.gm_msg(
                    id,
                    &format!(
                        "Found {count} data bucket{} matching '{key}'{}.",
                        if count != 1 { "s" } else { "" },
                        if count == 50 { ", max reached" } else { "" }
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn databuckets_usage_and_answers() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#databuckets").await.len(), 5);
        assert_eq!(run(&mut s, a, "#databuckets edit k").await.len(), 5);
        assert_eq!(run(&mut s, a, "#databuckets view").await.len(), 5);
        assert_eq!(
            run(&mut s, a, "#databuckets view zzz").await,
            ["No data buckets found matching 'zzz'."]
        );
    }
}
