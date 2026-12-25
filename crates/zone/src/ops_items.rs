//! Items and rewards (zone/client_packet.cpp: `Handle_OP_ItemPreview`, `Handle_OP_VetClaimRequest`,
//! `Handle_OP_KickPlayers`, `Handle_OP_EvolveItem`; client.cpp: `SendRewards`, `TryReward`;
//! zone.cpp: `LoadVeteranRewards`; client_evolving_items.cpp: `DoEvolveItemToggle`,
//! `SendEvolvingPacket`, `DoEvolveItemDisplayFinalResult`).
//!
//! The XP transfer window (`TRANSFER_XP`,
//! `TRANSFER_WINDOW_DETAILS`: `DetermineTransferResults`, the cereal reply) is evolving_items.rs.
//! Not ported: the
//! veteran rewards are read when the first client asks (a reload keeps them), a reward claim does
//! not save the character at once (the inventory write is queued as every item move is).

use eq_db_repos::repo::query_affected;
use eq_db_repos::tables::{
    account_rewards::AccountRewards, character_evolving_items::CharacterEvolvingItems,
    veteran_reward_templates::VeteranRewardTemplates,
};
use eq_rof2::ops::*;
use mysql_async::prelude::Queryable;

use crate::Server;
use crate::db::ok;
use crate::inventory::packet_type;
use crate::inventory_profile::invslot;
use crate::item_data::ItemData;
use crate::item_instance::ItemInstance;
use crate::log;

/// Chat::White
const WHITE: u32 = 0;
const PICK_LORE: u32 = 379;
/// ItemPreview_Struct, VeteranClaim, EvolveItemToggle (the emu structs)
const ITEM_PREVIEW_SIZE: usize = 80;
const EVOLVE_TOGGLE_SIZE: usize = 24;
const VET_CLAIM_SIZE: usize = 76;
/// InternalVeteranReward: claim id, number available, claim count, 8 items of id, charges, name[64]
const VET_ITEM_SIZE: usize = 72;
const VET_REWARD_SIZE: usize = 12 + 8 * VET_ITEM_SIZE;
/// EvolvingItems::Actions
const EVOLVE_UPDATE_ITEMS: u32 = 0;
const EVOLVE_TRANSFER_XP: u32 = 3;
const EVOLVE_FINAL_RESULT: u32 = 4;

/// A veteran reward: its claim id and up to 8 items (the first is the reward, the rest go in it).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VetReward {
    pub claim_id: u32,
    pub items: Vec<(u32, u32, String)>,
}

/// `Zone::LoadVeteranRewards` over the rows `ORDER BY claim_id, reward_slot` (slots over 7 are
/// not asked for).
pub(crate) fn group_veteran_rewards(rows: &[VeteranRewardTemplates]) -> Vec<VetReward> {
    let mut out: Vec<VetReward> = vec![];
    for r in rows {
        if r.claim_id == 0 || r.reward_slot >= 8 {
            continue;
        }
        if out.last().is_none_or(|l| l.claim_id != r.claim_id) {
            out.push(VetReward {
                claim_id: r.claim_id,
                items: vec![],
            });
        }
        let l = out.last_mut().unwrap();
        // the C++ writes the 9th row of a claim past its 8 items; it is dropped here
        if l.items.len() < 8 {
            l.items
                .push((r.item_id, u32::from(r.charges), r.name.clone()));
        }
    }
    out
}

