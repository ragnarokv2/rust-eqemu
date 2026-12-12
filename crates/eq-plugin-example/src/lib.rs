//! The example plugin of docs/plugins.md: it adds `#hello` (answers "Hello, <name>.") and one log line
//! per client that finishes connecting. Nothing else changes; every other hook is the vanilla one.

use std::sync::Arc;

use eq_plugin::zone::{Fut, Server, ZoneHooks};
use eq_plugin::{ApiVersion, Plugin};

pub struct Hello;

impl Plugin for Hello {
    const NAME: &'static str = "hello";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const REQUIRES: ApiVersion = ApiVersion { major: 1, minor: 0 };

    fn zone(&self) -> Option<Arc<dyn ZoneHooks>> {
        Some(Arc::new(HelloZone))
    }
}

/// OP_ChannelMessage's header (`ChannelMessage_Struct`): the text starts after it.
const CHANNEL_MESSAGE_HEADER: usize = 148;
/// Chat::Yellow
const YELLOW: u32 = 15;

/// The text of an OP_ChannelMessage packet, up to its first NUL.
fn channel_text(d: &[u8]) -> &[u8] {
    let t = d.get(CHANNEL_MESSAGE_HEADER..).unwrap_or(&[]);
    &t[..t.iter().position(|&c| c == 0).unwrap_or(t.len())]
}

pub struct HelloZone;

impl ZoneHooks for HelloZone {
    fn client_packet<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        op: eq_plugin::zone::EmuOp,
        d: &'a [u8],
    ) -> Fut<'a, bool> {
        Box::pin(async move {
            if op != eq_rof2::ops::OP_ChannelMessage || channel_text(d) != b"#hello" {
                return false;
            }
            if let Some(c) = z.cl(client) {
                c.message(YELLOW, "Hello from the example plugin.");
            }
            true
        })
    }

    fn complete_connect<'a>(&'a self, _z: &'a mut Server, client: u16) -> Fut<'a, ()> {
        Box::pin(async move {
            eq_log::info!("[hello] client {client} finished connecting");
        })
    }
}
