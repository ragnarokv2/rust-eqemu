//! The guild bank: upstream `Handle_OP_GuildBank` (client_packet.cpp), `GuildBankManager` (zone/guild_mgr.cpp),
//! `Client::GuildBankAck` / `GuildBankDepositAck`. It only exists in the guild hall zone. The wire layouts are
//! the emu ones (eq-rof2 translates the RoF2 action numbers); the window list (`OP_GuildBankItemList`) is RoF2.
//!
//! Kept C++: the bank is read once per guild and held in memory; deposits go to the deposit area (banker only),
//! "promote" moves them to the main area; the deposit rules (no-drop, attuned, non-empty bags, temporary, a lore
//! item the bank has); the lore check and the empty-hands rule on a withdraw; one `guild_bank` row per slot.
//! Fixed vs C++ (listed in PORTING_STATUS.md): every action needs the guild rank permission the RoF2 window
//! uses (the C++ `IsGuildBanker` is true for every RoF2 client through an operator precedence slip), a withdraw
//! honours the item's own permission, slots and areas are bounds checked (the C++ `operator[]` on a map creates
//! rows), a split must leave both halves positive, a merge persists the merged row, and the database is written
//! before memory and the client change (a failed write refuses the action; an item leaves its source first).
use crate::transfer_check::Transfer;
use std::collections::HashMap;

use eq_db_repos::tables::guild_bank::GuildBank;
use eq_db_repos::tables::inventory::Inventory;
use eq_rof2::ops::*;

use crate::Server;
use crate::guilds::*;
use crate::inventory::{chat_color, check_lore_conflict, packet_type};
use crate::inventory_db::cursor_rows;
use crate::inventory_profile::{invbag, invslot};
use crate::item_data::ItemDataExt;
use crate::item_instance::ItemInstance;
use crate::log;

pub const GUILDHALL: u32 = 345;
const DEPOSIT_SIZE: usize = 40;
const MAIN_SIZE: usize = 200;
const AREA_DEPOSIT: u8 = 0;
const AREA_MAIN: u8 = 1;

const ACT_PROMOTE: u32 = 3;
const ACT_VIEW: u32 = 4;
const ACT_DEPOSIT: u32 = 5;
const ACT_PERMISSIONS: u32 = 6;
const ACT_WITHDRAW: u32 = 7;
const ACT_SPLIT: u32 = 8;
const ACT_MERGE: u32 = 9;
const ACT_UPDATE: u32 = 1;
const ACT_ACK: u32 = 10;

const PERM_BANKER_ONLY: u8 = 0;
const PERM_SINGLE_MEMBER: u8 = 1;
const PERM_PUBLIC_IF_USABLE: u8 = 2;
const PERM_PUBLIC: u8 = 3;

const GUILD_BANK_CANNOT_DEPOSIT: u32 = 6097;
const GUILD_BANK_FULL: u32 = 6098;
const GUILD_BANK_TRANSFERRED: u32 = 6100;
const GUILD_BANK_EMPTY_HANDS: u32 = 6108;
const DUP_LORE: u32 = 290;
const LIGHT_GRAY: u32 = 7;

/// One guild's bank: fixed slot vectors, a row with `item_id` 0 is a free slot.
#[derive(Clone, Debug)]
pub struct Bank {
    pub deposit: Vec<GuildBank>,
    pub main: Vec<GuildBank>,
}

impl Bank {
    fn empty() -> Self {
        Self {
            deposit: vec![GuildBank::default(); DEPOSIT_SIZE],
            main: vec![GuildBank::default(); MAIN_SIZE],
        }
    }

    /// Loaded rows fill the slots of their area in database order (the C++ renumbers them the same way); rows
    /// past the window's size stay in the database, unseen.
    pub fn from_rows(rows: Vec<GuildBank>) -> Self {
        let mut b = Self::empty();
        let (mut d, mut m) = (0, 0);
        for mut r in rows {
            let (v, n) = if r.area == AREA_MAIN {
                (&mut b.main, &mut m)
            } else {
                (&mut b.deposit, &mut d)
            };
            if *n < v.len() {
                r.slot = *n as u32;
                v[*n] = r;
            }
            *n += 1;
        }
        b
    }

    fn area(&self, a: u8) -> &Vec<GuildBank> {
        if a == AREA_MAIN {
            &self.main
        } else {
            &self.deposit
        }
    }

    fn area_mut(&mut self, a: u8) -> &mut Vec<GuildBank> {
        if a == AREA_MAIN {
            &mut self.main
        } else {
            &mut self.deposit
        }
    }

    pub fn next_free(&self, a: u8) -> Option<usize> {
        self.area(a).iter().position(|r| r.item_id == 0)
    }

    pub fn has_item(&self, item_id: u32) -> bool {
        self.deposit
            .iter()
            .chain(&self.main)
            .any(|r| r.item_id == item_id)
    }

    /// The row of a slot that holds an item (bounds checked).
    fn row(&self, a: u8, slot: usize) -> Option<&GuildBank> {
        if a > AREA_MAIN {
            return None;
        }
        self.area(a).get(slot).filter(|r| r.item_id != 0)
    }
}