/// The `OP_VetRewardsAvaliable` body: one InternalVeteranReward per account reward.
fn vet_rewards_packet(mine: &[(u32, u32)], all: &[VetReward]) -> Vec<u8> {
    let mut p = vec![0u8; VET_REWARD_SIZE * mine.len()];
    for (i, (claim, amount)) in mine.iter().enumerate() {
        let b = &mut p[i * VET_REWARD_SIZE..(i + 1) * VET_REWARD_SIZE];
        b[0..4].copy_from_slice(&claim.to_le_bytes());
        b[4..8].copy_from_slice(&amount.to_le_bytes());
        if let Some(r) = all.iter().find(|r| r.claim_id == *claim) {
            b[8..12].copy_from_slice(&(r.items.len() as u32).to_le_bytes());
            for (x, (id, charges, name)) in r.items.iter().enumerate() {
                let it = &mut b[12 + x * VET_ITEM_SIZE..12 + (x + 1) * VET_ITEM_SIZE];
                it[0..4].copy_from_slice(&id.to_le_bytes());
                it[4..8].copy_from_slice(&charges.to_le_bytes());
                // strcpy into 64 bytes: a longer name is cut (the C++ overflows)
                let n = name.len().min(63);
                it[8..8 + n].copy_from_slice(&name.as_bytes()[..n]);
            }
        }
    }
    p
}

/// The little-endian writer of the item preview.
struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend(v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn fill(&mut self, v: u8, n: usize) {
        self.0.resize(self.0.len() + n, v);
    }
    fn string(&mut self, s: &[u8]) {
        self.0.extend_from_slice(s);
        self.0.push(0);
    }
}

fn cstr(b: &[i8]) -> Vec<u8> {
    let b: Vec<u8> = b.iter().map(|c| *c as u8).collect();
    b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())].to_vec()
}

/// The `OP_ItemPreview` reply for an item (`Handle_OP_ItemPreview`): a hand made RoF2 item
/// description. The packet has the size the C++ asks for, 898 and the lengths of the name, the lore
/// and the model name; what the writes do not fill stays 0.
pub(crate) fn item_preview_packet(item: &ItemData) -> Vec<u8> {
    let (name, lore, idfile) = (cstr(&item.Name), cstr(&item.Lore), cstr(&item.IDFile));
    let mut w = W(vec![]);
    w.fill(48, 16);
    w.u16(256);
    w.fill(0, 7);
    w.fill(255, 7);
    w.u32(0);
    w.u32(1);
    w.u32(0);
    w.u8(237); // a counter on live
    w.u16(2041);
    w.fill(0, 36);
    w.fill(255, 4);
    w.fill(0, 9);
    w.fill(255, 5);
    w.fill(0, 5);
    w.string(&name);
    w.string(&lore);
    w.u8(0);
    w.u32(item.ID);
    w.u32(item.Weight as u32);
    w.u8(item.NoRent);
    w.u8(item.NoDrop);
    w.u8(item.Attuneable);
    w.u8(item.Size);
    w.u32(item.Slots);
    w.u32(item.Price);
    w.u32(item.Icon);
    w.u8(0);
    w.u8(0);
    w.u32(u32::from(item.BenefitFlag));
    w.u8(item.Tradeskills);
    for v in [
        item.CR, item.DR, item.PR, item.MR, item.FR, item.AStr, item.ASta, item.AAgi, item.ADex,
        item.ACha, item.AInt, item.AWis,
    ] {
        w.u8(v as u8);
    }
    for v in [item.HP, item.Mana, item.Endur, item.AC] {
        w.u32(v as u32);
    }
    w.u32(item.Regen as u32);
    w.u32(item.ManaRegen as u32);
    w.u32(item.EnduranceRegen as u32);
    w.u32(item.Classes);
    w.u32(item.Races);
    w.u32(item.Deity);
    w.u32(item.SkillModValue as u32);
    w.u32(0);
    w.u32(item.SkillModType);
    w.u32(0);
    w.u32(item.BaneDmgRace);
    w.u32(item.BaneDmgBody);
    w.u32(item.BaneDmgRaceAmt);
    w.u32(item.BaneDmgAmt as u32);
    w.u8(item.Magic);
    w.u32(item.CastTime_ as u32);
    w.u32(u32::from(item.ReqLevel));
    w.u32(u32::from(item.RecLevel));
    w.u32(u32::from(item.RecSkill));
    w.u32(item.BardType);
    w.u32(item.BardValue as u32);
    w.u8(item.Light as u8);
    w.u8(item.Delay);
    w.u8(item.ElemDmgType);
    w.u8(item.ElemDmgAmt);
    w.u8(item.Range);
    w.u32(item.Damage);
    w.u32(item.Color);
    w.u32(0); // prestige
    w.u8(item.ItemType);
    w.u32(u32::from(item.Material));
    w.u32(0);
    w.u32(item.EliteMaterial);
    w.u32(item.HerosForgeModel);
    w.u32(0);
    w.u32(0);
    w.fill(0, 77);
    w.u32(0xFFFF_FFFF);
    w.u32(0);
    for i in 0..6 {
        w.u32(u32::from(item.AugSlotType[i]));
        w.u8(item.AugSlotVisible[i]);
        w.u8(item.AugSlotUnk2[i]);
    }
    w.u32(0); // the 6th augment slot
    w.u8(1);
    w.u8(0);
    w.u32(item.LDoNSold);
    w.u32(item.LDoNTheme);
    w.u32(item.LDoNPrice);
    w.u32(item.LDoNSellBackRate);
    w.fill(0, 11);
    w.u32(0xFFFF_FFFF);
    w.u16(0);
    w.u32(item.Favor);
    w.fill(0, 17);
    w.u32(item.GuildFavor);
    w.u32(0);
    w.u32(0xFFFF_FFFF);
    w.fill(0, 11);
    w.u8(1);
    w.fill(0, 25);
    w.fill(0, 304);
    w.u8(142);
    w.u32(0);
    w.u32(1);
    w.u32(0);
    w.u32(0xCDCC_CC3D);
    w.u32(0);
    w.u16(8256);
    w.u16(0);
    w.u32(0xFFFF_FFFF);
    w.u16(0);
    w.u32(0xFFFF_FFFF);
    w.u32(0);
    w.u32(0);
    w.u16(0);
    w.u32(32831);
    w.fill(0, 24);
    w.u8(1);
    w.fill(0, 6);
    // the packet is as big as the C++ makes it: the fixed 898 and the three texts
    w.0.resize(898 + name.len() + lore.len() + idfile.len(), 0);
    w.0
}

