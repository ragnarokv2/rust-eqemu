//! Small `eq.*` lookups: `get_item_comment`, `get_item_lore`, `get_zone_id_by_long_name`,
//! `get_zone_short_name_by_long_name`, `get_player_corpse_count_by_zone_id`, `get_currency_id`,
//! `get_currency_item_id`, `get_inventory_slot_name`, `get_aa_name`, `get_zone_uptime`, `is_content_flag_enabled`,
//! `is_disc_tome`, `count_item` and `convert_money_to_string` (`Strings::Money`).

use crate::Inner;
use crate::host::{DataCall, EntKind, ItemVal};
use mlua::{Lua, Table, UserDataMethods, Value};
use std::rc::Weak;

/// `Strings::Commify`
fn commify(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `Strings::Money(platinum, gold, silver, copper)` with commas: "1 platinum, 2 gold, and 3 silver"
pub(crate) fn money_string(v: [u64; 4]) -> String {
    let names = [" platinum", " gold", " silver", " copper"];
    let parts: Vec<String> = v
        .iter()
        .zip(names)
        .filter(|(n, _)| **n > 0)
        .map(|(n, name)| format!("{}{name}", commify(*n)))
        .collect();
    match parts.len() {
        0 => "0 copper".into(),
        1 => parts[0].clone(),
        2 => format!("{} and {}", parts[0], parts[1]),
        n => format!("{}, and {}", parts[..n - 1].join(", "), parts[n - 1]),
    }
}

pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    macro_rules! def {
        ($name:literal, |$inn:ident, $a:ident : $t:ty| $body:expr) => {{
            let m = me.clone();
            eq.set(
                $name,
                lua.create_function(move |_, $a: $t| {
                    let Some($inn) = m.upgrade() else {
                        return Ok(Default::default());
                    };
                    Ok($body)
                })?,
            )?;
        }};
    }
    // an item row's text; the C++ answers "INVALID ITEM ID IN GETITEM<X>" for an item that does not exist
    def!(
        "get_item_comment",
        |i, id: u32| match i.host.item_field(id, "Comment") {
            Some(ItemVal::Str(s)) => s,
            _ => "INVALID ITEM ID IN GETITEMCOMMENT".to_string(),
        }
    );
    def!(
        "get_item_lore",
        |i, id: u32| match i.host.item_field(id, "Lore") {
            Some(ItemVal::Str(s)) => s,
            _ => "INVALID ITEM ID IN GETITEMLORE".to_string(),
        }
    );
    // the first zone row with that long name (ZoneStore::GetZoneIDByLongName / GetZoneShortNameByLongName)
    def!("get_zone_id_by_long_name", |i, name: String| {
        i.host
            .data_call(DataCall::NameLookup {
                what: "zone_by_long_name_id",
                id: 0,
                name,
            })
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0)
    });
    def!("get_zone_short_name_by_long_name", |i, name: String| {
        i.host
            .data_call(DataCall::NameLookup {
                what: "zone_by_long_name_short",
                id: 0,
                name,
            })
            .unwrap_or_default()
    });
    def!("get_player_corpse_count_by_zone_id", |i, a: (u32, u32)| {
        i.host
            .data_call(DataCall::NameLookup {
                what: "corpse_count_zone",
                id: a.0,
                name: a.1.to_string(),
            })
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0)
    });
    // Zone::GetCurrencyID(item id) / GetCurrencyItemID(currency id): the alternate_currency rows
    def!("get_currency_id", |i, item: u32| {
        i.host
            .data_call(DataCall::NameLookup {
                what: "currency_id",
                id: item,
                name: String::new(),
            })
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0)
    });
    def!("get_currency_item_id", |i, currency: u32| {
        i.host
            .data_call(DataCall::NameLookup {
                what: "currency_item_id",
                id: currency,
                name: String::new(),
            })
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0)
    });
    def!("get_inventory_slot_name", |i, slot: i32| {
        i.host
            .mob_get_str(0, "InvSlotName", [f64::from(slot), 0.0])
            .unwrap_or_default()
    });
    // eq.get_aa_name(aa_id): Zone::GetAAName, the ability's name by a rank id
    def!("get_aa_name", |i, aa_id: i32| {
        i.host
            .mob_get_str(0, "AAName", [f64::from(aa_id), 0.0])
            .unwrap_or_default()
    });
    def!("get_zone_uptime", |i, _a: ()| {
        i.host.mob_get(0, "ZoneUptime", [0.0; 2]).unwrap_or(0.0) as u32
    });
    def!("is_content_flag_enabled", |i, flag: String| matches!(
        i.host.zone_field(&format!("ContentFlag:{flag}")),
        Some(ItemVal::Bool(true))
    ));
    def!("is_disc_tome", |i, item: u32| {
        i.host.mob_get(0, "IsDiscTome", [f64::from(item), 0.0]) == Some(1.0)
    });
    // QuestManager::countitem: the initiator's count of the item (0 without a client)
    def!("count_item", |i, item: u32| {
        i.running_initiator()
            .filter(|r| r.kind == EntKind::Client)
            .map_or(0, |r| i.host.client_count_item(r.id, item))
    });
    // the account's auto login character name by account id (AccountRepository::*AutoLoginCharacterNameByAccountID)
    def!(
        "get_auto_login_character_name_by_account_id",
        |i, account: u32| {
            i.host
                .data_call(DataCall::NameLookup {
                    what: "acct_auto_login_get",
                    id: account,
                    name: String::new(),
                })
                .unwrap_or_default()
        }
    );
    def!("set_auto_login_character_name_by_account_id", |i,
                                                         a: (
        u32,
        String
    )| {
        i.host
            .data_call(DataCall::NameLookup {
                what: "acct_auto_login_set",
                id: a.0,
                name: a.1,
            })
            .as_deref()
            == Some("1")
    });
    // log_combat(message) / log_spells(message) / log(category, message): lines of the server log
    def!("log_combat", |i, m: String| {
        i.host.log_line("combat", &m);
    });
    def!("log_spells", |i, m: String| {
        i.host.log_line("spells", &m);
    });
    def!("log", |i, a: (i32, String)| {
        // the C++ ignores a category outside the known ones; every other category goes to the quest log here
        if a.0 >= 0 {
            i.host.log_line("quests", &a.1);
        }
    });
    // count_spawned_npcs({npc type ids}): NPCs of those types in the zone; the list ends at the first nil, a
    // non-number counts as 0 (EntityList::CountSpawnedNPCs)
    let m = me.clone();
    eq.set(
        "count_spawned_npcs",
        lua.create_function(move |_, t: Value| {
            let Value::Table(t) = t else {
                return Ok(0u32);
            };
            let Some(i) = m.upgrade() else {
                return Ok(0u32);
            };
            let ids: Vec<u32> = (1..)
                .map_while(|k| match t.get::<Value>(k) {
                    Ok(Value::Nil) | Err(_) => None,
                    Ok(Value::Integer(v)) => Some(v as i32 as u32),
                    Ok(Value::Number(v)) => Some(v as i32 as u32),
                    Ok(_) => Some(0),
                })
                .take(10_000)
                .collect();
            if ids.is_empty() {
                return Ok(0);
            }
            let listed = crate::api::npc_list(&i.host);
            let spawned = i.st.borrow();
            // what this event spawned and the host's list does not have (the zone's has it)
            let unlisted = spawned
                .reserved
                .iter()
                .filter(|(id, t)| ids.contains(t) && !listed.iter().any(|e| e.id == *id));
            Ok((listed
                .iter()
                .filter(|e| ids.contains(&i.host.npc_type_id(e.id)))
                .count()
                + unlisted.count()) as u32)
        })?,
    )?;
    // get_instance_ids(zone_name) of the initiator / get_instance_ids_by_char_id(zone_name, char_id): the
    // instance ids the character belongs to in that zone
    for (name, by_char) in [
        ("get_instance_ids", false),
        ("get_instance_ids_by_char_id", true),
    ] {
        let m = me.clone();
        eq.set(
            name,
            lua.create_function(move |lua, (zone, char_id): (String, Option<u32>)| {
                let ids: Vec<u32> = (|| {
                    let i = m.upgrade()?;
                    let cid = match (by_char, char_id) {
                        (true, Some(c)) if c != 0 => c,
                        // a character id of 0 asks for the initiator's
                        _ => i
                            .running_initiator()
                            .filter(|r| r.kind == EntKind::Client)
                            .and_then(|r| i.host.mob(r.id))
                            .map(|m| m.character_id)?,
                    };
                    let v = i.host.data_call(DataCall::NameLookup {
                        what: "instance_ids",
                        id: cid,
                        name: zone,
                    })?;
                    Some(v.split(',').filter_map(|s| s.parse().ok()).collect())
                })()
                .unwrap_or_default();
                lua.create_sequence_from(ids)
            })?,
        )?;
    }
    // lua_convert_money_to_string(table): the empty string for no money or a non-table
    eq.set(
        "convert_money_to_string",
        lua.create_function(|_, t: Value| {
            let Value::Table(t) = t else {
                return Ok(String::new());
            };
            let get = |k: &str| match t.get::<Value>(k) {
                Ok(Value::Integer(v)) => v.max(0) as u64,
                Ok(Value::Number(v)) => v.max(0.0) as u64,
                _ => 0,
            };
            let v = [get("platinum"), get("gold"), get("silver"), get("copper")];
            Ok(if v == [0; 4] {
                String::new()
            } else {
                money_string(v)
            })
        })?,
    )?;
    Ok(())
}

