//! Small `eq.*` lookups: `get_item_comment`, `get_item_lore`, `get_zone_id_by_long_name`,
//! `get_zone_short_name_by_long_name`, `get_player_corpse_count_by_zone_id`, `get_currency_id`,
//! `get_currency_item_id`, `get_inventory_slot_name`, `get_zone_uptime`, `is_content_flag_enabled`,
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