fn put_str(b: &mut [u8], off: usize, s: &[u8]) {
    let n = s.len().min(63);
    b[off..off + n].copy_from_slice(&s[..n]);
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

/// Cereal-less strings of the list packet: bytes and a NUL.
fn wstr(o: &mut Vec<u8>, s: &[u8]) {
    o.extend_from_slice(s);
    o.push(0);
}

impl Server {
    fn bank_ack(&mut self, id: u16) {
        if let Some(c) = self.cl(id) {
            let mut p = Vec::with_capacity(8);
            p.extend(ACT_ACK.to_le_bytes());
            p.extend(0u32.to_le_bytes());
            c.queue(OP_GuildBank, p);
        }
    }

    fn bank_deposit_ack(&mut self, id: u16, fail: bool, action: u32) {
        if let Some(c) = self.cl(id) {
            let mut p = Vec::with_capacity(12);
            p.extend(action.to_le_bytes());
            p.extend(0u32.to_le_bytes());
            p.extend(u32::from(fail).to_le_bytes());
            c.queue(OP_GuildBank, p);
        }
    }

    async fn bank_load(&mut self, gid: u32) {
        if self.guilds.banks.contains_key(&gid) {
            return;
        }
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<GuildBank>()
                .get_where(
                    &mut c,
                    &format!("`guild_id` = '{gid}' ORDER BY `area`, `slot`, `id`"),
                )
                .await
        }
        .await;
        // a failed read is not an empty bank: nothing is cached, the next use reads again
        let rows = match r {
            Ok(rows) => rows,
            Err(e) => {
                crate::db::note_err(&e);
                log!(Error, "MySQL query failed (guild bank [{gid}]): {e}");
                return;
            }
        };
        // The window shows the rows of an area compacted in order; the table keeps their old slot numbers, and a
        // new row would then be offered a slot the table already uses. Write the compacted numbers back (a row
        // only ever moves down, so no row lands on another's slot).
        let t = self.db.t("guild_bank");
        let mut fixes = vec![];
        let (mut nd, mut nm) = (0u32, 0u32);
        for r in &rows {
            let (n, cap) = if r.area == AREA_MAIN {
                (&mut nm, MAIN_SIZE)
            } else {
                (&mut nd, DEPOSIT_SIZE)
            };
            if (*n as usize) < cap && *n < r.slot {
                fixes.push(Step::Sql(
                    format!(
                        "UPDATE {t} SET `slot` = {n} WHERE `id` = {} AND `guild_id` = {gid}",
                        r.id
                    ),
                    0,
                ));
            }
            *n += 1;
        }
        if !fixes.is_empty() {
            let _ = self.bank_txn(gid, fixes).await;
        }
        let mut ids: Vec<u32> = rows.iter().map(|r| r.item_id).collect();
        for r in &rows {
            ids.extend([
                r.augment_one_id,
                r.augment_two_id,
                r.augment_three_id,
                r.augment_four_id,
                r.augment_five_id,
                r.augment_six_id,
            ]);
        }
        ids.retain(|&i| i != 0);
        // without an augment's item a withdrawal hands out the item bare and deletes the row
        if crate::db::unread(self.load_items(ids)).await.1 {
            return;
        }
        self.guilds.banks.insert(gid, Bank::from_rows(rows));
    }

    /// The bank's instance of a row (`database.CreateItem` + the charges rule of `GetItem`): None when the item
    /// is unknown. A stack is cut to `quantity`.
    fn bank_instance(&mut self, r: &GuildBank, quantity: u32) -> Option<ItemInstance> {
        let item = self.get_item(r.item_id)?;
        let augs = [
            r.augment_one_id,
            r.augment_two_id,
            r.augment_three_id,
            r.augment_four_id,
            r.augment_five_id,
            r.augment_six_id,
        ];
        let aug_items: Vec<_> = augs.iter().map(|&a| self.get_item(a)).collect();
        let have = r.quantity.max(0) as u32;
        let charges = if item.Stackable != 0 {
            quantity.min(have)
        } else {
            have
        };
        let serials = &mut self.items.serials;
        let mut inst =
            ItemInstance::create_base(item, charges.min(i16::MAX as u32) as i16, serials);
        for (i, a) in aug_items.into_iter().enumerate() {
            if let Some(a) = a {
                inst.put_augment(i as u8, ItemInstance::create_base(a, 0, serials));
            }
        }
        Some(inst)
    }

    /// GuildBankManager::SendGuildBank (RoF2: the bulk list).
    pub async fn send_guild_bank(&mut self, id: u16) {
        let Some((gid, race, class, in_guild)) = self.cl(id).map(|c| {
            (
                c.guild_id,
                c.pp.race as u16,
                c.class_ as u16,
                c.is_in_a_guild(),
            )
        }) else {
            return;
        };
        if !in_guild {
            return;
        }
        self.bank_load(gid).await;
        let Some(bank) = self.guilds.banks.get(&gid).cloned() else {
            return;
        };
        let mut o = Vec::new();
        for r in bank.deposit.iter().chain(bank.main.iter()) {
            let Some(item) = (r.item_id != 0).then(|| self.get_item(r.item_id)).flatten() else {
                o.push(0);
                continue;
            };
            o.push(1);
            o.extend(u32::from(r.permissions).to_le_bytes());
            wstr(&mut o, &eq_db_repos::latin1_encode(&r.who_for));
            wstr(&mut o, &eq_db_repos::latin1_encode(&r.donator));
            o.extend(item.ID.to_le_bytes());
            o.extend(item.Icon.to_le_bytes());
            if item.Stackable != 0 {
                o.extend((r.quantity.max(0) as u32).to_le_bytes());
                o.push(1);
            } else {
                o.extend(1u32.to_le_bytes());
                o.push(0);
            }
            o.push(u8::from(item.is_equipable(race, class)));
            wstr(&mut o, &eq_db_repos::latin1_encode(&item.name()));
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_GuildBankItemList, o);
        }
    }

    /// GuildBankManager::SendGuildBankItemUpdate: to every client of the guild in this zone.
    fn bank_item_update(&mut self, gid: u32, area: u8, slot: usize, display: bool, viewer: u16) {
        let Some(r) = self
            .guilds
            .banks
            .get(&gid)
            .and_then(|b| b.area(area).get(slot).cloned())
        else {
            return;
        };
        let item = self.get_item(r.item_id);
        let (race, class) = self
            .cl(viewer)
            .map_or((0, 0), |c| (c.race, c.class_ as u16));
        let mut p = vec![0u8; 228];
        p[0..4].copy_from_slice(&ACT_UPDATE.to_le_bytes());
        p[8..10].copy_from_slice(&(r.slot as u16).to_le_bytes());
        p[10..12].copy_from_slice(&u16::from(r.area).to_le_bytes());
        p[12..16].copy_from_slice(&u32::from(display).to_le_bytes());
        p[16..20].copy_from_slice(&r.item_id.to_le_bytes());
        let mut quantity = r.quantity.max(0) as u32;
        if let Some(i) = &item {
            p[20..24].copy_from_slice(&i.Icon.to_le_bytes());
            if i.MaxCharges != 0 {
                quantity = 1;
            }
            p[32] = u8::from(i.Stackable != 0);
            p[33] = u8::from(i.is_equipable(race, class));
            put_str(&mut p, 34, &eq_db_repos::latin1_encode(&i.name()));
        }
        p[24..28].copy_from_slice(&quantity.to_le_bytes());
        p[28..32].copy_from_slice(&u32::from(r.permissions).to_le_bytes());
        put_str(&mut p, 98, &eq_db_repos::latin1_encode(&r.donator));
        put_str(&mut p, 162, &eq_db_repos::latin1_encode(&r.who_for));
        for c in self.entity.clients.values_mut() {
            if c.guild_id == gid {
                c.queue(OP_GuildBank, p.clone());
            }
        }
    }

    /// Leader or the member's banker flag (the real banker status).
    async fn bank_is_banker(&mut self, id: u16) -> bool {
        let Some((gid, cid)) = self.cl(id).map(|c| (c.guild_id, c.character_id)) else {
            return false;
        };
        if self.guilds.get_guild(gid).is_some_and(|g| g.leader == cid) {
            return true;
        }
        self.char_info(cid).await.is_some_and(|g| g.banker)
    }

    /// Client::Handle_OP_GuildBank (emu layout: the action first).
    pub async fn handle_guild_bank(&mut self, id: u16, d: &[u8]) {
        let in_hall = self.zone.as_ref().is_some_and(|z| z.zone_id == GUILDHALL);
        // `GuildBanks` is only created in the guild hall
        if !in_hall {
            return self.bank_ack(id);
        }
        let Some(action) = u32_at(d, 0) else {
            log!(
                Error,
                "Wrong size: OP_GuildBank, size=[{}], expected [4]",
                d.len()
            );
            return self.bank_ack(id);
        };
        let Some((gid, rank, me, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.guildrank, c.name.clone(), c.is_in_a_guild()))
        else {
            return;
        };
        let say = |s: &mut Self, t: u32, m: &str| {
            if let Some(c) = s.cl(id) {
                c.message(t, m);
            }
        };
        if !in_guild {
            say(
                self,
                chat_color::RED,
                "You must be in a Guild to use the Guild Bank.",
            );
            if action == ACT_DEPOSIT {
                self.bank_deposit_ack(id, true, action);
            } else {
                self.bank_ack(id);
            }
            return;
        }
        if self
            .transfer_blocked(id, Transfer::GuildBank, None, true)
            .await
        {
            if action == ACT_DEPOSIT {
                self.bank_deposit_ack(id, true, action);
            } else {
                self.bank_ack(id);
            }
            return;
        }
        self.bank_load(gid).await;
        if !self.guilds.banks.contains_key(&gid) {
            say(
                self,
                chat_color::RED,
                "The guild bank could not be read. Please try again.",
            );
            if action == ACT_DEPOSIT {
                self.bank_deposit_ack(id, true, action);
            } else {
                self.bank_ack(id);
            }
            return;
        }
        let perm = |s: &Self, a: u32| s.guilds.check_permission(gid, rank, a);
        match action {
            ACT_PROMOTE => {
                let ok = perm(self, GUILD_ACTION_BANK_PROMOTE_ITEMS);
                if !ok {
                    say(
                        self,
                        chat_color::RED,
                        "You do not have permission to promote.",
                    );
                } else if self.bank_full(gid, AREA_MAIN) {
                    self.msg_str(id, chat_color::RED, GUILD_BANK_FULL);
                } else if let Some(slot) = u32_at(d, 8) {
                    match self.bank_promote(id, gid, slot as usize).await {
                        Some(name) => {
                            self.msg_str_args(id, LIGHT_GRAY, GUILD_BANK_TRANSFERRED, &name)
                        }
                        None => say(
                            self,
                            chat_color::RED,
                            "Unexpected error while moving item into Guild Bank.",
                        ),
                    }
                }
                self.bank_ack(id);
            }
            ACT_VIEW => {
                if !perm(self, GUILD_ACTION_BANK_VIEW_ITEMS) {
                    return;
                }
                let (Some(slot), Some(area)) = (u16_at(d, 8), u16_at(d, 10)) else {
                    return;
                };
                let row = self.guilds.banks.get(&gid).and_then(|b| {
                    b.row(area as u8, slot as usize)
                        .filter(|_| area <= 1)
                        .cloned()
                });
                let Some(row) = row else { return };
                if let Some(inst) = self.bank_instance(&row, 1) {
                    self.send_item_packet(id, 0, &inst, packet_type::VIEW_LINK);
                }
            }
            ACT_DEPOSIT => self.bank_deposit(id, gid, rank, &me).await,
            ACT_PERMISSIONS => {
                if perm(self, GUILD_ACTION_BANK_CHANGE_ITEM_PERMISSIONS)
                    && let (Some(slot), Some(p)) = (u16_at(d, 8), u32_at(d, 16))
                {
                    let name = d
                        .get(20..84)
                        .map(|b| &b[..b.iter().position(|&x| x == 0).unwrap_or(b.len())])
                        .unwrap_or(&[]);
                    let who = if p == u32::from(PERM_SINGLE_MEMBER) {
                        eq_db_repos::latin1_decode(name)
                    } else {
                        String::new()
                    };
                    self.bank_set_permissions(id, gid, slot as usize, p, who)
                        .await;
                }
                self.bank_ack(id);
            }
            ACT_WITHDRAW => {
                self.bank_withdraw(id, gid, rank, &me, d).await;
                self.bank_ack(id);
            }
            ACT_SPLIT => {
                if !perm(self, GUILD_ACTION_BANK_PROMOTE_ITEMS) {
                } else if self.bank_full(gid, AREA_MAIN) {
                    self.msg_str(id, chat_color::RED, GUILD_BANK_FULL);
                } else if let (Some(slot), Some(q)) = (u16_at(d, 8), u32_at(d, 16)) {
                    self.bank_split(id, gid, slot as usize, q).await;
                }
                self.bank_ack(id);
            }
            ACT_MERGE => {
                if perm(self, GUILD_ACTION_BANK_PROMOTE_ITEMS)
                    && let Some(slot) = u16_at(d, 8)
                {
                    self.bank_merge(id, gid, slot as usize).await;
                }
                self.bank_ack(id);
            }
            _ => {
                say(self, chat_color::RED, "Unexpected GuildBank action.");
                log!(
                    Error,
                    "Received unexpected guild bank action code [{action}] from [{}]",
                    String::from_utf8_lossy(&me)
                );
            }
        }
    }

    fn msg_str(&mut self, id: u16, t: u32, s: u32) {
        if let Some(c) = self.cl(id) {
            c.message_string(t, s);
        }
    }

    fn msg_str_args(&mut self, id: u16, t: u32, s: u32, a: &str) {
        if let Some(c) = self.cl(id) {
            c.message_string_args(t, s, &[&eq_db_repos::latin1_encode(a)]);
        }
    }

    fn bank_full(&self, gid: u32, area: u8) -> bool {
        self.guilds
            .banks
            .get(&gid)
            .is_none_or(|b| b.next_free(area).is_none())
    }

    /// Run the steps as one transaction after taking a lock on the guild's bank rows (`FOR UPDATE`), so two
    /// zones writing the same bank take turns. A step that changes fewer rows than it must (the row is not
    /// what this zone cached) rolls everything back: `Stale`. `Done` carries the last insert id of the run;
    /// `Failed` is a database error that changed nothing (the zone's copy is still right). A lost reply to
    /// COMMIT does not say which: the cursor rows are read back, and `Unknown` is when that fails too.
    async fn bank_txn(&self, gid: u32, steps: Vec<Step>) -> Txn {
        use mysql_async::prelude::Queryable;
        let db = self.db.clone();
        let bank = db.t("guild_bank");
        let inv = db.t("inventory");
        // the insert id, once COMMIT has been sent
        let mut committing = None;
        let r = async {
            let mut c = db.conn().await?;
            let mut tx = c.start_transaction(mysql_async::TxOpts::default()).await?;
            tx.query_drop(format!(
                "SELECT `id` FROM {bank} WHERE `guild_id` = {gid} FOR UPDATE"
            ))
            .await?;
            for step in &steps {
                match step {
                    Step::Sql(sql, min) => {
                        tx.query_drop(sql).await?;
                        let n: Option<i64> = tx.query_first("SELECT ROW_COUNT()").await?;
                        if n.unwrap_or(0) < *min {
                            // dropping the transaction rolls it back
                            return Ok::<Option<u64>, mysql_async::Error>(None);
                        }
                    }
                    Step::Cursor(cid, rows) => {
                        tx.query_drop(format!(
                            "DELETE FROM {inv} WHERE `character_id` = {cid} AND (`slot_id` = {} OR `slot_id` BETWEEN {} AND {})",
                            invslot::slotCursor,
                            invbag::CURSOR_BAG_BEGIN,
                            invbag::CURSOR_BAG_END
                        ))
                        .await?;
                        for e in rows {
                            db.repo::<Inventory>().replace_one(&mut tx, e).await?;
                        }
                    }
                }
            }
            let id: Option<u64> = tx.query_first("SELECT LAST_INSERT_ID()").await?;
            let id = id.unwrap_or(0);
            committing = Some(id);
            tx.commit().await?;
            Ok(Some(id))
        }
        .await;
        match r {
            Ok(Some(id)) => Txn::Done(id),
            Ok(None) => Txn::Stale,
            Err(e) => {
                log!(Error, "Guild bank transaction failed: {e}");
                let cursor = steps.iter().find_map(|s| match s {
                    Step::Cursor(cid, rows) => Some((*cid, rows)),
                    Step::Sql(..) => None,
                });
                // without a cursor step only the bank changes: its row guards catch a stale copy
                let (Some(id), Some((cid, rows))) = (committing, cursor) else {
                    return Txn::Failed;
                };
                match cursor_written(&db, gid, cid, rows).await {
                    Ok(true) => Txn::Done(id),
                    Ok(false) => Txn::Failed,
                    Err(e) => {
                        log!(Error, "Guild bank transaction: outcome unknown: {e}");
                        Txn::Unknown
                    }
                }
            }
        }
    }

    /// A transaction that did not commit: a stale copy is dropped and replaced, a database error changes nothing.
    async fn bank_refused(&mut self, id: u16, gid: u32, t: &Txn) {
        if matches!(t, Txn::Unknown) {
            // nothing more is written from this client's memory: it reloads what the database holds
            self.guilds.banks.remove(&gid);
            if let Some(c) = self.cl(id) {
                c.items.loaded = false;
                c.kick("Guild bank save not confirmed");
            }
        }
        if matches!(t, Txn::Stale) {
            self.bank_stale(id, gid).await;
        }
    }

    /// This zone's copy of the bank is out of date (another zone changed the rows): drop it, tell the player
    /// and send the real list.
    async fn bank_stale(&mut self, id: u16, gid: u32) {
        log!(
            Warning,
            "Guild bank [{gid}] changed under a stale copy; reloading"
        );
        self.guilds.banks.remove(&gid);
        if let Some(c) = self.cl(id) {
            c.message(
                chat_color::RED,
                "The guild bank has changed. Please try again.",
            );
        }
        self.send_guild_bank(id).await;
    }

    /// GuildBankManager::Promote: the item name on success.
    async fn bank_promote(&mut self, id: u16, gid: u32, slot: usize) -> Option<String> {
        let bank = self.guilds.banks.get(&gid)?;
        let from = bank.row(AREA_DEPOSIT, slot)?.clone();
        let to = bank.next_free(AREA_MAIN)?;
        let mut new = from.clone();
        new.area = AREA_MAIN;
        new.slot = to as u32;
        let t = self.db.t("guild_bank");
        // the row must still be the one this zone saw, and the target slot free in the database too
        let sql = format!(
            "UPDATE {t} SET `area` = {AREA_MAIN}, `slot` = {to} WHERE {} AND `area` = {AREA_DEPOSIT} \
             AND NOT EXISTS (SELECT 1 FROM (SELECT `id` FROM {t} WHERE `guild_id` = {gid} AND `area` = {AREA_MAIN} AND `slot` = {to}) taken)",
            row_guard(&from)
        );
        let t = self.bank_txn(gid, vec![Step::Sql(sql, 1)]).await;
        if !matches!(t, Txn::Done(_)) {
            self.bank_refused(id, gid, &t).await;
            return None;
        }
        let name = self.get_item(new.item_id).map(|i| i.name());
        self.bank_item_update(gid, AREA_DEPOSIT, slot, false, id);
        let b = self.guilds.banks.get_mut(&gid)?;
        b.deposit[slot] = GuildBank::default();
        b.main[to] = new;
        self.bank_item_update(gid, AREA_MAIN, to, true, id);
        if let Some(r) = self.guilds.banks.get(&gid).map(|b| b.main[to].clone()) {
            self.pe_guild_bank(
                id,
                crate::player_events::kind::GUILD_BANK_MOVE_TO_BANK_AREA,
                &r,
                r.quantity as u32,
            );
        }
        Some(name.unwrap_or_default())
    }

    /// The cursor item into the deposit area. The bank row and the removal of the saved cursor row are one
    /// transaction; the client is told only after it commits.
    async fn bank_deposit(&mut self, id: u16, gid: u32, rank: u8, me: &[u8]) {
        let nack = |s: &mut Self| s.bank_deposit_ack(id, true, ACT_DEPOSIT);
        if !self
            .guilds
            .check_permission(gid, rank, GUILD_ACTION_BANK_DEPOSIT_ITEMS)
        {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "You do not have permission to deposit.");
            }
            return nack(self);
        }
        let Some(inst) = self
            .cl(id)
            .and_then(|c| c.items.inv.get(invslot::slotCursor).cloned())
        else {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "No Item on the cursor.");
            }
            return nack(self);
        };
        let resend = |s: &mut Self, inst: &ItemInstance| {
            s.send_item_packet(id, invslot::slotCursor, inst, packet_type::LIMBO)
        };
        if self.bank_full(gid, AREA_DEPOSIT) {
            self.msg_str(id, chat_color::RED, GUILD_BANK_FULL);
            nack(self);
            return resend(self, &inst);
        }
        let it = &inst.item;
        let lore_dup = it.LoreFlag != 0
            && self
                .guilds
                .banks
                .get(&gid)
                .is_some_and(|b| b.has_item(it.ID));
        if it.NoDrop == 0
            || inst.attuned
            || inst.is_none_empty_container()
            // the row holds the id, quantity and augments only; the C++ loses the rest
            || inst.has_unrecorded()
            || it.NoRent == 0
            || lore_dup
        {
            self.msg_str(id, chat_color::RED, GUILD_BANK_CANNOT_DEPOSIT);
            nack(self);
            return resend(self, &inst);
        }
        let quantity = if inst.charges > 0 || it.Stackable != 0 || it.MaxCharges > 0 {
            i32::from(inst.charges)
        } else {
            1
        };
        let a = inst.augment_ids();
        let Some(slot) = self
            .guilds
            .banks
            .get(&gid)
            .and_then(|b| b.next_free(AREA_DEPOSIT))
        else {
            return nack(self);
        };
        let mut row = GuildBank {
            guild_id: gid,
            area: AREA_DEPOSIT,
            slot: slot as u32,
            item_id: it.ID,
            augment_one_id: a[0],
            augment_two_id: a[1],
            augment_three_id: a[2],
            augment_four_id: a[3],
            augment_five_id: a[4],
            augment_six_id: a[5],
            quantity,
            donator: eq_db_repos::latin1_decode(me),
            permissions: PERM_BANKER_ONLY,
            ..GuildBank::default()
        };
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        // what the character's queued saves hold must be in the tables before the cursor row is deleted
        if self.writer.flush_at(cid, "guild_bank").await.is_err() {
            self.refused_for_outage(id);
            nack(self);
            return resend(self, &inst);
        }
        // the cursor as it is once the front item has gone: persisted whole, in the bank's transaction
        let rest = {
            let mut q = self
                .cl(id)
                .map(|c| c.items.inv.cursor.clone())
                .unwrap_or_default();
            q.pop_front();
            q
        };
        let steps = vec![
            Step::Sql(insert_sql(&self.db.t("guild_bank"), &row), 1),
            Step::Cursor(cid, cursor_rows(cid, &rest)),
        ];
        let t = self.bank_txn(gid, steps).await;
        let Txn::Done(new_id) = t else {
            // a taken slot (another zone deposited there) or a failed write: nothing changed
            self.bank_refused(id, gid, &t).await;
            nack(self);
            return resend(self, &inst);
        };
        row.id = new_id as u32;
        if let Some(b) = self.guilds.banks.get_mut(&gid) {
            b.deposit[slot] = row;
        }
        self.bank_deposit_ack(id, false, ACT_DEPOSIT);
        if let Some(r) = self.guilds.banks.get(&gid).map(|b| b.deposit[slot].clone()) {
            self.pe_guild_bank(
                id,
                crate::player_events::kind::GUILD_BANK_DEPOSIT,
                &r,
                r.quantity as u32,
            );
        }
        // memory only: the transaction has saved the cursor
        self.delete_item_in_inventory(id, invslot::slotCursor, 0, false, false)
            .await;
        self.bank_item_update(gid, AREA_DEPOSIT, slot, true, id);
    }

    async fn bank_set_permissions(
        &mut self,
        id: u16,
        gid: u32,
        slot: usize,
        perms: u32,
        who: String,
    ) {
        if perms > u32::from(PERM_PUBLIC) {
            return;
        }
        let Some(mut row) = self
            .guilds
            .banks
            .get(&gid)
            .and_then(|b| b.row(AREA_MAIN, slot).cloned())
        else {
            return;
        };
        // only the permission columns change, on the row (and item) this zone saw, with the policy it saw
        let sql = format!(
            "UPDATE {} SET `permissions` = {perms}, `who_for` = '{}' WHERE `id` = {} AND `guild_id` = {gid} AND `item_id` = {} \
             AND `permissions` = {} AND `who_for` = '{}'",
            self.db.t("guild_bank"),
            eq_db_repos::escape(&who),
            row.id,
            row.item_id,
            row.permissions,
            eq_db_repos::escape(&row.who_for)
        );
        let t = self.bank_txn(gid, vec![Step::Sql(sql, 1)]).await;
        if !matches!(t, Txn::Done(_)) {
            return self.bank_refused(id, gid, &t).await;
        }
        row.permissions = perms as u8;
        row.who_for = who;
        if let Some(b) = self.guilds.banks.get_mut(&gid) {
            b.main[slot] = row;
        }
        self.bank_item_update(gid, AREA_MAIN, slot, true, id);
    }

    /// The withdraw: the row leaves the bank and the item lands in the saved cursor slot in one transaction
    /// (the row must still be what this zone saw), then the client gets it.
    async fn bank_withdraw(&mut self, id: u16, gid: u32, rank: u8, me: &[u8], d: &[u8]) {
        let empty_hands = self
            .cl(id)
            .is_none_or(|c| c.items.inv.get(invslot::slotCursor).is_none());
        if !empty_hands {
            return self.msg_str(id, chat_color::RED, GUILD_BANK_EMPTY_HANDS);
        }
        let (Some(slot), Some(area), Some(want)) = (u16_at(d, 8), u16_at(d, 10), u32_at(d, 16))
        else {
            return;
        };
        let Some(row) = self.guilds.banks.get(&gid).and_then(|b| {
            b.row(area as u8, slot as usize)
                .filter(|_| area <= 1)
                .cloned()
        }) else {
            return;
        };
        let Some(item) = self.get_item(row.item_id) else {
            return;
        };
        if !self
            .guilds
            .check_permission(gid, rank, GUILD_ACTION_BANK_WITHDRAW_ITEMS)
        {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "You do not have permission to withdraw.");
            }
            return;
        }
        // the item's own permission (the C++ never enforces it)
        let (race, class) = self
            .cl(id)
            .map_or((0, 0), |c| (c.pp.race as u16, c.class_ as u16));
        let allowed = match row.permissions {
            PERM_PUBLIC => true,
            PERM_PUBLIC_IF_USABLE => item.is_equipable(race, class),
            PERM_SINGLE_MEMBER => row.who_for.as_bytes().eq_ignore_ascii_case(me),
            _ => false,
        } || self.bank_is_banker(id).await;
        if !allowed {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::RED,
                    "You do not have permission to withdraw this item.",
                );
            }
            return;
        }
        let have = row.quantity.max(1) as u32;
        // a stack gives what was asked for, anything else the whole row
        let take = if item.Stackable != 0 {
            want.min(have)
        } else {
            have
        };
        if take == 0 {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat_color::RED,
                    &format!("Unable to withdraw 0 quantity of {}", item.name()),
                );
            }
            return;
        }
        let Some(mut inst) = self.bank_instance(&row, take) else {
            return;
        };
        // as push_item_on_cursor would have it
        inst.set_evolve_equipped(false);
        let lore = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| check_lore_conflict(&c.items.inv, &inst.item));
        if lore {
            return self.msg_str(id, chat_color::RED, DUP_LORE);
        }
        let mut left = row.clone();
        let gone = take >= have;
        let t = self.db.t("guild_bank");
        let bank_step = if gone {
            format!("DELETE FROM {t} WHERE {}", row_guard(&row))
        } else {
            left.quantity = (have - take) as i32;
            format!(
                "UPDATE {t} SET `quantity` = {} WHERE {}",
                left.quantity,
                row_guard(&row)
            )
        };
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        // queued saves of the character land first; then the bank change and the cursor row commit together
        if self.writer.flush_at(cid, "guild_bank").await.is_err() {
            self.refused_for_outage(id);
            return;
        }
        let steps = vec![
            Step::Sql(bank_step, 1),
            // empty hands were checked: the cursor will hold this item alone
            Step::Cursor(
                cid,
                cursor_rows(cid, &std::collections::VecDeque::from([inst.clone()])),
            ),
        ];
        let t = self.bank_txn(gid, steps).await;
        if !matches!(t, Txn::Done(_)) {
            // another zone took it (or the write failed): nobody gets a second copy
            return self.bank_refused(id, gid, &t).await;
        }
        if gone {
            self.bank_item_update(gid, row.area, row.slot as usize, false, id);
        }
        if let Some(b) = self.guilds.banks.get_mut(&gid) {
            b.area_mut(row.area)[row.slot as usize] =
                if gone { GuildBank::default() } else { left };
        }
        if !gone {
            self.bank_item_update(gid, row.area, row.slot as usize, true, id);
        }
        // memory and the client only: the transaction has saved the cursor
        if let Some(c) = self.cl(id) {
            c.items.inv.push_cursor(inst.clone());
        }
        self.send_item_packet(id, invslot::slotCursor, &inst, packet_type::LIMBO);
        self.pe_guild_bank(
            id,
            crate::player_events::kind::GUILD_BANK_WITHDRAWAL,
            &row,
            take,
        );
    }

    /// GuildBankManager::SplitStack: a stack of the main area into a free slot; both halves stay positive.
    async fn bank_split(&mut self, id: u16, gid: u32, slot: usize, quantity: u32) {
        let Some(bank) = self.guilds.banks.get(&gid) else {
            return;
        };
        let Some(src) = bank.row(AREA_MAIN, slot).cloned() else {
            return;
        };
        let Some(to) = bank.next_free(AREA_MAIN) else {
            return;
        };
        let stackable = self.get_item(src.item_id).is_some_and(|i| i.Stackable != 0);
        let have = src.quantity.max(0) as u32;
        if !stackable || quantity == 0 || quantity >= have {
            return;
        }
        let mut old = src.clone();
        old.quantity = (have - quantity) as i32;
        let mut new = src.clone();
        new.id = 0;
        new.slot = to as u32;
        new.quantity = quantity as i32;
        let t = self.db.t("guild_bank");
        let steps = vec![
            Step::Sql(
                format!(
                    "UPDATE {t} SET `quantity` = {} WHERE {}",
                    old.quantity,
                    row_guard(&src)
                ),
                1,
            ),
            Step::Sql(insert_sql(&t, &new), 1),
        ];
        let t = self.bank_txn(gid, steps).await;
        let Txn::Done(nid) = t else {
            return self.bank_refused(id, gid, &t).await;
        };
        new.id = nid as u32;
        if let Some(b) = self.guilds.banks.get_mut(&gid) {
            b.main[slot] = old;
            b.main[to] = new;
        }
        self.bank_item_update(gid, AREA_MAIN, slot, true, id);
        self.bank_item_update(gid, AREA_MAIN, to, true, id);
    }

    /// GuildBankManager::MergeStacks: the other stacks of the same item pour into this one, smallest first. Only
    /// rows with the same permission, named member and augments merge (a restricted stack never joins a public
    /// one).
    async fn bank_merge(&mut self, id: u16, gid: u32, slot: usize) {
        let Some(bank) = self.guilds.banks.get(&gid) else {
            return;
        };
        let Some(target_item) = bank.row(AREA_MAIN, slot).map(|r| r.item_id) else {
            return;
        };
        let Some(item) = self.get_item(target_item) else {
            return;
        };
        if item.Stackable == 0 {
            return;
        }
        let Some((target, merged, plan)) = merge_plan(&bank.main, slot, i64::from(item.StackSize))
        else {
            return;
        };
        let t = self.db.t("guild_bank");
        let mut steps = vec![];
        // the sources shrink first: a failure in between loses, it never duplicates (and it is one
        // transaction anyway)
        for (_, row, q) in &plan {
            steps.push(Step::Sql(
                if *q == 0 {
                    format!("DELETE FROM {t} WHERE {}", row_guard(row))
                } else {
                    format!("UPDATE {t} SET `quantity` = {q} WHERE {}", row_guard(row))
                },
                1,
            ));
        }
        steps.push(Step::Sql(
            format!(
                "UPDATE {t} SET `quantity` = {} WHERE {}",
                merged.quantity,
                row_guard(&target)
            ),
            1,
        ));
        let t = self.bank_txn(gid, steps).await;
        if !matches!(t, Txn::Done(_)) {
            return self.bank_refused(id, gid, &t).await;
        }
        let mut touched = vec![slot];
        if let Some(b) = self.guilds.banks.get_mut(&gid) {
            b.main[slot] = merged;
            for (i, mut row, q) in plan {
                touched.push(i);
                row.quantity = q;
                b.main[i] = if q == 0 { GuildBank::default() } else { row };
            }
        }
        for s in touched {
            let shown = self
                .guilds
                .banks
                .get(&gid)
                .is_some_and(|b| b.main[s].item_id != 0);
            self.bank_item_update(gid, AREA_MAIN, s, shown, id);
        }
    }
}