/// Fixed against the C++ (memory safety): a script's break / indent count is capped (the C++ appends without limit)
const MAX_POPUP_REPEAT: u32 = 4096;

/// `DialogueWindow::CenterMessage`: spaces so that the text sits in the middle of the window
pub(crate) fn popup_center(message: &str) -> String {
    if message.is_empty() {
        return String::new();
    }
    // the tags do not count; the length is bytes, as the C++ std::string
    let mut len = 0usize;
    let mut in_tag = false;
    for c in message.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => len += c.len_utf8(),
            _ => {}
        }
    }
    let start = 53.0 - (len as f64 * 0.80);
    let mut buffer = String::new();
    let mut i = 0;
    while f64::from(i) < start {
        buffer.push_str("&nbsp;");
        i += 1;
    }
    format!("{buffer} {message}")
}

/// The `eq.popup_*` html helpers (`DialogueWindow::*`)
pub(crate) fn install_popup(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    let set = |name: &str, f: mlua::Function| eq.set(name, f);
    set(
        "popup_break",
        lua.create_function(|_, n: Option<u32>| {
            Ok("<br>".repeat(n.unwrap_or(1).min(MAX_POPUP_REPEAT) as usize))
        })?,
    )?;
    set(
        "popup_indent",
        lua.create_function(|_, n: Option<u32>| {
            Ok("&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;"
                .repeat(n.unwrap_or(1).min(MAX_POPUP_REPEAT) as usize))
        })?,
    )?;
    set(
        "popup_center_message",
        lua.create_function(|_, m: String| Ok(popup_center(&m)))?,
    )?;
    set(
        "popup_link",
        lua.create_function(|_, (link, msg): (String, Option<String>)| {
            Ok(if link.is_empty() {
                String::new()
            } else {
                let text = msg
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| link.clone());
                format!("<a href=\"{link}\">{text}</a>")
            })
        })?,
    )?;
    for (name, tag) in [("popup_table", "table"), ("popup_table_row", "tr")] {
        set(
            name,
            lua.create_function(move |_, m: String| {
                Ok(if m.is_empty() {
                    String::new()
                } else {
                    format!("<{tag}>{m}</{tag}>")
                })
            })?,
        )?;
    }
    set(
        "popup_table_cell",
        lua.create_function(|_, m: Option<String>| {
            Ok(format!("<td>{}</td>", m.unwrap_or_default()))
        })?,
    )?;
    // popup_color_message(color, message): the color name through the html color table, else the plain text
    let m = me;
    set(
        "popup_color_message",
        lua.create_function(move |_, (color, msg): (String, String)| {
            if msg.is_empty() {
                return Ok(String::new());
            }
            let hex = m
                .upgrade()
                .filter(|_| !color.is_empty())
                .and_then(|i| {
                    i.host.data_call(DataCall::NameLookup {
                        what: "hex_color_exact",
                        id: 0,
                        name: color,
                    })
                })
                .unwrap_or_default();
            Ok(if hex.is_empty() {
                msg
            } else {
                format!("<c \"{hex}\">{msg}</c>")
            })
        })?,
    )?;
    Ok(())
}

