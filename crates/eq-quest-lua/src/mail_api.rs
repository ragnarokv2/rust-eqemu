//! `eq.send_mail`, `eq.send_parcel` and `eq.remove_item` of lua_general.cpp.

use crate::Inner;
use crate::host::{DataCall, EntKind, HostAction};
use mlua::{Lua, Table, Value};
use std::rc::Weak;

/// A field of the `send_parcel` table as a number (nil = 0).
fn num(t: &Table, key: &str) -> u32 {
    match t.get::<Value>(key) {
        Ok(Value::Integer(n)) => n as u32,
        Ok(Value::Number(n)) => n as u32,
        _ => 0,
    }
}

fn text(t: &Table, key: &str) -> String {
    match t.get::<Value>(key) {
        Ok(Value::String(s)) => s.to_string_lossy().to_string(),
        _ => String::new(),
    }
}

pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    // QuestManager::SendMail(to, from, subject, message)
    let m = me.clone();
    eq.set(
        "send_mail",
        lua.create_function(
            move |_, (to, from, subject, message): (String, String, String, String)| {
                if let Some(i) = m.upgrade() {
                    i.host.act(HostAction::SendMail {
                        to,
                        from,
                        subject,
                        message,
                    });
                }
                Ok(())
            },
        )?,
    )?;
    // QuestManager::removeitem(item_id, quantity = 1): the initiator's items
    let m = me.clone();
    eq.set(
        "remove_item",
        lua.create_function(move |_, (item_id, quantity): (u32, Option<u32>)| {
            if let Some(i) = m.upgrade()
                && let Some(r) = i.running_initiator().filter(|r| r.kind == EntKind::Client)
            {
                i.host.act(HostAction::RemoveItem {
                    client: r.id,
                    item_id,
                    quantity: quantity.unwrap_or(1),
                });
            }
            Ok(())
        })?,
    )?;
    // lua_send_parcel(table): name or character_id, item_id and quantity are required; augment_one .. augment_six,
    // from_name and note are optional. False when refused.
    let m = me.clone();
    eq.set(
        "send_parcel",
        lua.create_function(move |_, t: Value| {
            let Value::Table(t) = t else {
                return Ok(false);
            };
            let nil = |k: &str| matches!(t.get::<Value>(k), Ok(Value::Nil) | Err(_));
            if (nil("name") && nil("character_id")) || nil("item_id") || nil("quantity") {
                return Ok(false);
            }
            let Some(i) = m.upgrade() else {
                return Ok(false);
            };
            let max_items = i
                .host
                .rule("Parcel:ParcelMaxItems")
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(50);
            let reply = i.host.data_call(DataCall::ParcelInsert {
                name: text(&t, "name"),
                character_id: num(&t, "character_id"),
                item_id: num(&t, "item_id"),
                quantity: num(&t, "quantity") as i32,
                augments: [
                    num(&t, "augment_one"),
                    num(&t, "augment_two"),
                    num(&t, "augment_three"),
                    num(&t, "augment_four"),
                    num(&t, "augment_five"),
                    num(&t, "augment_six"),
                ],
                from_name: text(&t, "from_name"),
                note: text(&t, "note"),
                max_items,
            });
            let Some((slot, to)) = reply.as_deref().and_then(|r| r.split_once('\t')) else {
                return Ok(false);
            };
            let Ok(slot) = slot.parse() else {
                return Ok(false);
            };
            i.host.act(HostAction::ParcelDelivery {
                slot,
                to: to.to_string(),
            });
            Ok(true)
        })?,
    )?;
    Ok(())
}