/// How a bank transaction ended.
enum Txn {
    Done(u64),
    Stale,
    Failed,
    Unknown,
}

/// Are the character's cursor rows the ones `rows` wrote? Taking the bank's lock first waits until the
/// transaction in doubt has ended, one way or the other.
async fn cursor_written(
    db: &crate::db::Db,
    gid: u32,
    cid: u32,
    rows: &[Inventory],
) -> Result<bool, mysql_async::Error> {
    use mysql_async::prelude::Queryable;
    let mut c = db.conn().await?;
    let mut tx = c.start_transaction(mysql_async::TxOpts::default()).await?;
    tx.query_drop(format!(
        "SELECT `id` FROM {} WHERE `guild_id` = {gid} FOR UPDATE",
        db.t("guild_bank")
    ))
    .await?;
    let found: Vec<(u32, u32)> = tx
        .query(format!(
            "SELECT `slot_id`, `item_id` FROM {} WHERE `character_id` = {cid} AND (`slot_id` = {} OR `slot_id` BETWEEN {} AND {}) ORDER BY `slot_id`",
            db.t("inventory"),
            invslot::slotCursor,
            invbag::CURSOR_BAG_BEGIN,
            invbag::CURSOR_BAG_END
        ))
        .await?;
    tx.commit().await?;
    let mut wrote: Vec<(u32, u32)> = rows.iter().map(|r| (r.slot_id, r.item_id)).collect();
    wrote.sort_unstable();
    Ok(found == wrote)
}