impl Server {
    /// `Handle_OP_ItemPreview`: ItemPreview_Struct (80 bytes); the item as the merchant window
    /// shows it. An unknown item is no answer.
    pub(crate) async fn handle_item_preview(&mut self, id: u16, d: &[u8]) {
        if d.len() != ITEM_PREVIEW_SIZE {
            return;
        }
        let item_id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        let p = item_preview_packet(&item);
        if let Some(c) = self.cl(id) {
            c.queue(OP_ItemPreview, p);
        }
    }

    /// `Zone::VeteranRewards`, read on the first use.
    pub(crate) async fn veteran_rewards(&mut self) -> &[VetReward] {
        if self.vet_rewards.is_none() {
            let db = self.db.clone();
            let r = async {
                let mut c = db.conn().await?;
                db.repo::<VeteranRewardTemplates>()
                    .get_where(
                        &mut c,
                        "`reward_slot` < 8 AND `claim_id` > 0 ORDER BY `claim_id`, `reward_slot`",
                    )
                    .await
            }
            .await;
            // a failed read is not kept as "no rewards"
            let Some(rows) =
                ok::<Option<Vec<VeteranRewardTemplates>>>(r.map(Some), "LoadVeteranRewards")
            else {
                return &[];
            };
            log!(Info, "Loaded [{}] veteran reward(s)", rows.len());
            self.vet_rewards = Some(group_veteran_rewards(&rows));
        }
        self.vet_rewards.as_deref().unwrap_or_default()
    }

    /// `Handle_OP_VetClaimRequest`: VeteranClaim {name[64], claim_id, unknown, action}. A claim id of
    /// all ones asks for the list of the account's rewards, any other claims that reward.
    pub(crate) async fn handle_vet_claim_request(&mut self, id: u16, d: &[u8]) {
        if d.len() < VET_CLAIM_SIZE {
            log!(
                Debug,
                "OP_VetClaimRequest size lower than expected: got [{}] expected at least [{VET_CLAIM_SIZE}]",
                d.len()
            );
            return;
        }
        let claim = u32::from_le_bytes([d[64], d[65], d[66], d[67]]);
        if claim == 0xFFFF_FFFF {
            self.send_rewards(id).await;
            return;
        }
        let ok_claim = self.try_reward(id, claim).await;
        let Some(c) = self.cl(id) else { return };
        let mut p = vec![0u8; VET_CLAIM_SIZE];
        let n = c.name.len().min(63);
        p[..n].copy_from_slice(&c.name[..n]);
        p[64..68].copy_from_slice(&claim.to_le_bytes());
        p[72..76].copy_from_slice(&u32::from(!ok_claim).to_le_bytes());
        c.queue(OP_VetClaimReply, p);
    }

