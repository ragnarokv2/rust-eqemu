//! EntityList (zone/entity.cpp): the zone's clients. Milestone 1 has the hooks world messages
//! need; the clients themselves arrive with the zone-in milestone.

use crate::structs::emu::{TimeOfDay_Struct, ZoneToZone_Struct};
use crate::{Server, log};

impl Server {
    /// EntityList::UpdateWho(iSendFullUpdate)
    pub fn update_who_all(&mut self, _full: bool) {}

    /// EntityList::MessageStatus
    pub fn message_status(&mut self, _guild: u32, _min_status: i16, _typ: u32, _msg: &[u8]) {}

    /// ServerOP_ZoneToZoneRequest reply for one of our clients.
    pub fn zone_to_zone_reply(&mut self, ztz: &ZoneToZone_Struct) {
        log!(
            Zoning,
            "ZoneToZone reply for [{}] (no such client)",
            String::from_utf8_lossy(&crate::pod::cstr(&ztz.name))
        );
    }

    pub fn set_client_wid(&mut self, _charid: u32, _wid: u32) {}

    pub fn queue_clients_time_of_day(&mut self, _tod: &TimeOfDay_Struct) {}

    pub fn queue_clients_weather(&mut self, _p: &[u8]) {}

    /// The world messages that are about clients.
    pub fn world_handle_client_message(&mut self, op: u16, d: &[u8]) {
        log!(Info, "Unhandled world opcode {op:#06x} ({} bytes)", d.len());
    }

    pub async fn save_all(&mut self) {}

    pub async fn kick_and_save_lsid(&mut self, _lsid: u32, _why: &str) {}

    pub async fn save_and_world_kick_all(&mut self) {}

    pub fn entity_clear(&mut self) {}
}