/// One step of a bank transaction.
enum Step {
    /// a statement and the fewest rows it must change
    Sql(String, i64),
    /// the character's whole cursor as it is after the change: the cursor rows are replaced by these, in the same
    /// transaction (no second save follows)
    Cursor(u32, Vec<Inventory>),
}

/// The row exactly as this zone has it: a zone whose copy is stale matches nothing.
fn row_guard(r: &GuildBank) -> String {
    format!(
        "`id` = {} AND `guild_id` = {} AND `item_id` = {} AND `quantity` = {} AND `permissions` = {} AND `who_for` = '{}'",
        r.id,
        r.guild_id,
        r.item_id,
        r.quantity,
        r.permissions,
        eq_db_repos::escape(&r.who_for)
    )
}

/// An INSERT of the row that happens only when its slot is free in the database (`FROM DUAL WHERE NOT
/// EXISTS`), so two zones cannot both claim one slot.
fn insert_sql(table: &str, r: &GuildBank) -> String {
    format!(
        "INSERT INTO {table} (`guild_id`, `area`, `slot`, `item_id`, `augment_one_id`, `augment_two_id`, `augment_three_id`, \
         `augment_four_id`, `augment_five_id`, `augment_six_id`, `quantity`, `donator`, `permissions`, `who_for`) \
         SELECT {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, '{}', {}, '{}' FROM DUAL \
         WHERE NOT EXISTS (SELECT 1 FROM {table} WHERE `guild_id` = {} AND `area` = {} AND `slot` = {})",
        r.guild_id,
        r.area,
        r.slot,
        r.item_id,
        r.augment_one_id,
        r.augment_two_id,
        r.augment_three_id,
        r.augment_four_id,
        r.augment_five_id,
        r.augment_six_id,
        r.quantity,
        eq_db_repos::escape(&r.donator),
        r.permissions,
        eq_db_repos::escape(&r.who_for),
        r.guild_id,
        r.area,
        r.slot
    )
}

