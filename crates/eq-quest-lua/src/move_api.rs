//! `Client:TeleportToPlayerBy*`, the title setters and the last name calls. The zone runs
//! them as one `HostAction::ClientOp` each (they zone a client, read the database or send packets).

use mlua::UserDataMethods;

use crate::api::client_only;
use crate::bindings::Ent;
use crate::host::{ClientOp, EntKind, HostAction};

pub(crate) fn add_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    // TeleportToPlayerByName / ByCharID: the lookup runs after the script, so the call answers true.
    // shortcut: upstream answers whether the player was found.
    m.add_method("TeleportToPlayerByName", |_, e, name: String| {
        client_only(e, "TeleportToPlayerByName")?;
        e.host.act(HostAction::ClientOp {
            id: e.r.id,
            op: ClientOp::GotoPlayer { name, char_id: 0 },
        });
        Ok(true)
    });
    m.add_method("TeleportToPlayerByCharID", |_, e, char_id: u32| {
        client_only(e, "TeleportToPlayerByCharID")?;
        e.host.act(HostAction::ClientOp {
            id: e.r.id,
            op: ClientOp::GotoPlayer {
                name: String::new(),
                char_id,
            },
        });
        Ok(true)
    });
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
