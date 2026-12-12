//! Several `WorldHooks` as one (rules as in `chain_zone`).

use std::sync::Arc;

use eq_db_repos::tables::character_data::CharacterData;
use eq_db_repos::tables::inventory::Inventory;
use eq_rof2::EmuOp;
use rust_world::World;
use rust_world::charcreate::Profile;
use rust_world::charsel::ItemInfo;
use rust_world::cle::Cle;
use rust_world::hooks::{FreshLoginGroup, Fut, Vanilla, WorldHooks};
use rust_world::structs::emu::{CharCreate_Struct, CharacterSelectEntry_Struct};

pub(crate) fn build(mut p: Vec<Arc<dyn WorldHooks>>) -> Arc<dyn WorldHooks> {
    match p.len() {
        0 => Arc::new(Vanilla),
        1 => p.remove(0),
        _ => {
            let tables: Vec<_> = p
                .iter()
                .flat_map(|h| h.extra_character_tables())
                .copied()
                .collect();
            Arc::new(Chain {
                p,
                tables: Box::leak(tables.into_boxed_slice()), // once, at startup
            })
        }
    }
}

struct Chain {
    p: Vec<Arc<dyn WorldHooks>>,
    tables: &'static [(&'static str, &'static str)],
}

impl WorldHooks for Chain {
    /// handled: the first plugin that answers `Some` decides
    fn client_packet<'a>(
        &'a self,
        w: &'a mut World,
        client: u64,
        op: EmuOp,
        d: &'a [u8],
    ) -> Fut<'a, Option<bool>> {
        Box::pin(async move {
            for h in &self.p {
                if let Some(keep) = h.client_packet(w, client, op, d).await {
                    return Some(keep);
                }
            }
            None
        })
    }

    /// notify
    fn client_connected<'a>(&'a self, w: &'a mut World, client: u64) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.client_connected(w, client).await;
            }
        })
    }

    /// notify
    fn client_dropped<'a>(&'a self, w: &'a mut World, client: u64) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.client_dropped(w, client).await;
            }
        })
    }

    /// chain
    fn char_select_characters<'a>(
        &'a self,
        w: &'a mut World,
        client: u64,
        account: u32,
        stock: Vec<CharacterData>,
    ) -> Fut<'a, Vec<CharacterData>> {
        Box::pin(async move {
            let mut list = stock;
            for h in &self.p {
                list = h.char_select_characters(w, client, account, list).await;
            }
            list
        })
    }

    /// notify
    fn char_select_prefetch<'a>(&'a self, w: &'a World, ids: &'a [u32]) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.char_select_prefetch(w, ids).await;
            }
        })
    }

    /// chain
    fn char_select_entry_start(
        &self,
        w: &World,
        ch: &CharacterData,
        e: &mut CharacterSelectEntry_Struct,
    ) {
        for h in &self.p {
            h.char_select_entry_start(w, ch, e);
        }
    }

    /// chain
    fn char_select_entry_end(
        &self,
        w: &World,
        ch: &CharacterData,
        inventory: &[&Inventory],
        items: &[ItemInfo],
        e: &mut CharacterSelectEntry_Struct,
    ) {
        for h in &self.p {
            h.char_select_entry_end(w, ch, inventory, items, e);
        }
    }

    /// combine: every plugin's packets, in order
    fn before_char_info<'a>(
        &'a self,
        w: &'a mut World,
        client: u64,
    ) -> Fut<'a, Vec<(EmuOp, Vec<u8>)>> {
        Box::pin(async move {
            let mut out = vec![];
            for h in &self.p {
                out.extend(h.before_char_info(w, client).await);
            }
            out
        })
    }

    /// first (the first refusal)
    fn allow_create<'a>(
        &'a self,
        w: &'a mut World,
        client: u64,
        cc: &'a CharCreate_Struct,
    ) -> Fut<'a, bool> {
        Box::pin(async move {
            for h in &self.p {
                if !h.allow_create(w, client, cc).await {
                    return false;
                }
            }
            true
        })
    }

    /// chain
    fn adjust_new_character(&self, w: &World, cc: &CharCreate_Struct, pp: &mut Profile) {
        for h in &self.p {
            h.adjust_new_character(w, cc, pp);
        }
    }

    /// notify
    fn after_create<'a>(
        &'a self,
        w: &'a mut World,
        client: u64,
        char_id: u32,
        cc: &'a CharCreate_Struct,
    ) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.after_create(w, client, char_id, cc).await;
            }
        })
    }

    /// notify
    fn after_delete<'a>(&'a self, w: &'a mut World, client: u64, name: &'a str) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.after_delete(w, client, name).await;
            }
        })
    }

    /// chain
    fn who_class<'a>(&'a self, w: &'a World, cle: &'a Cle, class: u32) -> Fut<'a, u32> {
        Box::pin(async move {
            let mut c = class;
            for h in &self.p {
                c = h.who_class(w, cle, c).await;
            }
            c
        })
    }

    /// first
    fn ip_exempt(&self, w: &World, cle: &Cle) -> Option<bool> {
        self.p.iter().find_map(|h| h.ip_exempt(w, cle))
    }

    /// first: the first answer that differs from `count > limit`
    fn ip_over_limit(&self, count: i32, limit: i32, exemption: bool) -> bool {
        crate::first_not(
            count > limit,
            self.p
                .iter()
                .map(|h| h.ip_over_limit(count, limit, exemption)),
        )
    }

    /// first (false wins)
    fn enter_world_ip_check(&self, zone_id: u32) -> bool {
        self.p.iter().all(|h| h.enter_world_ip_check(zone_id))
    }

    /// combine: `delete_rows` is false when any plugin says so, `send_leader_hint` true when any does
    fn fresh_login_group(&self, w: &World, char_id: u32, name: &str) -> FreshLoginGroup {
        let mut g = FreshLoginGroup {
            delete_rows: true,
            send_leader_hint: false,
        };
        for h in &self.p {
            let o = h.fresh_login_group(w, char_id, name);
            g.delete_rows &= o.delete_rows;
            g.send_leader_hint |= o.send_leader_hint;
        }
        g
    }

    /// notify
    fn client_checksum<'a>(
        &'a self,
        w: &'a mut World,
        account: u32,
        op: EmuOp,
        checksum: u64,
    ) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.client_checksum(w, account, op, checksum).await;
            }
        })
    }

    /// combine
    fn extra_character_tables(&self) -> &'static [(&'static str, &'static str)] {
        self.tables
    }

    /// first: the first answer that differs from the stock `is_ascii_alphabetic`
    fn name_char_ok(&self, c: u8) -> bool {
        crate::first_not(
            c.is_ascii_alphabetic(),
            self.p.iter().map(|h| h.name_char_ok(c)),
        )
    }

    /// handled
    fn zone_message(&self, w: &mut World, zs: u32, op: u16, d: &[u8]) -> bool {
        self.p.iter().any(|h| h.zone_message(w, zs, op, d))
    }
}
