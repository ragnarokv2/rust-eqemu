//! Discord webhooks in UCS (common/discord/*, common/events/player_event_discord_formatter.cpp): the player event
//! payloads, the queued webhook messages (`ServerOP_DiscordWebhookMessage`, joined up to 1900 characters) and the
//! sender. The sender is a trait: tests use a recorder, the program uses `Curl`.
//! shortcut: delivery runs the system `curl` (no TLS library in the build; Discord webhooks are https only);
//! replace by an in-process client if a TLS dependency is accepted. The TRADE embed is `trade_items_info`.

use rust_queryserv::events::{Ctx, EventLog, decode_container};
use serde_json::Value;
use std::collections::BTreeMap;

/// Discord::SendWebhookMessage / SendPlayerEventMessage's transport.
pub trait Sender: Send {
    fn post(&mut self, url: &str, payload: &str);
}

/// ValidateWebhookUrl
pub fn valid_url(u: &str) -> bool {
    u.contains("http://") || u.contains("https://")
}

/// POSTs through `curl`; a 429 is retried after `retry_after` (at most 10 times), as the C++ loop.
pub struct Curl;

impl Sender for Curl {
    fn post(&mut self, url: &str, payload: &str) {
        use std::io::Write;
        use std::process::{Command, Stdio};
        for _ in 0..=10 {
            let child = Command::new("curl")
                .args([
                    "-sS",
                    "-m",
                    "15",
                    "-X",
                    "POST",
                    "-H",
                    "Content-Type: application/json",
                    "--data-binary",
                    "@-",
                    "-w",
                    "\n%{http_code}",
                    url,
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            let Ok(mut child) = child else {
                eq_log::error!(
                    "[discord] cannot run curl (is it installed and on PATH?): the Discord message is not sent"
                );
                return;
            };
            if let Some(mut i) = child.stdin.take() {
                let _ = i.write_all(payload.as_bytes());
            }
            let Ok(out) = child.wait_with_output() else {
                return;
            };
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            let (body, code) = text.rsplit_once('\n').unwrap_or(("", &text));
            match code.trim() {
                "200" | "204" => return,
                "429" => {
                    let wait = serde_json::from_str::<Value>(body)
                        .ok()
                        .and_then(|v| v["retry_after"].as_f64())
                        .unwrap_or(1.0);
                    eq_clock::real::thread_sleep(std::time::Duration::from_millis(
                        (wait * 1000.0) as u64 + 1000,
                    ));
                }
                c => {
                    eq_log::error!("[discord] Code [{c}] Error [{body}]");
                    return;
                }
            }
        }
    }
}

const MAX_MESSAGE_LENGTH: usize = 1900;

/// DiscordManager: webhook id -> queued messages.
#[derive(Default)]
pub struct Discord {
    queue: BTreeMap<u32, Vec<String>>,
}

impl Discord {
    /// QueueWebhookMessage
    pub fn queue_message(&mut self, id: u32, msg: String) {
        self.queue.entry(id).or_default().push(msg);
    }

    /// ProcessMessageQueue: messages are joined until the next would pass 1900 characters.
    pub fn process(&mut self, urls: &dyn Fn(u32) -> String, s: &mut dyn Sender) {
        for (id, msgs) in std::mem::take(&mut self.queue) {
            let url = urls(id);
            let send = |s: &mut dyn Sender, m: &str| {
                if valid_url(&url) {
                    s.post(&url, &format!("{{\"content\":{}}}", Value::from(m)));
                }
            };
            let mut message = String::new();
            for m in msgs {
                if m.len() + message.len() > MAX_MESSAGE_LENGTH {
                    send(s, &message);
                    message.clear();
                }
                message += &m;
                if message.len() > MAX_MESSAGE_LENGTH {
                    let b = message.as_bytes();
                    for c in b.chunks(MAX_MESSAGE_LENGTH) {
                        send(s, &String::from_utf8_lossy(c));
                    }
                    message.clear();
                }
            }
            if !message.is_empty() {
                send(s, &message);
            }
        }
    }
}

fn commify(n: impl ToString) -> String {
    let s = n.to_string();
    let (neg, d) = s
        .strip_prefix('-')
        .map_or((false, s.as_str()), |d| (true, d));
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if neg { format!("-{out}") } else { out }
}

/// Strings::Money(p, g, s, c)
fn money(v: [u64; 4]) -> String {
    let names = [" platinum", " gold", " silver", " copper"];
    let parts: Vec<String> = (0..4)
        .filter(|&i| v[i] > 0)
        .map(|i| format!("{}{}", v[i], names[i]))
        .collect();
    match parts.len() {
        0 => "0 copper".into(),
        1 => parts[0].clone(),
        n => {
            let mut r = String::new();
            for (i, p) in parts.iter().enumerate() {
                r += p;
                if i + 2 < n {
                    r += ", ";
                } else if i + 2 == n {
                    r += if n > 2 { ", and " } else { " and " };
                }
            }
            r
        }
    }
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}

type Fields = Vec<(String, String)>;

fn field(f: &mut Fields, name: &str, value: String) {
    if !value.is_empty() {
        f.push((name.into(), value));
    }
}

/// BuildDiscordWebhook + BuildBaseEmbed + the cereal single-line output.
fn webhook(x: &Ctx, e: &EventLog, f: &Fields) -> String {
    let t = |b: &[u8]| String::from_utf8_lossy(b).to_string();
    let instance = if e.instance_id > 0 {
        format!("Instance ID [{}]", e.instance_id)
    } else {
        String::new()
    };
    let guild = if x.guild_name.is_empty() {
        String::new()
    } else {
        format!(":shield: **Guild** [{}] ({})", t(&x.guild_name), x.guild_id)
    };
    let content = format!(
        ":trident: **Character** {} ({}) {} :map: **Zone** [{}] ({}) ({}) {}",
        t(&x.character_name),
        e.character_id,
        guild,
        t(&x.zone_long_name),
        t(&x.zone_short_name),
        e.zone_id,
        instance
    );
    let js = |v: &str| Value::from(v).to_string();
    let fields: Vec<String> = f
        .iter()
        .map(|(a, b)| format!("{{\"name\":{},\"value\":{},\"inline\":true}}", js(a), js(b)))
        .collect();
    let idx = usize::try_from(e.event_type_id)
        .unwrap_or(0)
        .min(rust_queryserv::events::MAX - 1);
    let author = format!(
        "[Player Event] {}",
        rust_queryserv::events::EVENT_NAMES[idx]
    );
    format!(
        "{{\"embeds\":[{{\"fields\":[{}],\"title\":\"\",\"description\":\"\",\"timestamp\":\"\",\"author\":{{\"name\":{},\"icon_url\":\"\",\"url\":\"\"}}}}],\"avatar_url\":\"\",\"content\":{}}}",
        fields.join(","),
        js(&author),
        js(&content)
    )
}

fn items_info(list: &Value) -> String {
    let mut out = String::new();
    for h in list.as_array().into_iter().flatten() {
        out += &format!(
            "{} ({}){}{}\n",
            s(h, "item_name"),
            n(h, "item_id"),
            if n(h, "charges") > 1 {
                format!(" Charges: {}", n(h, "charges"))
            } else {
                String::new()
            },
            if h["attuned"].as_bool().unwrap_or(false) {
                " (Attuned)"
            } else {
                ""
            }
        );
        let names = h["augment_names"].as_array().cloned().unwrap_or_default();
        let ids = h["augment_ids"].as_array().cloned().unwrap_or_default();
        for (i, id) in ids.iter().enumerate() {
            let nm = names.get(i).and_then(|v| v.as_str()).unwrap_or("");
            if !nm.is_empty() {
                out += &format!("Augment {}: {} ({})\n", i + 1, nm, id.as_i64().unwrap_or(0));
            }
        }
    }
    out
}

fn coins(m: &Value) -> String {
    let mut out = String::new();
    for (k, label, nl) in [
        ("platinum", "Platinum", "\n"),
        ("gold", "Gold", "\n"),
        ("silver", "Silver", "\n"),
        ("copper", "Copper", ""),
    ] {
        if n(m, k) != 0 {
            out += &format!(":moneybag: {} {label}{nl}", commify(n(m, k)));
        }
    }
    out
}

/// FormatTradeEvent's item list of one side. Kept C++ quirks: the augment lines 1 to 3 and 6 have no newline,
/// 4 and 5 do; the second side's items end with an extra newline.
fn trade_items_info(list: &Value, second: bool) -> String {
    let mut out = String::new();
    for i in list.as_array().into_iter().flatten() {
        let mut aug = String::new();
        for k in 1..=6 {
            if n(i, &format!("augment_{k}_id")) > 0 {
                aug += &format!(
                    "Augment {k}: {} ({})",
                    s(i, &format!("augment_{k}_name")),
                    n(i, &format!("augment_{k}_id"))
                );
                if k == 4 || k == 5 {
                    aug.push('\n');
                }
            }
        }
        let charges = if n(i, "charges") > 1 {
            format!(" Charges: {}", n(i, "charges"))
        } else {
            String::new()
        };
        let bag = if i["in_bag"].as_bool().unwrap_or(false) {
            " (Bagged Item)"
        } else {
            ""
        };
        out += &format!(
            "{} ({}){}\nSlot: {} ({}){}\n{}{}",
            s(i, "item_name"),
            n(i, "item_id"),
            charges,
            slot_name(n(i, "slot")),
            n(i, "slot"),
            bag,
            aug,
            if second { "\n" } else { "" }
        );
    }
    out
}

/// GetDiscordPayloadFromEvent: "" when the event has no embed (or its body does not parse).
pub fn payload(packet: &[u8]) -> String {
    let Some((x, e)) = decode_container(packet) else {
        return String::new();
    };
    // PlayerEventDiscordFormatter::FormatWithNodata: FORAGE_FAILURE, FISH_FAILURE, WENT_ONLINE, WENT_OFFLINE carry
    // no data; their embed has no fields
    if matches!(e.event_type_id, 6 | 8 | 10 | 11) {
        return webhook(&x, &e, &vec![]);
    }
    let Ok(v) = serde_json::from_slice::<Value>(&e.event_data) else {
        return String::new();
    };
    let mut f: Fields = vec![];
    let cost_money = |c: i64| {
        let c = c.max(0) as u64;
        money([c / 1000, c / 100 % 10, c / 10 % 10, c % 10])
    };
    match e.event_type_id {
        3 => field(
            &mut f,
            "Points Gained",
            format!("AA Gained ({})", n(&v, "aa_gained")),
        ),
        4 => {
            let info = if n(&v, "aa_previous_id") != -1 || n(&v, "aa_next_id") != -1 {
                format!(
                    "AA Previous ID ({}) \nAA Next ID ({})",
                    n(&v, "aa_previous_id"),
                    n(&v, "aa_next_id")
                )
            } else {
                String::new()
            };
            field(
                &mut f,
                "AA Purchased",
                format!(
                    "AA ID ({}) \nAA Cost ({}) \n{}",
                    n(&v, "aa_id"),
                    n(&v, "aa_cost"),
                    info
                ),
            );
        }
        32 | 33 => field(
            &mut f,
            "Combine Information",
            format!(
                "{} ({}) \n Made ({})",
                s(&v, "recipe_name"),
                n(&v, "recipe_id"),
                n(&v, "made_count")
            ),
        ),
        31 => {
            let killer = if n(&v, "killer_id") != 0 {
                format!("Killer: {} ({})", s(&v, "killer_name"), n(&v, "killer_id"))
            } else {
                String::new()
            };
            let spell = if n(&v, "spell_id") < 65535 {
                format!("Spell: {} ({})", s(&v, "spell_name"), n(&v, "spell_id"))
            } else {
                String::new()
            };
            let skill = if n(&v, "skill_id") != 0 {
                format!("Skill: {} ({})", s(&v, "skill_name"), n(&v, "skill_id"))
            } else {
                String::new()
            };
            field(
                &mut f,
                "Death Information",
                format!(
                    "{} \nDamage: {} \n {} \n {}",
                    killer,
                    n(&v, "damage"),
                    spell,
                    skill
                ),
            );
        }
        42 => field(
            &mut f,
            "Discovered Item",
            format!("{} ({})", s(&v, "item_name"), n(&v, "item_id")),
        ),
        34 => field(
            &mut f,
            "Dropped Item",
            format!(
                "{} ({})\nSlot: {} ({})",
                s(&v, "item_name"),
                n(&v, "item_id"),
                slot_name(n(&v, "slot_id")),
                n(&v, "slot_id")
            ),
        ),
        6 | 8 | 10 | 11 => {}
        7 => field(
            &mut f,
            "Fishing Information",
            format!("{} ({})", s(&v, "item_name"), n(&v, "item_id")),
        ),
        5 => field(
            &mut f,
            "Foraged Item",
            format!(
                "Item ID ({}) \nItem Name ({})",
                n(&v, "item_id"),
                s(&v, "item_name")
            ),
        ),
        9 => field(
            &mut f,
            "Destroyed Item",
            format!(
                "{} ({}) \nCharges ({}) \nReason ({})",
                s(&v, "item_name"),
                n(&v, "item_id"),
                n(&v, "charges"),
                s(&v, "reason")
            ),
        ),
        12 => field(
            &mut f,
            "Level Information",
            format!(
                "From ({}) > ({}) \nLevels Gained ({})",
                n(&v, "from_level"),
                n(&v, "to_level"),
                n(&v, "levels_gained")
            ),
        ),
        13 => field(
            &mut f,
            "Level Information",
            format!(
                "From ({}) > ({}) \nLevels Lost ({})",
                n(&v, "from_level"),
                n(&v, "to_level"),
                n(&v, "levels_lost")
            ),
        ),
        14 => field(
            &mut f,
            "Looted Item",
            format!(
                "{} ({})\nCharges: {}\nNPC: {} ({})",
                s(&v, "item_name"),
                n(&v, "item_id"),
                n(&v, "charges"),
                s(&v, "corpse_name"),
                n(&v, "npc_id")
            ),
        ),
        21 => field(
            &mut f,
            "Picked Up Item",
            format!("{} ({})", s(&v, "item_name"), n(&v, "item_id")),
        ),
        22 => {
            let npc = format!(
                "{} ({})\nIs Quest Handin: {}",
                s(&v, "npc_name"),
                n(&v, "npc_id"),
                if v["is_quest_handin"].as_bool().unwrap_or(false) {
                    "Yes"
                } else {
                    "No"
                }
            );
            field(&mut f, "NPC", npc);
            let hi = items_info(&v["handin_items"]);
            let hm = coins(&v["handin_money"]);
            let ri = items_info(&v["return_items"]);
            let rm = coins(&v["return_money"]);
            field(&mut f, "Handin Items", hi);
            field(&mut f, "Handin Money", hm);
            field(&mut f, "Return Items", ri);
            field(&mut f, "Return Money", rm);
        }
        29 => {
            field(&mut f, "Message", s(&v, "message"));
            field(&mut f, "Target", s(&v, "target"));
        }
        1 => {
            field(&mut f, "Message", s(&v, "message"));
            if s(&v, "target") != "NONE" {
                field(&mut f, "Target", s(&v, "target"));
            }
        }
        23 => {
            let who = s(&v, "against_who");
            let target = if who.is_empty() {
                String::new()
            } else if who.as_bytes() == x.character_name.as_slice() {
                "Target: Self".into()
            } else {
                format!("Target: {who}")
            };
            field(
                &mut f,
                "Skill Information",
                format!(
                    "Skill: {} \nLevel: ({}/{}) \n{}",
                    n(&v, "skill_id"),
                    n(&v, "value"),
                    n(&v, "max_skill"),
                    target
                ),
            );
        }
        35 => {
            let mut m = coins(&v);
            m = m.replace("Copper", "Copper\n");
            m += &format!(":moneybag: [{}]", commify(n(&v, "player_money_balance")));
            field(&mut f, "Split Money", m);
        }
        24 => field(
            &mut f,
            "Task Information",
            format!(
                "{} ({}) \n {} ({})",
                s(&v, "task_name"),
                n(&v, "task_id"),
                s(&v, "npc_name"),
                n(&v, "npc_id")
            ),
        ),
        25 | 26 => field(
            &mut f,
            "Task Information",
            format!(
                "{} ({}) \nActivity ID ({}) \nDone ({})",
                s(&v, "task_name"),
                n(&v, "task_id"),
                n(&v, "activity_id"),
                n(&v, "done_count")
            ),
        ),
        38 => field(
            &mut f,
            "Purchase Information",
            format!(
                "Item: {} ({})\nTrader: {} ({})\nPrice: {} Amount: {} Total: {}\n:moneybag: [{}]\n",
                s(&v, "item_name"),
                n(&v, "item_id"),
                s(&v, "trader_name"),
                n(&v, "trader_id"),
                commify(n(&v, "price")),
                n(&v, "charges"),
                commify(n(&v, "total_cost")),
                commify(n(&v, "player_money_balance"))
            ),
        ),
        39 => field(
            &mut f,
            "Sale Information",
            format!(
                "Item: {} ({})\nBuyer: {} ({})\nPrice: {} Amount: {} Total: {}\n:moneybag: [{}]\n",
                s(&v, "item_name"),
                n(&v, "item_id"),
                s(&v, "buyer_name"),
                n(&v, "buyer_id"),
                commify(n(&v, "price")),
                n(&v, "charges"),
                commify(n(&v, "total_cost")),
                commify(n(&v, "player_money_balance"))
            ),
        ),
        30 => field(
            &mut f,
            "Resurrect Information",
            format!(
                "From: {} \nSpell: {} ({})",
                s(&v, "resurrecter_name"),
                s(&v, "spell_name"),
                n(&v, "spell_id")
            ),
        ),
        15 | 16 => {
            field(
                &mut f,
                "Merchant",
                format!(
                    "{} ({}) NPC ID ({})",
                    s(&v, "merchant_name"),
                    n(&v, "merchant_type"),
                    n(&v, "npc_id")
                ),
            );
            field(
                &mut f,
                "Item",
                format!(
                    "{} ({}) x({})",
                    s(&v, "item_name"),
                    n(&v, "item_id"),
                    n(&v, "charges")
                ),
            );
            field(
                &mut f,
                "Cost",
                format!(":moneybag: {}", cost_money(n(&v, "cost"))),
            );
            field(
                &mut f,
                "Player Balance",
                format!(
                    ":moneybag: [{}] \n:gem: Currency [{}]",
                    commify(n(&v, "player_money_balance")),
                    n(&v, "player_currency_balance")
                ),
            );
        }
        2 => {
            let id_info = if n(&v, "to_instance_id") > 0 || n(&v, "from_instance_id") > 0 {
                format!(
                    "Instance ID: ({}) :arrow_right: ({})",
                    n(&v, "from_instance_id"),
                    n(&v, "to_instance_id")
                )
            } else {
                String::new()
            };
            let ver_info = if n(&v, "from_instance_version") > 0 || n(&v, "to_instance_version") > 0
            {
                format!(
                    "Instance Version: ({}) :arrow_right: ({})",
                    n(&v, "from_instance_version"),
                    n(&v, "to_instance_version")
                )
            } else {
                String::new()
            };
            field(
                &mut f,
                "Zoning Information",
                format!(
                    "Zone: {} ({}) ({}) :arrow_right: {} ({}) ({})\n{}\n{}",
                    s(&v, "from_zone_long_name"),
                    s(&v, "from_zone_short_name"),
                    n(&v, "from_zone_id"),
                    s(&v, "to_zone_long_name"),
                    s(&v, "to_zone_short_name"),
                    n(&v, "to_zone_id"),
                    id_info,
                    ver_info
                ),
            );
        }
        27 => {
            let (i1, m1) = (
                trade_items_info(&v["character_1_give_items"], false),
                coins(&v["character_1_give_money"]),
            );
            let (i2, m2) = (
                trade_items_info(&v["character_2_give_items"], true),
                coins(&v["character_2_give_money"]),
            );
            field(&mut f, "Character 1 Items", i1);
            field(&mut f, "Character 1 Money", m1);
            field(&mut f, "Character 2 Items", i2);
            field(&mut f, "Character 2 Money", m2);
        }
        _ => return String::new(),
    }
    webhook(&x, &e, &f)
}

/// EQ::invslot::GetInvPossessionsSlotName (the possessions slots; others print as "Unknown")
fn slot_name(id: i64) -> &'static str {
    const N: [&str; 23] = [
        "Charm",
        "Ear 1",
        "Head",
        "Face",
        "Ear 2",
        "Neck",
        "Shoulders",
        "Arms",
        "Back",
        "Wrist 1",
        "Wrist 2",
        "Range",
        "Hands",
        "Primary",
        "Secondary",
        "Finger 1",
        "Finger 2",
        "Chest",
        "Legs",
        "Feet",
        "Waist",
        "Power Source",
        "Ammo",
    ];
    N.get(id as usize)
        .copied()
        .unwrap_or(if id == 33 { "Cursor" } else { "Unknown" })
}

impl crate::ucs::Ucs {
    /// PlayerEventLogs::Init / ReloadSettings (only the webhook ids matter here)
    pub async fn load_event_settings(&mut self) {
        use mysql_async::prelude::Queryable;
        let Some(mut c) = self.db.conn().await else {
            return;
        };
        let sql = rust_queryserv::events::PlayerEvents::settings_select(
            rust_queryserv::sql::Tables::REAL,
        );
        let rows: Vec<mysql_async::Row> = c.query(sql).await.unwrap_or_default();
        let num = |r: &mysql_async::Row, i: usize| {
            r.get_opt::<i64, _>(i).and_then(|v| v.ok()).unwrap_or(0)
        };
        let v: Vec<rust_queryserv::events::Setting> = rows
            .iter()
            .map(|r| rust_queryserv::events::Setting {
                id: num(r, 0),
                event_name: r
                    .get_opt::<Vec<u8>, _>(1)
                    .and_then(|v| v.ok())
                    .unwrap_or_default(),
                event_enabled: num(r, 2) as i8,
                retention_days: num(r, 3) as i32,
                discord_webhook_id: num(r, 4) as i32,
                etl_enabled: num(r, 5) as u8,
            })
            .collect();
        self.events.apply(&v);
    }

