//! Hot reload (a Rust-only improvement; nothing runs unless a GM command, a world reload request or
//! the opt-in script watcher asks). What reloads and what needs a restart: PORTING_STATUS.md,
//! "Hot reload".

use crate::Server;

/// `ServerReload::Type` (common/server_reload_types.h): the values this zone acts on.
pub mod kind {
    pub const QUESTS: i32 = 22;
    pub const QUESTS_TIMER_RESET: i32 = 23;
    pub const RULES: i32 = 24;
}

/// `ServerReload::Request` (24 bytes) for `kind`; `zone_server_id` 0 = every zone.
pub fn request(kind: i32, zone_server_id: u32) -> Vec<u8> {
    let mut b = vec![0u8; 24];
    b[..4].copy_from_slice(&kind.to_le_bytes());
    b[20..24].copy_from_slice(&zone_server_id.to_le_bytes());
    b
}

impl Server {
    /// `WorldServer::SendReload(type, is_global)`: world answers the zone(s) with a reload request.
    pub fn send_reload(&mut self, kind: i32, global: bool) {
        let zsid = match (&self.zone, global) {
            (Some(z), false) => z.zone_server_id,
            _ => 0,
        };
        self.world.send(
            crate::servertalk::OP_SERVER_RELOAD_REQUEST,
            &request(kind, zsid),
        );
    }

    /// `WorldServer::ProcessReload` for the types this port can reload live. Returns what to tell a GM.
    pub async fn server_reload(&mut self, kind: i32) -> Vec<String> {
        match kind {
            kind::QUESTS | kind::QUESTS_TIMER_RESET => {
                let reset = kind == kind::QUESTS_TIMER_RESET;
                let t = std::time::Instant::now();
                let errs = self
                    .quests
                    .as_ref()
                    .map(|q| q.reload(reset))
                    .unwrap_or_default();
                let mut out = vec![format!(
                    "Quests reloaded in {} ms, {} load error(s)",
                    t.elapsed().as_millis(),
                    errs.len()
                )];
                out.extend(errs.into_iter().take(5));
                out
            }
            kind::RULES => {
                self.load_rules("default", true).await;
                vec!["Rules reloaded".into()]
            }
            _ => vec![],
        }
    }
}
