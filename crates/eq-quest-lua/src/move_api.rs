//! `Client:TeleportToPlayerBy*` (and the Group and Raid forms), the title setters and the last name calls. The zone runs
//! them as one `HostAction::ClientOp` each (they zone a client, read the database or send packets).

use mlua::UserDataMethods;

use crate::api::client_only;
use crate::bindings::Ent;
use crate::host::{ClientOp, EntKind, HostAction};

pub(crate) fn add_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    // TeleportToPlayerByName / ByCharID: the lookup runs after the script, so the call answers true.
    // shortcut: upstream answers whether the player was found.
    for (suffix, scope) in [("", 0u8), ("Group", 1), ("Raid", 2)] {
        let by_name = format!("Teleport{suffix}ToPlayerByName");
        m.add_method(by_name.clone(), move |_, e, name: String| {
            client_only(e, "TeleportToPlayerByName")?;
            e.host.act(HostAction::ClientOp {
                id: e.r.id,
                op: ClientOp::GotoPlayer {
                    name,
                    char_id: 0,
                    scope,
                },
            });
            Ok(true)
        });
        let by_id = format!("Teleport{suffix}ToPlayerByCharID");
        m.add_method(by_id, move |_, e, char_id: u32| {
            client_only(e, "TeleportToPlayerByCharID")?;
            e.host.act(HostAction::ClientOp {
                id: e.r.id,
                op: ClientOp::GotoPlayer {
                    name: String::new(),
                    char_id,
                    scope,
                },
            });
            Ok(true)
        });
    }
    // SetAATitle(title[, save_to_database]): shortcut: the title is set for the session, a new title row is not made
    m.add_method(
        "SetAATitle",
        |_, e, (text, _save): (String, Option<bool>)| {
            client_only(e, "SetAATitle")?;
            e.host.act(HostAction::ClientOp {
                id: e.r.id,
                op: ClientOp::Title {
                    text,
                    suffix: false,
                },
            });
            Ok(())
        },
    );
    m.add_method("SetTitleSuffix", |_, e, text: String| {
        client_only(e, "SetTitleSuffix")?;
        e.host.act(HostAction::ClientOp {
            id: e.r.id,
            op: ClientOp::Title { text, suffix: true },
        });
        Ok(())
    });
    m.add_method("ChangeLastName", |_, e, text: String| {
        if e.r.kind == EntKind::Null {
            return Ok(());
        }
        e.host.act(HostAction::ClientOp {
            id: e.r.id,
            op: ClientOp::LastName { text },
        });
        Ok(())
    });
    // NPC::ClearLastName: ChangeLastName with an empty name
    m.add_method("ClearLastName", |_, e, ()| {
        if e.r.kind == EntKind::Npc {
            e.host.act(HostAction::ClientOp {
                id: e.r.id,
                op: ClientOp::LastName {
                    text: String::new(),
                },
            });
        }
        Ok(())
    });
}