    fn webhook_url(&self, id: i32) -> String {
        eq_log::instance()
            .webhooks()
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.webhook_url.clone())
            .unwrap_or_default()
    }

    /// ServerOP_PlayerEvent -> DiscordManager::QueuePlayerEventMessage: sent at once (off the loop thread).
    pub fn player_event(&mut self, d: &[u8]) {
        let Some((_, e)) = decode_container(d) else {
            eq_log::error!("[world] malformed ServerOP_PlayerEvent dropped");
            return;
        };
        let Some(id) = usize::try_from(e.event_type_id)
            .ok()
            .and_then(|i| self.events.settings.get(i))
            .map(|s| s.discord_webhook_id)
            .filter(|&i| i != 0)
        else {
            return;
        };
        let url = self.webhook_url(id);
        if url.is_empty() {
            return;
        }
        let p = payload(d);
        if !p.is_empty() && valid_url(&url) {
            tokio::task::spawn_blocking(move || Curl.post(&url, &p));
        }
    }

    /// DiscordManager::ProcessMessageQueue
    pub fn process_discord(&mut self) {
        let hooks = eq_log::instance().webhooks();
        let urls: std::collections::HashMap<u32, String> = hooks
            .iter()
            .map(|w| (w.id as u32, w.webhook_url.clone()))
            .collect();
        // only the queue is taken here; the (blocking) sends run on a thread of their own
        let mut d = std::mem::take(&mut self.discord);
        tokio::task::spawn_blocking(move || {
            d.process(&|i| urls.get(&i).cloned().unwrap_or_default(), &mut Curl)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_queryserv::events::{Ctx, EventLog, encode_container};

    struct Rec(Vec<(String, String)>);
    impl Sender for Rec {
        fn post(&mut self, u: &str, p: &str) {
            self.0.push((u.into(), p.into()));
        }
    }

    fn packet(t: i32, data: &str) -> Vec<u8> {
        let x = Ctx {
            character_name: b"Bob".to_vec(),
            zone_short_name: b"qeynos".to_vec(),
            zone_long_name: b"South Qeynos".to_vec(),
            ..Default::default()
        };
        let e = EventLog {
            character_id: 7,
            zone_id: 1,
            event_type_id: t,
            event_data: data.into(),
            ..Default::default()
        };
        encode_container(&x, &e)
    }

    #[test]
    fn a_say_event_is_an_embed_with_the_character_line() {
        let p = payload(&packet(29, r#"{"message":"hi","target":"Tom"}"#));
        let v: Value = serde_json::from_str(&p).unwrap();
        assert_eq!(
            v["content"],
            ":trident: **Character** Bob (7)  :map: **Zone** [South Qeynos] (qeynos) (1) "
        );
        assert_eq!(v["embeds"][0]["author"]["name"], "[Player Event] Say");
        assert_eq!(v["embeds"][0]["fields"][1]["name"], "Target");
        assert_eq!(v["embeds"][0]["fields"][1]["inline"], true);
    }

    /// FormatWithNodata: an online or a failed forage is an embed without fields, whatever its body.
    #[test]
    fn the_events_without_data_are_embeds_without_fields() {
        for t in [6, 8, 10, 11] {
            let v: Value = serde_json::from_str(&payload(&packet(t, ""))).unwrap();
            assert_eq!(v["embeds"][0]["fields"], serde_json::json!([]), "event {t}");
        }
        let v: Value = serde_json::from_str(&payload(&packet(10, ""))).unwrap();
        assert_eq!(
            v["embeds"][0]["author"]["name"],
            "[Player Event] Went Online"
        );
    }

    #[test]
    fn money_and_commas_follow_strings_cpp() {
        assert_eq!(money([1, 2, 0, 3]), "1 platinum, 2 gold, and 3 copper");
        assert_eq!(money([0, 0, 0, 0]), "0 copper");
        assert_eq!(commify(1234567), "1,234,567");
        assert_eq!(commify(123), "123");
    }

    #[test]
    fn an_unknown_event_or_bad_body_gives_no_payload() {
        assert_eq!(payload(&packet(50, "{}")), "");
        assert_eq!(payload(&packet(29, "nope")), "");
        assert_eq!(payload(b"short"), "");
    }

    #[test]
    fn queued_messages_are_joined_and_split_at_1900() {
        let mut d = Discord::default();
        d.queue_message(1, "a".repeat(1000));
        d.queue_message(1, "b".repeat(1000));
        d.queue_message(2, "c".into());
        let mut r = Rec(vec![]);
        d.process(
            &|id| {
                if id == 1 {
                    "https://x/1".into()
                } else {
                    "bad".into()
                }
            },
            &mut r,
        );
        assert_eq!(r.0.len(), 2);
        assert!(r.0.iter().all(|(u, _)| u == "https://x/1"));
    }

    #[test]
    fn a_trade_embed_lists_both_sides_with_the_cpp_newlines() {
        let body = r#"{"character_1_id":1,"character_1_name":"A","character_2_id":2,"character_2_name":"B","character_1_give_money":{"platinum":2,"gold":0,"silver":0,"copper":5},"character_2_give_money":{"platinum":0,"gold":0,"silver":0,"copper":0},"character_1_give_items":[{"slot":23,"item_id":9,"augment_1_id":4,"augment_1_name":"Gem","item_name":"Orb","charges":3}],"character_2_give_items":[{"slot":3,"item_id":8,"item_name":"Hat","charges":1,"in_bag":true}]}"#;
        let p = payload(&packet(27, body));
        let v: Value = serde_json::from_str(&p).unwrap();
        let f = &v["embeds"][0]["fields"];
        assert_eq!(f[0]["name"], "Character 1 Items");
        assert_eq!(
            f[0]["value"],
            "Orb (9) Charges: 3\nSlot: Unknown (23)\nAugment 1: Gem (4)"
        );
        assert_eq!(f[1]["value"], ":moneybag: 2 Platinum\n:moneybag: 5 Copper");
        assert_eq!(f[2]["name"], "Character 2 Items");
        assert_eq!(f[2]["value"], "Hat (8)\nSlot: Face (3) (Bagged Item)\n\n");
        assert_eq!(f.as_array().unwrap().len(), 3);
    }
}