/// `Lua_Zone` graveyard calls: the zone's `graveyard_id` names a `graveyard` row
pub(crate) fn add_zone_methods<M: UserDataMethods<crate::data_api::Zone>>(m: &mut M) {
    fn row(z: &crate::data_api::Zone) -> Vec<f64> {
        let host = z.host();
        let id = match host.zone_field("GetGraveyardID") {
            Some(ItemVal::Int(n)) => n.max(0) as u32,
            _ => 0,
        };
        host.data_call(DataCall::NameLookup {
            what: "graveyard",
            id,
            name: String::new(),
        })
        .unwrap_or_default()
        .split(',')
        .map(|v| v.parse().unwrap_or(0.0))
        .collect()
    }
    m.add_method("HasGraveyard", |_, z, ()| {
        Ok(row(z).first().is_some_and(|v| *v > 0.0))
    });
    m.add_method("GetGraveyardZoneID", |_, z, ()| {
        Ok(row(z).first().copied().unwrap_or(0.0) as u32)
    });
    for (name, at) in [
        ("GetGraveyardX", 1usize),
        ("GetGraveyardY", 2),
        ("GetGraveyardZ", 3),
        ("GetGraveyardHeading", 4),
    ] {
        m.add_method(name, move |_, z, ()| {
            Ok(row(z).get(at).copied().unwrap_or(0.0) as f32)
        });
    }
}