/// Rows that may merge into one stack: the same item, the same withdrawal policy and named member, the same
/// augments.
fn mergeable(a: &GuildBank, b: &GuildBank) -> bool {
    a.item_id == b.item_id
        && a.permissions == b.permissions
        && a.who_for == b.who_for
        && [
            a.augment_one_id == b.augment_one_id,
            a.augment_two_id == b.augment_two_id,
            a.augment_three_id == b.augment_three_id,
            a.augment_four_id == b.augment_four_id,
            a.augment_five_id == b.augment_five_id,
            a.augment_six_id == b.augment_six_id,
        ]
        .iter()
        .all(|&same| same)
}

/// The target row, the merged target, and the other rows with their new quantity (0: gone).
type MergePlan = (GuildBank, GuildBank, Vec<(usize, GuildBank, i32)>);

/// The merge of the stack at `slot`: the target row, the merged target and the other rows with their new
/// quantity (0: the row is gone), smallest first. None when there is nothing to merge or the stack is full.
fn merge_plan(main: &[GuildBank], slot: usize, size: i64) -> Option<MergePlan> {
    let target = main.get(slot).filter(|r| r.item_id != 0)?.clone();
    let mut target_q = i64::from(target.quantity.max(0));
    let mut others: Vec<usize> = (0..main.len())
        .filter(|&i| i != slot && main[i].item_id != 0 && mergeable(&target, &main[i]))
        .collect();
    if others.is_empty() || target_q >= size {
        return None;
    }
    others.sort_by_key(|&i| main[i].quantity);
    let mut plan = vec![];
    for i in others {
        let room = size - target_q;
        if room <= 0 {
            break;
        }
        let r = main[i].clone();
        let q = i64::from(r.quantity.max(0));
        let take = room.min(q);
        target_q += take;
        plan.push((i, r, (q - take) as i32));
    }
    let mut merged = target.clone();
    merged.quantity = target_q as i32;
    Some((target, merged, plan))
}

