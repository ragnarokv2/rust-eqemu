//! Extension points for a server fork (PLAN §5.5, W1-W14). Every default method is the upstream
//! behaviour, so [`Vanilla`] is plain EQEmu `world.exe`.
//!
//! The hook is shared by every client; state that belongs to one client lives inside the hook,
//! keyed by the client id, and is dropped in [`WorldHooks::client_dropped`]. Hooks that need the
//! whole `World` take `&mut World` and are called through a clone of `World::hooks`.

use std::future::Future;
use std::pin::Pin;

use eq_db_repos::tables::character_data::CharacterData;
use eq_db_repos::tables::inventory::Inventory;
use eq_rof2::EmuOp;

use crate::charcreate::Profile;
use crate::charsel::ItemInfo;
use crate::cle::Cle;
use crate::structs::emu::{CharCreate_Struct, CharacterSelectEntry_Struct};
use crate::world::World;

pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a fresh (not zoning) login does with the character's group rows (W11)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FreshLoginGroup {
    /// delete the `group_id` rows of the character (upstream)
    pub delete_rows: bool,
    /// send the group-leader hint (OP_GroupUpdate action 8) to a fresh login too; upstream sends
    /// it to zoning clients only
    pub send_leader_hint: bool,
}

#[allow(unused_variables)]
pub trait WorldHooks: Send + Sync {
    /// W1: a client packet, before the stock dispatch. `Some(keep_going)` = handled (false
    /// closes the client, as a stock handler returning false does), `None` = stock handling.
    fn client_packet<'a>(
        &'a self,
        w: &'a mut World,
        client: u64,
        op: EmuOp,
        d: &'a [u8],
    ) -> Fut<'a, Option<bool>> {
        Box::pin(async { None })
    }

    /// W2: a client logged in to character select (not a zoning login); its cache goes here
    fn client_connected<'a>(&'a self, w: &'a mut World, client: u64) -> Fut<'a, ()> {
        Box::pin(async {})
    }
    /// W2: the client is gone (`~Client`)
    fn client_dropped<'a>(&'a self, w: &'a mut World, client: u64) -> Fut<'a, ()> {
        Box::pin(async {})
    }

    /// W3: the characters char select lists, after the stock `account_id ... ORDER BY name`
    /// query (not yet cut to the client's character limit)
    fn char_select_characters<'a>(
        &'a self,
        w: &'a mut World,
        client: u64,
        account: u32,
        stock: Vec<CharacterData>,
    ) -> Fut<'a, Vec<CharacterData>> {
        Box::pin(async { stock })
    }

    /// W4: before the entries are built, for the characters about to be listed
    fn char_select_prefetch<'a>(&'a self, w: &'a World, ids: &'a [u32]) -> Fut<'a, ()> {
        Box::pin(async {})
    }
    /// W4: right after the entry's class and deity are set from the character row (the start
    /// zone lookup reads the entry's class and deity afterwards)
    fn char_select_entry_start(
        &self,
        w: &World,
        ch: &CharacterData,
        e: &mut CharacterSelectEntry_Struct,
    ) {
    }
    /// W4: after the equipment of an entry whose inventory loaded
    fn char_select_entry_end(
        &self,
        w: &World,
        ch: &CharacterData,
        inventory: &[&Inventory],
        items: &[ItemInfo],
        e: &mut CharacterSelectEntry_Struct,
    ) {
    }

    /// W5: packets sent right before OP_SendCharInfo (after the membership packets)
    fn before_char_info<'a>(
        &'a self,
        w: &'a mut World,
        client: u64,
    ) -> Fut<'a, Vec<(EmuOp, Vec<u8>)>> {
        Box::pin(async { vec![] })
    }

    /// W6: false refuses the creation (world answers OP_ApproveName 0, like any failed create)
    fn allow_create<'a>(
        &'a self,
        w: &'a mut World,
        client: u64,
        cc: &'a CharCreate_Struct,
    ) -> Fut<'a, bool> {
        Box::pin(async { true })
    }
    /// W7: the new character's profile, after the stock skills, languages, start zone and
    /// starting items and before it is stored
    fn adjust_new_character(&self, w: &World, cc: &CharCreate_Struct, pp: &mut Profile) {}
    /// W8: the character was stored
    fn after_create<'a>(
        &'a self,
        w: &'a mut World,
        client: u64,
        char_id: u32,
        cc: &'a CharCreate_Struct,
    ) -> Fut<'a, ()> {
        Box::pin(async {})
    }
    /// W8: a character was deleted by name (OP_DeleteCharacter, or a failed creation)
    fn after_delete<'a>(&'a self, w: &'a mut World, client: u64, name: &'a str) -> Fut<'a, ()> {
        Box::pin(async {})
    }

    /// W9: the class /who all and /who friends list for a character (`class` = the stock value)
    fn who_class<'a>(&'a self, w: &'a World, cle: &'a Cle, class: u32) -> Fut<'a, u32> {
        Box::pin(async move { class })
    }

    /// W10: Some(true) = this entry never counts toward the per-IP limit, Some(false) = it
    /// does; None = the World:IPExemptionZones rule
    fn ip_exempt(&self, w: &World, cle: &Cle) -> Option<bool> {
        None
    }
    /// W10: the limit test (`count` connections on one IP against `limit`; `exemption` is true
    /// when the limit is a row of ip_exemptions, false for MaxClientsPerIP / AddMaxClientsPerIP)
    fn ip_over_limit(&self, count: i32, limit: i32, exemption: bool) -> bool {
        count > limit
    }
    /// W10: whether entering the world from `zone_id` runs the per-IP check
    fn enter_world_ip_check(&self, zone_id: u32) -> bool {
        true
    }

    /// W11: a fresh login's group rows
    fn fresh_login_group(&self, w: &World, char_id: u32, name: &str) -> FreshLoginGroup {
        FreshLoginGroup {
            delete_rows: true,
            send_leader_hint: false,
        }
    }

    /// W12: a client sent a checksum (OP_World_Client_CRC1/2/3), before the stock handling
    fn client_checksum<'a>(
        &'a self,
        w: &'a mut World,
        account: u32,
        op: EmuOp,
        checksum: u64,
    ) -> Fut<'a, ()> {
        Box::pin(async {})
    }

    /// W15: more (table, character id column) pairs a hard delete clears
    fn extra_character_tables(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }

    /// W13: a character a given name may contain (CheckNameFilter)
    fn name_char_ok(&self, c: u8) -> bool {
        c.is_ascii_alphabetic()
    }

    /// W14: a zone server's packet, before the stock relay; true = handled
    fn zone_message(&self, w: &mut World, zs: u32, op: u16, d: &[u8]) -> bool {
        false
    }
}

/// Upstream behaviour
pub struct Vanilla;
impl WorldHooks for Vanilla {}