    /// `Client::SendRewards`: nothing when the account has none.
    async fn send_rewards(&mut self, id: u16) {
        let Some(account) = self.cl(id).map(|c| c.account_id) else {
            return;
        };
        // a claim still in the save queue is not in the list it asks for
        if let Some(cid) = self.cl(id).map(|c| c.character_id)
            && self.writer.wait_at(cid, "vet rewards").await.is_err()
        {
            log!(
                Debug,
                "The vet rewards list is read with saves still queued"
            );
        }
        let db = self.db.clone();
        let rows: Vec<AccountRewards> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<AccountRewards>()
                    .get_where(
                        &mut c,
                        &format!("`account_id` = {account} ORDER BY `reward_id`"),
                    )
                    .await
            }
            .await,
            "SendRewards",
        );
        if rows.is_empty() {
            return;
        }
        let mine: Vec<(u32, u32)> = rows.iter().map(|r| (r.reward_id, r.amount)).collect();
        let p = vet_rewards_packet(&mine, self.veteran_rewards().await);
        if let Some(c) = self.cl(id) {
            c.queue(OP_VetRewardsAvaliable, p);
        }
    }

    /// `Client::TryReward`: a free general slot, the reward on the account and in the templates;
    /// one is taken off the account and the item (with the others inside when it is a bag) goes
    /// in the free slot. A lore conflict still uses the reward up (as upstream).
    /// The one taken off and the item are one transaction (the C++ writes them apart), and nothing is
    /// given unless that one row was taken off.
    async fn try_reward(&mut self, id: u16, claim: u32) -> bool {
        let Some(c) = self.cl(id) else { return false };
        let (account, cid, loaded) = (c.account_id, c.character_id, c.items.loaded);
        let Some(slot) =
            (invslot::GENERAL_BEGIN..=invslot::GENERAL_END).find(|s| c.items.inv.get(*s).is_none())
        else {
            return false;
        };
        // the item can be saved, and the claim before this one is in the tables
        if !loaded || self.writer.flush_at(cid, "vet claim").await.is_err() {
            return false;
        }
        let db = self.db.clone();
        let rows = async {
            let mut c = db.conn().await?;
            db.repo::<AccountRewards>()
                .get_where(
                    &mut c,
                    &format!("`account_id` = {account} AND `reward_id` = {claim}"),
                )
                .await
        }
        .await;
        let amount = match rows {
            Ok(r) if r.len() == 1 => r[0].amount,
            _ => return false,
        };
        if amount == 0 {
            return false;
        }
        let Some(reward) = self
            .veteran_rewards()
            .await
            .iter()
            .find(|r| r.claim_id == claim)
            .cloned()
        else {
            return false;
        };
        // run twice it takes one off: the save queue repeats a transaction whose COMMIT reply was lost
        let table = self.db.t("account_rewards");
        let row = format!("`account_id` = {account} AND `reward_id` = {claim}");
        let sql = if amount == 1 {
            format!("DELETE FROM `{table}` WHERE {row} AND `amount` = 1")
        } else {
            let left = amount - 1;
            format!("UPDATE `{table}` SET `amount` = {left} WHERE {row} AND `amount` = {amount}")
        };
        // the row is taken first and stays locked until the item is committed with it: a second claim
        // of the account waits here and finds it gone
        let taken = async {
            let mut c = self.db.own_conn().await?;
            c.query_drop("START TRANSACTION").await?;
            let n = query_affected(&mut c, &sql).await?;
            Ok::<_, mysql_async::Error>((c, n))
        }
        .await;
        let conn = match taken {
            Ok((c, 1..)) => c,
            Ok(_) => return false,
            Err(e) => {
                ok::<()>(Err(e), "AccountRewardsRepository::UpdateOne");
                return false;
            }
        };
        self.hold_pay(cid);
        self.give_reward(id, slot, &reward).await;
        let ops = self.take_held_saves(true);
        if self
            .commit_claimed(conn, cid, ops, sql, "vet reward claim")
            .await
        {
            return true;
        }
        // nothing is written and the claim stays: the item goes again
        self.delete_item_in_inventory(id, slot, 0, true, false)
            .await;
        false
    }

    async fn give_reward(&mut self, id: u16, slot: i16, reward: &VetReward) {
        let Some((first, charges, _)) = reward.items.first().cloned() else {
            return;
        };
        let ids: Vec<u32> = reward.items.iter().map(|i| i.0).collect();
        self.load_items(ids).await;
        let Some(base) = self.get_item(first) else {
            return;
        };
        let is_bag = base.ItemClass == 1;
        let mut conflict = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| crate::inventory::check_lore_conflict(&c.items.inv, &base));
        let mut claim_inst =
            ItemInstance::create_base(base, charges as i16, &mut self.items.serials);
        for (y, (item_id, charges, _)) in reward.items.iter().enumerate().skip(1) {
            if *item_id == 0 || !is_bag {
                continue;
            }
            let Some(item) = self.get_item(*item_id) else {
                continue;
            };
            if self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| crate::inventory::check_lore_conflict(&c.items.inv, &item))
            {
                conflict = true;
                if let Some(c) = self.cl(id) {
                    // RoF and later get the item named by the client from the string
                    c.message_string(WHITE, PICK_LORE);
                }
            }
            let inst = ItemInstance::create_base(item, *charges as i16, &mut self.items.serials);
            claim_inst.contents.insert((y - 1) as u8, inst);
        }
        if conflict {
            return;
        }
        Box::pin(self.put_item_in_inventory(id, slot, claim_inst.clone(), false)).await;
        self.send_item_packet(id, slot, &claim_inst, packet_type::TRADE);
    }

    /// `Handle_OP_KickPlayers`: KickPlayers_Struct {name[64], unknown, kick_expedition,
    /// kick_task, 2}. The expedition's leader removes everyone, a shared task member asks world.
    pub(crate) async fn handle_kick_players(&mut self, id: u16, d: &[u8]) {
        if d.len() < 70 {
            return;
        }
        if d[68] != 0 {
            self.dz_kick_players(id).await;
        } else if d[69] != 0
            && self
                .cl(id)
                .is_some_and(|c| c.tasks.active_shared_task.task_id != 0)
        {
            self.kick_players_shared_task(id);
        }
    }

    /// `Handle_OP_EvolveItem`: EvolveItemToggle {action, unknown, unique_id (8), percentage,
    /// activated}.
    pub(crate) async fn handle_evolve_item(&mut self, id: u16, d: &[u8]) {
        if d.len() != EVOLVE_TOGGLE_SIZE {
            log!(
                Error,
                "Received Handle_OP_EvolveItem packet. Expected size {EVOLVE_TOGGLE_SIZE}, received size {}.",
                d.len()
            );
            return;
        }
        let action = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let unique = u64::from_le_bytes(d[8..16].try_into().unwrap_or_default());
        let activated = u32::from_le_bytes([d[20], d[21], d[22], d[23]]);
        match action {
            EVOLVE_UPDATE_ITEMS => self.evolve_toggle(id, unique, activated != 0).await,
            EVOLVE_FINAL_RESULT => self.evolve_final_result(id, unique).await,
            crate::evolving_items::ACTION_TRANSFER_WINDOW_DETAILS => {
                self.send_evolve_xp_window_details(id, d).await
            }
            EVOLVE_TRANSFER_XP => self.do_evolve_transfer_xp(id, d).await,
            _ => {}
        }
    }

    /// `Client::DoEvolveItemToggle`
    async fn evolve_toggle(&mut self, id: u16, unique: u64, activated: bool) {
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        let db = self.db.clone();
        let found = async {
            let mut c = db.conn().await?;
            db.repo::<CharacterEvolvingItems>()
                .find_one(&mut c, unique)
                .await
        }
        .await;
        let Ok(mut row) = found else { return };
        // only for who holds the item (upstream takes any row): the row can still name the character that
        // traded it away or dropped it
        let held = self.entity.clients.get(&id).is_some_and(|c| {
            c.items.inv.top_items().any(|(_, i)| {
                i.evolving.id == unique || i.contents.values().any(|x| x.evolving.id == unique)
            })
        });
        if row.id == 0 || !held {
            return;
        }
        row.activated = u8::from(activated);
        if let Some(c) = self.cl(id) {
            // the copy with this unique id (upstream takes the first of the item id)
            let slot = c.items.inv.has_evolving_item(unique, 1, 0x3F);
            if let Some(i) = c.items.inv.get_mut(slot) {
                i.evolving.activated = activated;
            }
        }
        let saved = async {
            let mut c = db.conn().await?;
            db.repo::<CharacterEvolvingItems>()
                .replace_one(&mut c, &row)
                .await
        }
        .await;
        if saved.is_err() {
            log!(
                Error,
                "Evolving item {unique} of character {cid} was not saved"
            );
        }
        let mut p = vec![0u8; EVOLVE_TOGGLE_SIZE];
        p[0..4].copy_from_slice(&EVOLVE_UPDATE_ITEMS.to_le_bytes());
        p[8..16].copy_from_slice(&row.id.to_le_bytes());
        p[16..20].copy_from_slice(&(row.progression as u32).to_le_bytes());
        p[20..24].copy_from_slice(&u32::from(row.activated).to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_EvolveItem, p);
        }
    }

    /// `Client::DoEvolveItemDisplayFinalResult`: the item at 100% as an item link.
    async fn evolve_final_result(&mut self, id: u16, unique: u64) {
        let item_id = (unique & 0xFFFF_FFFF) as u32;
        if item_id == 0 {
            log!(Error, "Error - Item ID of final evolve item is blank.");
            return;
        }
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        let mut inst = ItemInstance::create_base(item, 0, &mut self.items.serials);
        inst.evolving.progression = 100.0;
        self.send_item_packet(id, 0, &inst, packet_type::VIEW_LINK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};

    fn fixture() -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn tpl(claim: u32, slot: u8, item: u32) -> VeteranRewardTemplates {
        VeteranRewardTemplates {
            claim_id: claim,
            name: format!("n{item}"),
            item_id: item,
            charges: 1,
            reward_slot: slot,
        }
    }

    #[test]
    fn veteran_templates_group_by_claim_and_cap_at_eight_items() {
        let mut rows = vec![tpl(1, 0, 10), tpl(1, 1, 11), tpl(2, 0, 20), tpl(0, 0, 99)];
        for s in 0..9 {
            rows.push(tpl(3, s, 30 + u32::from(s)));
        }
        let g = group_veteran_rewards(&rows);
        assert_eq!(g.len(), 3);
        assert_eq!(g[0].items.len(), 2);
        assert_eq!(g[1].claim_id, 2);
        assert_eq!(g[2].items.len(), 8);
    }

    #[test]
    fn the_rewards_packet_has_one_record_per_account_reward() {
        let all = group_veteran_rewards(&[tpl(1, 0, 10), tpl(1, 1, 11)]);
        let p = vet_rewards_packet(&[(1, 3), (7, 1)], &all);
        assert_eq!(p.len(), 2 * VET_REWARD_SIZE);
        assert_eq!(&p[4..8], &3u32.to_le_bytes());
        assert_eq!(&p[8..12], &2u32.to_le_bytes());
        // a claim with no template has no items
        assert_eq!(&p[VET_REWARD_SIZE + 8..VET_REWARD_SIZE + 12], &[0; 4]);
        // a name longer than the field is cut
        let long = VeteranRewardTemplates {
            name: "x".repeat(200),
            ..tpl(5, 0, 1)
        };
        let p = vet_rewards_packet(&[(5, 1)], &group_veteran_rewards(&[long]));
        assert_eq!(p[12 + 8 + 63], 0);
    }

    #[test]
    fn an_item_preview_is_as_big_as_the_cpp_makes_it() {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = 77;
        for (i, b) in b"Rusty Sword".iter().enumerate() {
            d.Name[i] = *b as i8;
        }
        let p = item_preview_packet(&d);
        assert_eq!(p.len(), 898 + 11);
        assert_eq!(&p[..16], &[48u8; 16]);
    }

    #[tokio::test]
    async fn hostile_sizes_answer_nothing() {
        let (mut s, a) = fixture();
        s.handle_item_preview(a, &[]).await;
        s.handle_item_preview(a, &[0; 79]).await;
        s.handle_item_preview(a, &[0xff; 80]).await;
        s.handle_vet_claim_request(a, &[]).await;
        s.handle_vet_claim_request(a, &[0; 75]).await;
        s.handle_kick_players(a, &[]).await;
        s.handle_kick_players(a, &[0xff; 69]).await;
        s.handle_kick_players(a, &[0; 72]).await;
        s.handle_evolve_item(a, &[]).await;
        s.handle_evolve_item(a, &[0; 23]).await;
        s.handle_evolve_item(a, &[0xff; 25]).await;
        // an unknown action, and a final result for item 0
        s.handle_evolve_item(a, &[9; 24]).await;
        let mut z = vec![0u8; 24];
        z[0] = 4;
        s.handle_evolve_item(a, &z).await;
        assert!(s.cl(a).unwrap().outbox.is_empty());
    }

    #[tokio::test]
    async fn a_claim_without_a_database_is_refused_with_a_reply() {
        let (mut s, a) = fixture();
        let mut d = vec![0u8; 76];
        d[64] = 5;
        s.handle_vet_claim_request(a, &d).await;
        let out = &s.cl(a).unwrap().outbox;
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, OP_VetClaimReply);
        assert_eq!(&out[0].1[72..76], &1u32.to_le_bytes());
        // the list request with no rewards says nothing
        s.cl(a).unwrap().outbox.clear();
        d[64..68].copy_from_slice(&u32::MAX.to_le_bytes());
        s.handle_vet_claim_request(a, &d).await;
        assert!(s.cl(a).unwrap().outbox.is_empty());
    }

    /// Of two copies of an item the toggled one is the one with the packet's unique id.
    #[tokio::test]
    async fn the_evolve_toggle_marks_the_item_of_the_unique_id() {
        use mysql_async::prelude::Queryable;
        crate::itest::with_scratch(&[("character_evolving_items", "1=0")], |db| async move {
            let (mut s, a) = fixture();
            s.db = db.clone();
            let mut c = db.conn().await.unwrap();
            c.query_drop(format!(
                "INSERT INTO {} (id, character_id, item_id) VALUES (2, 1, 77)",
                db.t("character_evolving_items")
            ))
            .await
            .unwrap();
            let item = crate::item_instance::test_item(77, |_| {});
            for (slot, unique) in [(23, 1), (24, 2)] {
                let mut i =
                    crate::item_instance::ItemInstance::new(item.clone(), 1, &mut s.items.serials);
                i.evolving.id = unique;
                s.cl(a).unwrap().items.inv.put_item(slot, i);
            }
            let mut d = vec![0u8; EVOLVE_TOGGLE_SIZE];
            d[0..4].copy_from_slice(&EVOLVE_UPDATE_ITEMS.to_le_bytes());
            d[8..16].copy_from_slice(&2u64.to_le_bytes());
            d[20] = 1;
            s.handle_evolve_item(a, &d).await;
            let inv = &s.cl(a).unwrap().items.inv;
            let on = |slot| inv.get(slot).unwrap().evolving.activated;
            assert_eq!((on(23), on(24)), (false, true));
        })
        .await;
    }
}