/// Banks cached per guild (GuildBankManager::banks).
pub type Banks = HashMap<u32, Bank>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::item_data::DbItems;

    const GID: u32 = 5;
    const ORE: u32 = 9001;
    const SWORD: u32 = 9002;

    fn item(id: u32, stack: bool) -> eq_rof2::structs::emu::ItemData {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.NoDrop = 1;
        d.NoRent = 1;
        if stack {
            d.Stackable = 1;
            d.StackSize = 100;
        }
        d
    }

    fn row(slot: u32, area: u8, item_id: u32, q: i32) -> GuildBank {
        GuildBank {
            id: 100 + slot + u32::from(area) * 1000,
            guild_id: GID,
            area,
            slot,
            item_id,
            quantity: q,
            ..GuildBank::default()
        }
    }

    /// A guild hall zone, a leader in guild 5 and a bank with a stack of ore and a sword in the main area. The
    /// database is dead: every write fails.
    fn fixture(zone_id: u32, rank: u8) -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store,
            &s.rules,
            zone_id,
            0,
            0,
            "guildhall",
            0,
            0,
        ));
        let mut src = DbItems::default();
        src.insert(item(ORE, true));
        src.insert(item(SWORD, false));
        s.items.source = Box::new(src);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.guild_id = GID;
        c.guildrank = rank;
        c.character_id = 7;
        c.name = b"Banker".to_vec();
        let id = s.entity.add_client(c);
        s.guilds.guilds.insert(
            GID,
            Guild {
                id: GID,
                ..Guild::default()
            },
        );
        s.guilds.banks.insert(
            GID,
            Bank::from_rows(vec![
                row(0, AREA_MAIN, ORE, 40),
                row(1, AREA_MAIN, ORE, 30),
                row(2, AREA_MAIN, SWORD, 1),
                row(0, AREA_DEPOSIT, SWORD, 1),
            ]),
        );
        (s, id)
    }

    fn pkt(action: u32, slot: u16, area: u16, q: u32) -> Vec<u8> {
        let mut b = vec![0u8; 84];
        b[0..4].copy_from_slice(&action.to_le_bytes());
        b[8..10].copy_from_slice(&slot.to_le_bytes());
        b[10..12].copy_from_slice(&area.to_le_bytes());
        b[16..20].copy_from_slice(&q.to_le_bytes());
        b
    }

    fn snapshot(s: &Server) -> Vec<(u8, u32, u32, i32)> {
        let b = &s.guilds.banks[&GID];
        b.deposit
            .iter()
            .chain(&b.main)
            .filter(|r| r.item_id != 0)
            .map(|r| (r.area, r.slot, r.item_id, r.quantity))
            .collect()
    }

    fn acks(s: &mut Server, id: u16) -> usize {
        let c = s.cl(id).unwrap();
        let n = c.outbox.iter().filter(|(o, _)| *o == OP_GuildBank).count();
        c.outbox.clear();
        n
    }

    #[test]
    fn rows_fill_their_area_in_order_and_free_slots_are_found() {
        let b = Bank::from_rows(vec![
            row(9, AREA_MAIN, ORE, 5),
            row(3, AREA_MAIN, SWORD, 1),
            row(7, AREA_DEPOSIT, ORE, 1),
        ]);
        assert_eq!(b.main[0].item_id, ORE);
        assert_eq!(b.main[1].slot, 1);
        assert_eq!(b.deposit[0].item_id, ORE);
        assert_eq!(b.next_free(AREA_MAIN), Some(2));
        assert!(b.has_item(SWORD) && !b.has_item(1));
        assert!(b.row(AREA_MAIN, 500).is_none() && b.row(7, 0).is_none());
        // more rows than the window: the rest is not shown, nothing panics
        let many: Vec<_> = (0..300).map(|i| row(i, AREA_MAIN, ORE, 1)).collect();
        assert_eq!(Bank::from_rows(many).next_free(AREA_MAIN), None);
    }

    #[tokio::test]
    async fn outside_the_hall_only_an_ack_comes_back() {
        let (mut s, id) = fixture(2, 1);
        let before = snapshot(&s);
        s.handle_guild_bank(id, &pkt(ACT_WITHDRAW, 0, 1, 5)).await;
        assert_eq!(acks(&mut s, id), 1);
        assert_eq!(snapshot(&s), before);
    }

    #[tokio::test]
    async fn a_bank_that_cannot_be_read_says_so() {
        let (mut s, id) = fixture(GUILDHALL, 1);
        s.guilds.banks.clear();
        s.cl(id).unwrap().outbox.clear();
        s.handle_guild_bank(id, &pkt(ACT_PROMOTE, 0, AREA_DEPOSIT.into(), 1))
            .await;
        let c = s.cl(id).unwrap();
        let text = b"could not be read";
        assert!(
            c.outbox
                .iter()
                .any(|(_, d)| d.windows(text.len()).any(|w| w == text))
        );
    }

    #[tokio::test]
    async fn hostile_packets_change_nothing() {
        let (mut s, id) = fixture(GUILDHALL, 1);
        let before = snapshot(&s);
        s.handle_guild_bank(id, &[1, 2]).await;
        s.handle_guild_bank(id, &pkt(99, 0, 0, 0)).await;
        for action in [
            ACT_PROMOTE,
            ACT_VIEW,
            ACT_PERMISSIONS,
            ACT_WITHDRAW,
            ACT_SPLIT,
            ACT_MERGE,
        ] {
            for (slot, area, q) in [
                (0xFFFF, 0, 0),
                (0xFFFF, 1, u32::MAX),
                (0, 9, 1),
                (1, 1, 0),
                (0, 1, u32::MAX),
                (2, 1, 1),
            ] {
                s.handle_guild_bank(id, &pkt(action, slot, area, q)).await;
                // a truncated packet of the same action
                s.handle_guild_bank(id, &pkt(action, slot, area, q)[..9])
                    .await;
            }
        }
        // the database is dead: no write succeeded, so no row may have moved or shrunk
        assert_eq!(snapshot(&s), before);
        let c = s.cl(id).unwrap();
        assert!(
            c.items.inv.get(invslot::slotCursor).is_none(),
            "nothing was handed out"
        );
    }

    /// A bank that could not be read is not cached as empty: it would look emptied until the zone
    /// restarts.
    #[tokio::test]
    async fn a_bank_that_cannot_be_read_is_not_cached_as_empty() {
        let (mut s, _) = fixture(GUILDHALL, 1);
        s.guilds.banks.clear();
        s.bank_load(GID).await;
        assert!(!s.guilds.banks.contains_key(&GID));
    }

    #[tokio::test]
    async fn a_failed_deposit_keeps_the_item_on_the_cursor() {
        let (mut s, id) = fixture(GUILDHALL, 1);
        let before = snapshot(&s);
        let inst = ItemInstance::create_base(s.get_item(SWORD).unwrap(), 1, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.push_cursor(inst);
        s.handle_guild_bank(id, &pkt(ACT_DEPOSIT, 0, 0, 0)).await;
        assert!(
            s.cl(id)
                .unwrap()
                .items
                .inv
                .get(invslot::slotCursor)
                .is_some()
        );
        assert_eq!(snapshot(&s), before);
        // a lore item the bank already has, a no-drop item and a temporary one are refused before any write
        for f in [0, 1, 2, 3] {
            let mut d = item(SWORD, false);
            match f {
                0 => d.LoreFlag = 1,
                1 => d.NoDrop = 0,
                2 => d.NoRent = 0,
                // custom data has no place in the bank's row: refused, not lost
                _ => {
                    let c = s.cl(id).unwrap().items.inv.cursor.front_mut().unwrap();
                    c.custom_data.insert("a".into(), "1".into());
                }
            }
            let mut src = DbItems::default();
            src.insert(d);
            s.items.source = Box::new(src);
            s.handle_guild_bank(id, &pkt(ACT_DEPOSIT, 0, 0, 0)).await;
            assert!(
                s.cl(id)
                    .unwrap()
                    .items
                    .inv
                    .get(invslot::slotCursor)
                    .is_some()
            );
        }
        assert_eq!(snapshot(&s), before);
    }

    #[tokio::test]
    async fn a_member_without_the_rank_permission_does_nothing() {
        // rank 8 (recruit): no promote, no permission change, no withdraw
        let (mut s, id) = fixture(GUILDHALL, 8);
        let before = snapshot(&s);
        for action in [
            ACT_PROMOTE,
            ACT_PERMISSIONS,
            ACT_WITHDRAW,
            ACT_SPLIT,
            ACT_MERGE,
        ] {
            s.handle_guild_bank(id, &pkt(action, 0, 1, 1)).await;
        }
        assert_eq!(snapshot(&s), before);
        assert_eq!(acks(&mut s, id), 5);
    }

    /// The real database (scratch table): deposit, promote, permissions, merge, split and withdraw keep the
    /// number of items constant between the bank rows and the cursor.
    #[tokio::test]
    async fn the_bank_moves_items_without_making_or_losing_any() {
        let Some(pool) = crate::itest::db_pool().await else {
            return;
        };
        pool.disconnect().await.ok();
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_"),
            &[("guild_bank", ""), ("inventory", "")],
            |db| async move {
                let (mut s, id) = fixture(GUILDHALL, 1);
                s.db = db.clone();
                s.guilds.banks.clear();
                s.guilds.guilds.get_mut(&GID).unwrap().leader = 7;
                let t = db.t("guild_bank");
                for (slot, q) in [(0, 40), (1, 30)] {
                    db.raw_ok(&format!(
                        "INSERT INTO {t} (guild_id, area, slot, item_id, quantity, donator, permissions, who_for) VALUES ({GID}, 1, {slot}, {ORE}, {q}, 'x', 0, '')"
                    ))
                    .await
                    .unwrap();
                }
                let total = |db: &Db, item: u32| {
                    let (db, t) = (db.clone(), t.clone());
                    async move {
                        let r = db
                            .raw(&format!(
                                "SELECT COALESCE(SUM(quantity), 0), COUNT(*) FROM {t} WHERE item_id = {item}"
                            ))
                            .await;
                        let n = |c: &Option<Vec<u8>>| -> i64 {
                            String::from_utf8_lossy(c.as_ref().unwrap()).parse().unwrap()
                        };
                        (n(&r[0][0]), n(&r[0][1]))
                    }
                };
                let cursor_q = |s: &mut Server| {
                    s.cl(id)
                        .unwrap()
                        .items
                        .inv
                        .get(invslot::slotCursor)
                        .map_or(0, |i| i64::from(i.charges))
                };
                // the bank is read from the table at the first action; a merge pours 30 into 40
                s.handle_guild_bank(id, &pkt(ACT_MERGE, 0, 1, 0)).await;
                assert_eq!(total(&db, ORE).await, (70, 1));
                // a split needs a positive remainder on both sides
                s.handle_guild_bank(id, &pkt(ACT_SPLIT, 0, 1, 70)).await;
                s.handle_guild_bank(id, &pkt(ACT_SPLIT, 0, 1, 0)).await;
                assert_eq!(total(&db, ORE).await, (70, 1));
                s.handle_guild_bank(id, &pkt(ACT_SPLIT, 0, 1, 25)).await;
                assert_eq!(total(&db, ORE).await, (70, 2));
                // withdraw 10 of the stack of 45: 35 stay, 10 on the cursor; a full hand takes nothing more
                s.handle_guild_bank(id, &pkt(ACT_WITHDRAW, 0, 1, 10)).await;
                assert_eq!((total(&db, ORE).await.0, cursor_q(&mut s)), (60, 10));
                s.handle_guild_bank(id, &pkt(ACT_WITHDRAW, 0, 1, 10)).await;
                assert_eq!((total(&db, ORE).await.0, cursor_q(&mut s)), (60, 10));
                // asking for more than the row holds takes the row, and a stack is never made from nothing
                s.cl(id).unwrap().items.inv.cursor.clear();
                s.handle_guild_bank(id, &pkt(ACT_WITHDRAW, 1, 1, 9999)).await;
                assert_eq!((total(&db, ORE).await, cursor_q(&mut s)), ((35, 1), 25));
                s.cl(id).unwrap().items.inv.cursor.clear();
                // deposit a sword, promote it, give it to one member, withdraw it as the leader
                let sword =
                    ItemInstance::create_base(s.get_item(SWORD).unwrap(), 1, &mut s.items.serials);
                s.cl(id).unwrap().items.inv.push_cursor(sword);
                s.handle_guild_bank(id, &pkt(ACT_DEPOSIT, 0, 0, 0)).await;
                assert!(s.cl(id).unwrap().items.inv.get(invslot::slotCursor).is_none());
                assert_eq!(total(&db, SWORD).await, (1, 1));
                s.handle_guild_bank(id, &pkt(ACT_PROMOTE, 0, 0, 0)).await;
                let area: Vec<_> = db
                    .raw(&format!("SELECT area, slot FROM {t} WHERE item_id = {SWORD}"))
                    .await;
                assert_eq!(area[0][0].as_deref(), Some(&b"1"[..]));
                let slot = String::from_utf8_lossy(area[0][1].as_ref().unwrap()).parse::<u16>().unwrap();
                let mut perm = pkt(ACT_PERMISSIONS, slot, 1, 0);
                perm[16..20].copy_from_slice(&1u32.to_le_bytes());
                perm[20..25].copy_from_slice(b"Alice");
                s.handle_guild_bank(id, &perm).await;
                let who = db.raw(&format!("SELECT permissions, who_for FROM {t} WHERE item_id = {SWORD}")).await;
                assert_eq!(who[0][0].as_deref(), Some(&b"1"[..]));
                assert_eq!(who[0][1].as_deref(), Some(&b"Alice"[..]));
                // a permission value out of range changes nothing
                perm[16..20].copy_from_slice(&77u32.to_le_bytes());
                s.handle_guild_bank(id, &perm).await;
                let who = db.raw(&format!("SELECT permissions FROM {t} WHERE item_id = {SWORD}")).await;
                assert_eq!(who[0][0].as_deref(), Some(&b"1"[..]));
                // the leader is a banker: the sword is his though it is reserved for Alice
                s.handle_guild_bank(id, &pkt(ACT_WITHDRAW, slot, 1, 1)).await;
                assert_eq!(total(&db, SWORD).await, (0, 0));
                assert_eq!(cursor_q(&mut s), 1);
            },
        )
        .await;
    }

    // ---- hostile cases: two zones with the same bank cached, failed writes, restricted stock ------------

    /// A second (or first) zone process on the same database: guild 5, leader 7, a character of its own.
    fn zone_on(db: &Db, cid: u32) -> (Server, u16) {
        let (mut s, id) = fixture(GUILDHALL, 1);
        s.db = db.clone();
        s.guilds.banks.clear();
        s.guilds.guilds.get_mut(&GID).unwrap().leader = 7;
        let c = s.cl(id).unwrap();
        c.character_id = cid;
        c.name = format!("Char{cid}").into_bytes();
        (s, id)
    }

    async fn put_row(db: &Db, area: u8, slot: u32, item: u32, q: i32, perms: u8) {
        db.raw_ok(&format!(
            "INSERT INTO {} (guild_id, area, slot, item_id, quantity, donator, permissions, who_for) VALUES ({GID}, {area}, {slot}, {item}, {q}, 'x', {perms}, '')",
            db.t("guild_bank")
        ))
        .await
        .unwrap();
    }

    async fn count(db: &Db, table: &str, filter: &str) -> i64 {
        let r = db
            .raw(&format!(
                "SELECT COALESCE(SUM(1), 0) FROM {} WHERE {filter}",
                db.t(table)
            ))
            .await;
        String::from_utf8_lossy(r[0][0].as_ref().unwrap())
            .parse()
            .unwrap()
    }

    async fn qty(db: &Db, filter: &str) -> i64 {
        let r = db
            .raw(&format!(
                "SELECT COALESCE(SUM(quantity), 0) FROM {} WHERE {filter}",
                db.t("guild_bank")
            ))
            .await;
        String::from_utf8_lossy(r[0][0].as_ref().unwrap())
            .parse()
            .unwrap()
    }

    fn holds(s: &mut Server, id: u16) -> bool {
        s.cl(id)
            .unwrap()
            .items
            .inv
            .get(invslot::slotCursor)
            .is_some()
    }

    fn give_cursor(s: &mut Server, id: u16, item_id: u32, charges: i16) {
        let inst =
            ItemInstance::create_base(s.get_item(item_id).unwrap(), charges, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.push_cursor(inst);
    }

    /// Both zones cache the bank with one sword in it: the first withdrawal takes it, the second (stale) one
    /// gets nothing, the sword exists once, and the second zone's copy is replaced by the real bank.
    #[tokio::test]
    async fn a_stale_zone_cannot_withdraw_an_item_that_is_already_gone() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_"),
            &[("guild_bank", ""), ("inventory", "")],
            |db| async move {
                put_row(&db, AREA_MAIN, 0, SWORD, 1, PERM_PUBLIC).await;
                let (mut a, ia) = zone_on(&db, 7);
                let (mut b, ib) = zone_on(&db, 8);
                a.bank_load(GID).await;
                b.bank_load(GID).await;
                a.handle_guild_bank(ia, &pkt(ACT_WITHDRAW, 0, 1, 1)).await;
                assert!(holds(&mut a, ia), "the first withdrawal takes the sword");
                b.handle_guild_bank(ib, &pkt(ACT_WITHDRAW, 0, 1, 1)).await;
                assert!(!holds(&mut b, ib), "the stale one gets nothing");
                assert_eq!(
                    count(&db, "guild_bank", &format!("guild_id = {GID}")).await,
                    0
                );
                assert_eq!(
                    count(&db, "inventory", "slot_id = 33 AND character_id = 7").await,
                    1
                );
                assert_eq!(
                    count(&db, "inventory", "character_id = 8").await,
                    0,
                    "no second sword"
                );
                assert!(
                    b.guilds.banks[&GID].main.iter().all(|r| r.item_id == 0),
                    "the stale copy was replaced"
                );
            },
        )
        .await;
    }

    /// Two zones both cache a stack of 20 and both take 5: only the first does, the stack is 15, not 15 twice.
    #[tokio::test]
    async fn a_stale_zone_cannot_take_the_same_part_of_a_stack_twice() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_"),
            &[("guild_bank", ""), ("inventory", "")],
            |db| async move {
                put_row(&db, AREA_MAIN, 0, ORE, 20, PERM_PUBLIC).await;
                let (mut a, ia) = zone_on(&db, 7);
                let (mut b, ib) = zone_on(&db, 8);
                a.bank_load(GID).await;
                b.bank_load(GID).await;
                a.handle_guild_bank(ia, &pkt(ACT_WITHDRAW, 0, 1, 5)).await;
                b.handle_guild_bank(ib, &pkt(ACT_WITHDRAW, 0, 1, 5)).await;
                assert!(holds(&mut a, ia) && !holds(&mut b, ib));
                assert_eq!(qty(&db, "item_id = 9001").await, 15);
                assert_eq!(count(&db, "inventory", "character_id = 8").await, 0);
            },
        )
        .await;
    }

    /// A stale copy still says "public" after another zone made the row banker-only: the stale withdrawal is
    /// refused and nothing restores the old permission.
    #[tokio::test]
    async fn a_stale_zone_cannot_use_an_old_permission() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_"),
            &[("guild_bank", ""), ("inventory", "")],
            |db| async move {
                put_row(&db, AREA_MAIN, 0, ORE, 20, PERM_PUBLIC).await;
                let (mut a, ia) = zone_on(&db, 7);
                let (mut b, ib) = zone_on(&db, 8);
                a.bank_load(GID).await;
                b.bank_load(GID).await;
                // zone A makes the stack banker-only (permissions packet: slot at 8, permission at 16)
                let mut p = pkt(ACT_PERMISSIONS, 0, 1, 0);
                p[16..20].copy_from_slice(&u32::from(PERM_BANKER_ONLY).to_le_bytes());
                a.handle_guild_bank(ia, &p).await;
                assert_eq!(qty(&db, "permissions = 0").await, 20);
                b.handle_guild_bank(ib, &pkt(ACT_WITHDRAW, 0, 1, 5)).await;
                assert!(!holds(&mut b, ib), "the old 'public' no longer works");
                assert_eq!(qty(&db, "item_id = 9001").await, 20);
                assert_eq!(qty(&db, "permissions = 0").await, 20, "still banker-only");
            },
        )
        .await;
    }

    /// The bank row and the cursor row commit together: without the inventory table the withdrawal changes
    /// nothing (the sword stays in the bank, the hand stays empty).
    #[tokio::test]
    async fn a_failed_cursor_write_undoes_the_withdrawal() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_"),
            &[("guild_bank", "")],
            |db| async move {
                put_row(&db, AREA_MAIN, 0, SWORD, 1, PERM_PUBLIC).await;
                let (mut a, ia) = zone_on(&db, 7);
                a.bank_load(GID).await;
                a.handle_guild_bank(ia, &pkt(ACT_WITHDRAW, 0, 1, 1)).await;
                assert!(!holds(&mut a, ia));
                assert_eq!(
                    count(&db, "guild_bank", &format!("guild_id = {GID}")).await,
                    1
                );
            },
        )
        .await;
    }

    /// The same for a deposit: when the cursor row cannot be removed there is no bank row, and the player keeps
    /// the sword.
    #[tokio::test]
    async fn a_failed_cursor_write_undoes_the_deposit() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_"),
            &[("guild_bank", "")],
            |db| async move {
                let (mut a, ia) = zone_on(&db, 7);
                a.bank_load(GID).await;
                give_cursor(&mut a, ia, SWORD, 1);
                a.handle_guild_bank(ia, &pkt(ACT_DEPOSIT, 0, 0, 0)).await;
                assert!(holds(&mut a, ia), "the sword is still in the hand");
                assert_eq!(
                    count(&db, "guild_bank", &format!("guild_id = {GID}")).await,
                    0
                );
            },
        )
        .await;
    }

    /// Two zones both think deposit slot 0 is free: the second deposit finds it taken, is refused, and its
    /// player keeps the item.
    #[tokio::test]
    async fn two_zones_cannot_claim_one_bank_slot() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_"),
            &[("guild_bank", ""), ("inventory", "")],
            |db| async move {
                let (mut a, ia) = zone_on(&db, 7);
                let (mut b, ib) = zone_on(&db, 8);
                a.bank_load(GID).await;
                b.bank_load(GID).await;
                give_cursor(&mut a, ia, SWORD, 1);
                give_cursor(&mut b, ib, SWORD, 1);
                a.handle_guild_bank(ia, &pkt(ACT_DEPOSIT, 0, 0, 0)).await;
                b.handle_guild_bank(ib, &pkt(ACT_DEPOSIT, 0, 0, 0)).await;
                assert!(!holds(&mut a, ia), "the first deposit went in");
                assert!(
                    holds(&mut b, ib),
                    "the second finds the slot taken and keeps the item"
                );
                assert_eq!(
                    count(&db, "guild_bank", &format!("guild_id = {GID} AND area = 0")).await,
                    1
                );
            },
        )
        .await;
    }

    /// Banker-only ore never merges into a public stack, nor a named member's into anybody else's.
    #[test]
    fn merging_never_mixes_withdrawal_policies() {
        let mut restricted = row(1, AREA_MAIN, ORE, 30);
        restricted.permissions = PERM_BANKER_ONLY;
        let mut named = row(3, AREA_MAIN, ORE, 5);
        named.permissions = PERM_SINGLE_MEMBER;
        named.who_for = "Ann".into();
        let mut public_a = row(0, AREA_MAIN, ORE, 40);
        public_a.permissions = PERM_PUBLIC;
        let mut public_b = row(2, AREA_MAIN, ORE, 20);
        public_b.permissions = PERM_PUBLIC;
        let mut augmented = row(4, AREA_MAIN, ORE, 7);
        augmented.permissions = PERM_PUBLIC;
        augmented.augment_one_id = 77;
        let main = vec![
            public_a,
            restricted.clone(),
            public_b,
            named.clone(),
            augmented.clone(),
        ];
        let (_, merged, plan) = merge_plan(&main, 0, 100).unwrap();
        assert_eq!(merged.quantity, 60, "only the other public stack joined");
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].0, 2);
        // a restricted stack merges with its own kind only
        let mut open_row = row(5, AREA_MAIN, ORE, 3);
        open_row.permissions = PERM_PUBLIC;
        let again = vec![restricted.clone(), named, open_row, augmented];
        assert!(
            merge_plan(&again, 0, 100).is_none(),
            "nothing alike to merge"
        );
        let twin = vec![restricted.clone(), restricted];
        assert!(merge_plan(&twin, 0, 100).is_some());
    }

    /// A permission change is made against the policy the zone saw: a stale zone cannot overwrite what another
    /// zone set since.
    #[tokio::test]
    async fn a_stale_permission_change_is_refused() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_"),
            &[("guild_bank", ""), ("inventory", "")],
            |db| async move {
                put_row(&db, AREA_MAIN, 0, ORE, 20, PERM_PUBLIC).await;
                let (mut a, ia) = zone_on(&db, 7);
                let (mut b, ib) = zone_on(&db, 7);
                a.bank_load(GID).await;
                b.bank_load(GID).await;
                let set = |perm: u8| {
                    let mut p = pkt(ACT_PERMISSIONS, 0, 1, 0);
                    p[16..20].copy_from_slice(&u32::from(perm).to_le_bytes());
                    p
                };
                a.handle_guild_bank(ia, &set(PERM_BANKER_ONLY)).await;
                // zone B still thinks 'public': its change to 'public if usable' finds another policy
                b.handle_guild_bank(ib, &set(PERM_PUBLIC_IF_USABLE)).await;
                assert_eq!(qty(&db, "permissions = 0").await, 20, "A's setting stands");
            },
        )
        .await;
    }

    /// The window compacts a bank area; the table's slot numbers follow at load, so the next deposit does not
    /// try a slot the table already uses.
    #[tokio::test]
    async fn the_table_slots_follow_the_compacted_window() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_"),
            &[("guild_bank", ""), ("inventory", "")],
            |db| async move {
                // the only deposit row sits at slot 1 (slot 0 was emptied earlier)
                put_row(&db, AREA_DEPOSIT, 1, SWORD, 1, PERM_BANKER_ONLY).await;
                let (mut a, ia) = zone_on(&db, 7);
                a.bank_load(GID).await;
                assert_eq!(count(&db, "guild_bank", "area = 0 AND slot = 0").await, 1);
                give_cursor(&mut a, ia, SWORD, 1);
                a.handle_guild_bank(ia, &pkt(ACT_DEPOSIT, 0, 0, 0)).await;
                assert!(!holds(&mut a, ia), "the deposit found a free slot");
                assert_eq!(count(&db, "guild_bank", "area = 0 AND slot = 1").await, 1);
                assert_eq!(count(&db, "guild_bank", "area = 0").await, 2);
            },
        )
        .await;
    }

    /// A withdrawal leaves exactly the withdrawn item in the saved cursor, written by the bank's transaction (the
    /// row carries the serial of the item the player holds), and a deposit leaves the rest of the cursor queue.
    #[tokio::test]
    async fn the_cursor_is_saved_whole_by_the_bank_transaction() {
        crate::itest::with_scratch_at(
            crate::itest::Scratch("zz_"),
            &[("guild_bank", ""), ("inventory", "")],
            |db| async move {
                put_row(&db, AREA_MAIN, 0, SWORD, 1, PERM_PUBLIC).await;
                let (mut a, ia) = zone_on(&db, 7);
                a.bank_load(GID).await;
                a.handle_guild_bank(ia, &pkt(ACT_WITHDRAW, 0, 1, 1)).await;
                let serial = a
                    .cl(ia)
                    .unwrap()
                    .items
                    .inv
                    .get(invslot::slotCursor)
                    .map(|i| i.serial_number)
                    .expect("the sword is in the hand");
                let inv = db.t("inventory");
                let r = db
                    .raw(&format!(
                        "SELECT item_id, guid FROM {inv} WHERE character_id = 7 AND slot_id = 33"
                    ))
                    .await;
                assert_eq!(r.len(), 1);
                let guid: i64 = String::from_utf8_lossy(r[0][1].as_ref().unwrap())
                    .parse()
                    .unwrap();
                assert_eq!(guid, i64::from(serial), "the row is the item in the hand");
                // two items in the hand: the front one is deposited, the other stays saved
                let (mut b, ib) = zone_on(&db, 9);
                b.bank_load(GID).await;
                give_cursor(&mut b, ib, SWORD, 1);
                give_cursor(&mut b, ib, ORE, 5);
                b.handle_guild_bank(ib, &pkt(ACT_DEPOSIT, 0, 0, 0)).await;
                assert_eq!(
                    count(
                        &db,
                        "inventory",
                        "character_id = 9 AND slot_id = 33 AND item_id = 9001"
                    )
                    .await,
                    1,
                    "the ore moved to the front of the saved cursor"
                );
                assert_eq!(count(&db, "inventory", "character_id = 9").await, 1);
            },
        )
        .await;
    }
}
