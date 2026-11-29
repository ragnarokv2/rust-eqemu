//! Client (world/client.cpp): one RoF2 client at character select. Milestone 1 holds only what
//! the servertalk side refers to; the client protocol lands with eq-rof2.

use std::net::SocketAddr;

use crate::world::World;

/// The character-creation check a server fork can add (for example to hold back races until an
/// expansion is released). The default allows everything, as the public tree does.
pub trait CreateHook: Send + Sync {
    /// false refuses the creation (world answers OP_ApproveName 0, like any failed create)
    fn allow(
        &self,
        _account_id: u32,
        _race: u32,
        _class: u32,
        _deity: u32,
        _start_zone: u32,
    ) -> bool {
        true
    }
}

pub struct AllowAll;
impl CreateHook for AllowAll {}

#[derive(Default)]
pub struct CharCreateData;

pub struct Client {
    pub id: u64,
    pub cle: Option<u32>,
    pub account_id: u32,
}

pub struct Net;

impl World {
    pub async fn clients_process(&mut self) {
        if self.stale_timer.check() {
            self.cl_check_stale();
        }
        if self.poll_cache_timer.check() {
            self.rebuild_zone_server_caches();
        }
    }
    pub fn clients_zone_bootup(&mut self, _zs: u32) {}
    pub fn find_client_by_account_id(&self, account_id: u32) -> Option<u64> {
        self.clients
            .iter()
            .find(|c| c.account_id == account_id)
            .map(|c| c.id)
    }
    pub fn client_clearance(&mut self, _client: u64, _response: i8) {}
    pub fn udp_in(&mut self, _addr: SocketAddr, _data: &[u8]) {}
    pub fn net_tick(&mut self) {}
    pub fn net_pump(&mut self) {}
}

impl World {
    /// LoadCharacterCreateAllocations / LoadCharacterCreateCombos (milestone 2)
    pub async fn load_char_create(&mut self) {}
}

impl World {
    /// EQStreamManager on UDP `port` (milestone 2)
    pub async fn start_client_listener(&mut self, _port: u16) {}
}
