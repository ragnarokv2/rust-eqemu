//! NPC merchants (zone/client_packet.cpp, zone/zone.cpp, zone/client_process.cpp, zone/client.cpp):
//! merchant lists (merchantlist + temporary merchantlist_temp), OP_ShopRequest, OP_ShopPlayerBuy,
//! OP_ShopPlayerSell, OP_ShopEnd, price math with charisma and faction modifiers, and money helpers.

use std::collections::HashMap;
use std::sync::Arc;

use eq_db_repos::tables::merchantlist::Merchantlist;
use eq_db_repos::tables::merchantlist_temp::MerchantlistTemp;
use eq_rof2::consts::rof2::invtype::MERCHANT_SIZE;
use eq_rof2::ops::*;

use crate::chat::clean_mob_name;
use crate::client::Client;
use crate::db::ok;
use crate::inventory::{Save, USE_NPC_RANGE2, chat_color, check_lore_conflict, packet_type};
use crate::inventory_profile::{INVALID_INDEX, invslot};
use crate::item_data::ItemDataExt;
use crate::item_instance::ItemInstance;
use crate::pod;
use crate::rules::Rules;
use crate::structs::emu::PlayerProfile_Struct;
use crate::worldserver::Deferred;
use crate::writer::Mark;
use crate::{Server, log};

// string_ids.h
const WONT_SELL_RACE1: u32 = 1154;
const WONT_SELL_CLASS1: u32 = 1155;
const WONT_SELL_NONSTDRACE1: u32 = 1160;
const WONT_SELL_RACE2: u32 = 1161;
const WONT_SELL_RACE3: u32 = 1162;
const WONT_SELL_RACE4: u32 = 1163;
const WONT_SELL_NONSTDRACE2: u32 = 1164;
const WONT_SELL_NONSTDRACE3: u32 = 1165;
const WONT_SELL_DEEDS1: u32 = 1166;

pub(crate) const SELL_HOLDS_ITEMS: &str =
    "Take out the augments or the bag's contents before selling that.";

/// string ids (zone/string_ids.h)
pub const MERCHANT_BUSY: u32 = 1143;
pub const ALREADY_SOLD: u32 = 1376;
pub const DUPE_LORE_MERCHANT: u32 = 1573;

/// Merchant actions (common/eq_packet_structs.h MerchantActions)
pub const MERCHANT_CLOSE: u32 = 0;
pub const MERCHANT_OPEN: u32 = 1;

/// Tabs to display (MerchantClick_Struct tab_display)
pub const TAB_SELL_BUY: i32 = 1;
pub const TAB_PARCEL: i32 = 4;
pub const TAB_SELL_BUY_PARCEL: i32 = TAB_SELL_BUY | TAB_PARCEL;

/// MerchantClick_Struct (common/eq_packet_structs.h, 24 bytes)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MerchantClick_Struct {
    pub npc_id: u32,
    pub player_id: u32,
    pub command: u32,
    pub rate: f32,
    pub tab_display: i32,
    pub unknown020: i32,
}
pod::pod!(MerchantClick_Struct {
    npc_id,
    player_id,
    command,
    rate,
    tab_display,
    unknown020
});

const _: () = {
    assert!(core::mem::size_of::<MerchantClick_Struct>() == 24);
    assert!(core::mem::offset_of!(MerchantClick_Struct, npc_id) == 0);
    assert!(core::mem::offset_of!(MerchantClick_Struct, player_id) == 4);
    assert!(core::mem::offset_of!(MerchantClick_Struct, command) == 8);
    assert!(core::mem::offset_of!(MerchantClick_Struct, rate) == 12);
    assert!(core::mem::offset_of!(MerchantClick_Struct, tab_display) == 16);
    assert!(core::mem::offset_of!(MerchantClick_Struct, unknown020) == 20);
};

/// Merchant_Sell_Struct (common/eq_packet_structs.h, 24 bytes)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Merchant_Sell_Struct {
    pub npcid: u32,
    pub playerid: u32,
    pub itemslot: u32,
    pub unknown12: u32,
    pub quantity: u32,
    pub price: u32,
}
pod::pod!(Merchant_Sell_Struct {
    npcid,
    playerid,
    itemslot,
    unknown12,
    quantity,
    price
});

const _: () = {
    assert!(core::mem::size_of::<Merchant_Sell_Struct>() == 24);
    assert!(core::mem::offset_of!(Merchant_Sell_Struct, npcid) == 0);
    assert!(core::mem::offset_of!(Merchant_Sell_Struct, playerid) == 4);
    assert!(core::mem::offset_of!(Merchant_Sell_Struct, itemslot) == 8);
    assert!(core::mem::offset_of!(Merchant_Sell_Struct, unknown12) == 12);
    assert!(core::mem::offset_of!(Merchant_Sell_Struct, quantity) == 16);
    assert!(core::mem::offset_of!(Merchant_Sell_Struct, price) == 20);
};

/// Merchant_Purchase_Struct (common/eq_packet_structs.h, 16 bytes)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Merchant_Purchase_Struct {
    pub npcid: u32,
    pub itemslot: u32,
    pub quantity: u32,
    pub price: u32,
}
pod::pod!(Merchant_Purchase_Struct {
    npcid,
    itemslot,
    quantity,
    price
});

const _: () = {
    assert!(core::mem::size_of::<Merchant_Purchase_Struct>() == 16);
    assert!(core::mem::offset_of!(Merchant_Purchase_Struct, npcid) == 0);
    assert!(core::mem::offset_of!(Merchant_Purchase_Struct, itemslot) == 4);
    assert!(core::mem::offset_of!(Merchant_Purchase_Struct, quantity) == 8);
    assert!(core::mem::offset_of!(Merchant_Purchase_Struct, price) == 12);
};

/// Merchant_DelItem_Struct (common/eq_packet_structs.h, 16 bytes)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Merchant_DelItem_Struct {
    pub npcid: u32,
    pub playerid: u32,
    pub itemslot: u32,
    pub unknown012: u32,
}
pod::pod!(Merchant_DelItem_Struct {
    npcid,
    playerid,
    itemslot,
    unknown012
});

const _: () = {
    assert!(core::mem::size_of::<Merchant_DelItem_Struct>() == 16);
    assert!(core::mem::offset_of!(Merchant_DelItem_Struct, npcid) == 0);
    assert!(core::mem::offset_of!(Merchant_DelItem_Struct, playerid) == 4);
    assert!(core::mem::offset_of!(Merchant_DelItem_Struct, itemslot) == 8);
    assert!(core::mem::offset_of!(Merchant_DelItem_Struct, unknown012) == 12);
};

/// MoneyUpdate_Struct (common/eq_packet_structs.h, 16 bytes)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoneyUpdate_Struct {
    pub platinum: i32,
    pub gold: i32,
    pub silver: i32,
    pub copper: i32,
}
pod::pod!(MoneyUpdate_Struct {
    platinum,
    gold,
    silver,
    copper
});

const _: () = {
    assert!(core::mem::size_of::<MoneyUpdate_Struct>() == 16);
    assert!(core::mem::offset_of!(MoneyUpdate_Struct, platinum) == 0);
    assert!(core::mem::offset_of!(MoneyUpdate_Struct, gold) == 4);
    assert!(core::mem::offset_of!(MoneyUpdate_Struct, silver) == 8);
    assert!(core::mem::offset_of!(MoneyUpdate_Struct, copper) == 12);
};

fn exact<T: pod::Pod>(d: &[u8]) -> Option<T> {
    (d.len() == size_of::<T>()).then(|| pod::read(d)).flatten()
}

/// One entry of a permanent merchant list (`merchantlist` table).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MerchantEntry {
    pub merchant_id: u32,
    pub slot: u32,
    pub item: u32,
    pub faction_required: i16,
    pub level_required: u8,
    pub min_status: u8,
    pub max_status: u8,
    pub alt_currency_cost: u16,
    pub classes_required: u32,
    pub probability: u8,
    pub bucket_name: String,
    pub bucket_value: String,
    pub bucket_comparison: u8,
}

impl From<&Merchantlist> for MerchantEntry {
    fn from(m: &Merchantlist) -> Self {
        Self {
            merchant_id: m.merchantid as u32,
            slot: m.slot,
            item: m.item as u32,
            faction_required: m.faction_required,
            level_required: m.level_required,
            min_status: m.min_status,
            max_status: m.max_status,
            alt_currency_cost: m.alt_currency_cost,
            classes_required: m.classes_required as u32,
            probability: m.probability as u8,
            bucket_name: m.bucket_name.clone(),
            bucket_value: m.bucket_value.clone(),
            bucket_comparison: m.bucket_comparison,
        }
    }
}

/// One entry of a temporary merchant list (`merchantlist_temp` table).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TempMerchantEntry {
    pub npcid: u32,
    pub slot: u32,
    pub item: u32,
    pub charges: u32,
    pub origslot: u32,
}

impl From<&MerchantlistTemp> for TempMerchantEntry {
    fn from(t: &MerchantlistTemp) -> Self {
        Self {
            npcid: t.npcid,
            slot: t.slot,
            item: t.itemid,
            charges: t.charges,
            origslot: t.slot,
        }
    }
}

/// The zone server's merchant data (zone.h merchanttable and tmpmerchanttable).
#[derive(Clone, Debug, Default)]
pub struct Merchants {
    pub permanent: HashMap<u32, Vec<MerchantEntry>>,
    pub temporary: HashMap<u32, Vec<TempMerchantEntry>>,
}

impl Merchants {
    pub fn add_permanent(&mut self, row: Merchantlist) {
        let entry = MerchantEntry::from(&row);
        let list = self.permanent.entry(entry.merchant_id).or_default();
        if !list
            .iter()
            .any(|m| m.item == entry.item && m.slot == entry.slot)
        {
            list.push(entry);
        }
    }

    pub fn add_temporary(&mut self, row: MerchantlistTemp) {
        let entry = TempMerchantEntry::from(&row);
        let list = self.temporary.entry(entry.npcid).or_default();
        if !list.iter().any(|t| t.origslot == entry.origslot) {
            list.push(entry);
        }
    }

    pub fn is_permanent_item(&self, merchant_id: u32, item_id: u32) -> bool {
        self.permanent
            .get(&merchant_id)
            .is_some_and(|list| list.iter().any(|m| m.item == item_id))
    }

    pub fn temp_slot_start(&self, merchant_id: u32) -> u32 {
        let max_perm = self
            .permanent
            .get(&merchant_id)
            .and_then(|l| l.iter().map(|m| m.slot).max())
            .unwrap_or(0);
        max_perm + 1
    }

    pub fn get_temp_quantity(&self, npcid: u32, slot: u32) -> u32 {
        self.temporary
            .get(&npcid)
            .and_then(|list| list.iter().find(|t| t.slot == slot))
            .map_or(0, |t| t.charges)
    }
}

// -------------------------------------------------------------------------
// Price calculations (Client::CalcPriceMod, CalcNewPriceMod, CalcClassicPriceMod)
// -------------------------------------------------------------------------

/// Client::CalcNewPriceMod (zone/client.cpp:4239).
pub fn calc_new_price_mod(cha: i32, faction_level: i32, reverse: bool, rules: &Rules) -> f32 {
    let mut chaformula = 0.0f32;
    let cha_bonus_mod = rules.r("Merchant:ChaBonusMod");
    let price_bonus_pct = rules.i("Merchant:PriceBonusPct") as f32;
    let cha_penalty_mod = rules.r("Merchant:ChaPenaltyMod");
    let price_penalty_pct = rules.i("Merchant:PricePenaltyPct") as f32;

    if faction_level >= 6 {
        // Apprehensive or worse (>= 6)
        if cha > 103 {
            chaformula = (cha - 103) as f32 * ((-cha_bonus_mod / 100.0) * price_bonus_pct);
            if chaformula < -price_bonus_pct {
                chaformula = -price_bonus_pct;
            }
        } else if cha < 103 {
            chaformula = (103 - cha) as f32 * ((cha_penalty_mod / 100.0) * price_penalty_pct);
            if chaformula > price_penalty_pct {
                chaformula = price_penalty_pct;
            }
        }
    }
    if faction_level <= 5 {
        // Indifferent or better (<= 5)
        if cha > 75 {
            chaformula = (cha - 75) as f32 * ((-cha_bonus_mod / 100.0) * price_bonus_pct);
            if chaformula < -price_bonus_pct {
                chaformula = -price_bonus_pct;
            }
        } else if cha < 75 {
            chaformula = (75 - cha) as f32 * ((cha_penalty_mod / 100.0) * price_penalty_pct);
            if chaformula > price_penalty_pct {
                chaformula = price_penalty_pct;
            }
        }
    }

    if reverse {
        chaformula *= -1.0;
    }
    chaformula /= 100.0;
    chaformula += 1.0;
    chaformula
}

/// Client::CalcClassicPriceMod (zone/client.cpp:4163).
pub fn calc_classic_price_mod(cha: i32, faction_level: i32, greed: u8, reverse: bool) -> f32 {
    let mut cha = cha as f32;
    if faction_level <= 4 {
        // Amiable or better
        cha += 11.0;
    }
    let greed = greed as f32;
    let mut price_multiplier: f32;
    if faction_level <= 5 {
        // Indifferent or better
        if cha > 75.0 {
            if greed > 0.0 {
                // (a double expression, rounded to float once: the literals are doubles in the C++)
                let denom = 1.0 + (f64::from(cha) / 135.1495).powf(1.001983);
                price_multiplier = (-0.2487768 + (1.599635 + 0.2487768) / denom) as f32;
                price_multiplier += (greed + 25.0) / 100.0;
                price_multiplier = 1.0 / price_multiplier;
            } else {
                price_multiplier = 1.0 - ((115.0 - cha) * 0.004);
            }
        } else if cha > 60.0 {
            price_multiplier = 1.0 / (1.25 + (greed / 100.0));
        } else {
            price_multiplier = 1.0 / ((1.0 - (cha - 120.0) / 220.0) + (greed / 100.0));
        }
    } else {
        // Apprehensive or worse
        if cha > 75.0 {
            if greed > 0.0 {
                let denom = f64::from(1.0 + (cha / 135.0));
                price_multiplier = (-0.25 + (1.823662 + 0.25) / denom) as f32;
                price_multiplier += (greed + 25.0) / 100.0;
                price_multiplier = 1.0 / price_multiplier;
            } else {
                price_multiplier = (100.0 - (145.0 - cha) / 2.8) / 100.0;
            }
        } else if cha > 60.0 {
            price_multiplier = 1.0 / (1.4 + greed / 100.0);
        } else {
            price_multiplier = (1.0
                / ((1.0 + (143.574 - f64::from(cha)) / 196.434) + f64::from(greed / 100.0)))
                as f32;
        }
    }

    let max_result = (1.0f64 / 1.05) as f32;
    if price_multiplier > max_result {
        price_multiplier = max_result;
    }
    if !reverse {
        price_multiplier = 1.0 / price_multiplier;
    }
    price_multiplier
}

/// Client::CalcPriceMod (zone/client.cpp:4285).
pub fn calc_price_mod(
    cha: i32,
    faction_level: i32,
    greed: u8,
    reverse: bool,
    rules: &Rules,
) -> f32 {
    if rules.b("Merchant:UseClassicPriceMod") {
        calc_classic_price_mod(cha, faction_level, greed, reverse)
    } else {
        calc_new_price_mod(cha, faction_level, reverse, rules)
    }
}

/// Price formula on player purchase (client_packet.cpp:14233).
pub fn calc_buy_price(
    item_price: u32,
    sell_rate: f32,
    quantity: u32,
    max_charges: i16,
    price_mod: f32,
    rules: &Rules,
) -> u32 {
    // `int single_price`: every step truncates to an integer
    let mut single_price = (item_price as f32 * sell_rate) as i32;
    if !rules.b("Merchant:UseClassicPriceMod") {
        single_price = (single_price as f32 * rules.r("Merchant:SellCostMod")) as i32;
    }
    if rules.b("Merchant:UsePriceMod") {
        single_price = (single_price as f32 * price_mod) as i32;
    }
    let single = single_price.max(0) as u32;
    if max_charges > 1 {
        single
    } else {
        single.saturating_mul(quantity)
    }
}

/// Price formula on player sell (client_packet.cpp:14436).
pub fn calc_sell_price(item_price: u32, cost_quantity: u32, price_mod: f32, rules: &Rules) -> u32 {
    let mut price = 0u32;
    if rules.b("Merchant:UsePriceMod") {
        for i in 1..=cost_quantity {
            // `uint32 price`: truncated after the price modifier and the cost modifier; the C++ `price += 0.5` that
            // follows is truncated away too
            price = (item_price.saturating_mul(i) as f32 * price_mod) as u32;
            if !rules.b("Merchant:UseClassicPriceMod") {
                price = (price as f32 * rules.r("Merchant:BuyCostMod")) as u32;
            }
            if price > 4_000_000_000 {
                break;
            }
        }
    } else {
        for i in 1..=cost_quantity {
            price = ((item_price.saturating_mul(i) as f32) * rules.r("Merchant:BuyCostMod") + 0.5)
                as u32;
            if price > 4_000_000_000 {
                break;
            }
        }
    }
    price
}

// -------------------------------------------------------------------------
// Client money helpers (client.cpp TakeMoneyFromPP, AddMoneyToPP, etc.)
// -------------------------------------------------------------------------

impl Client {
    /// Client::GetCarriedMoney (total in copper).
    pub fn get_carried_money(&self) -> u64 {
        self.pp.copper.max(0) as u64
            + (self.pp.silver.max(0) as u64 * 10)
            + (self.pp.gold.max(0) as u64 * 100)
            + (self.pp.platinum.max(0) as u64 * 1000)
    }

    /// Client::SendMoneyUpdate (zone/client.cpp:2975).
    pub fn send_money_update(&mut self) {
        let mus = MoneyUpdate_Struct {
            platinum: self.pp.platinum,
            gold: self.pp.gold,
            silver: self.pp.silver,
            copper: self.pp.copper,
        };
        self.queue(OP_MoneyUpdate, pod::to_vec(&mus));
    }

    /// Client::TakeMoneyFromPP (zone/client.cpp:2773).
    pub fn take_money_from_pp(&mut self, mut copper: u64, update_client: bool) -> bool {
        let mut player_copper = self.pp.copper as i64;
        let mut silver = self.pp.silver as i64 * 10;
        let mut gold = self.pp.gold as i64 * 100;
        let mut platinum = self.pp.platinum as i64 * 1000;

        let client_total = player_copper + silver + gold + platinum;
        if client_total < copper as i64 {
            return false;
        }

        // as the C++ counts it (a script may ask for any amount)
        player_copper = player_copper.wrapping_sub(copper as i64);
        if player_copper <= 0 {
            copper = player_copper.unsigned_abs();
            self.pp.copper = 0;
        } else {
            self.pp.copper = player_copper as i32;
            if update_client {
                self.send_money_update();
            }
            return true;
        }

        silver -= copper as i64;
        if silver <= 0 {
            copper = silver.unsigned_abs();
            self.pp.silver = 0;
        } else {
            self.pp.silver = (silver / 10) as i32;
            self.pp.copper += (silver - (self.pp.silver as i64 * 10)) as i32;
            if update_client {
                self.send_money_update();
            }
            return true;
        }

        gold -= copper as i64;
        if gold <= 0 {
            copper = gold.unsigned_abs();
            self.pp.gold = 0;
        } else {
            self.pp.gold = (gold / 100) as i32;
            let silver_test = (gold - (self.pp.gold as i64 * 100)) / 10;
            self.pp.silver += silver_test as i32;
            let copper_test = gold - (self.pp.gold as i64 * 100 + silver_test * 10);
            self.pp.copper += copper_test as i32;
            if update_client {
                self.send_money_update();
            }
            return true;
        }

        platinum -= copper as i64;
        self.pp.platinum = (platinum / 1000) as i32;
        let gold_test = (platinum - (self.pp.platinum as i64 * 1000)) / 100;
        self.pp.gold += gold_test as i32;
        let silver_test = (platinum - (self.pp.platinum as i64 * 1000 + gold_test * 100)) / 10;
        self.pp.silver += silver_test as i32;
        let copper_test =
            platinum - (self.pp.platinum as i64 * 1000 + gold_test * 100 + silver_test * 10);
        self.pp.copper += copper_test as i32;

        if update_client {
            self.send_money_update();
        }
        true
    }

    /// How `copper` would be added to the purse: the platinum, gold, silver and copper to add (what a
    /// denomination cannot take overflows into the smaller ones) and the copper value that fits nowhere.
    fn money_plan(&self, copper: u64) -> ([u64; 4], u64) {
        let have = [
            self.pp.platinum,
            self.pp.gold,
            self.pp.silver,
            self.pp.copper,
        ];
        let value = [1000u64, 100, 10, 1];
        let (mut left, mut give) = (copper, [0u64; 4]);
        for i in 0..4 {
            let room = (i32::MAX as u64).saturating_sub(i64::from(have[i]).max(0) as u64);
            give[i] = (left / value[i]).min(room);
            left -= give[i] * value[i];
        }
        (give, left)
    }

    /// Can all of `copper` be added to the purse (no denomination would saturate and lose coin)?
    pub fn money_fits(&self, copper: u64) -> bool {
        self.money_plan(copper).1 == 0
    }

    /// `add_money_to_pp` of as much as the purse takes; the copper value that did not fit is returned (to
    /// be paid some other way), never silently dropped.
    pub fn add_money_what_fits(&mut self, copper: u64, update_client: bool) -> u64 {
        let (give, unpaid) = self.money_plan(copper);
        self.pp.platinum += give[0] as i32;
        self.pp.gold += give[1] as i32;
        self.pp.silver += give[2] as i32;
        self.pp.copper += give[3] as i32;
        if update_client {
            self.send_money_update();
        }
        unpaid
    }

    /// Client::AddMoneyToPP (zone/client.cpp:2864).
    pub fn add_money_to_pp(&mut self, copper: u64, update_client: bool) {
        add_copper(&mut self.pp, copper);
        if update_client {
            self.send_money_update();
        }
    }
}

/// `Client::AddMoneyToPP` on a profile: `copper` in the largest coins.
pub(crate) fn add_copper(pp: &mut PlayerProfile_Struct, mut copper: u64) {
    let plat = copper / 1000;
    pp.platinum = pp
        .platinum
        .saturating_add(i32::try_from(plat).unwrap_or(i32::MAX));
    copper -= plat * 1000;

    let gold = copper / 100;
    pp.gold = pp
        .gold
        .saturating_add(i32::try_from(gold).unwrap_or(i32::MAX));
    copper -= gold * 100;

    let silver = copper / 10;
    pp.silver = pp
        .silver
        .saturating_add(i32::try_from(silver).unwrap_or(i32::MAX));
    copper -= silver * 10;

    pp.copper = pp.copper.saturating_add(copper as i32);
}

/// A sale or a purchase whose transaction is queued: what the character's next save needs to know of it.
#[derive(Clone)]
pub struct PendingSale {
    key: u64,
    pub(crate) mark: Mark,
    pub(crate) price: u32,
    /// a purchase: the price has left the purse already, and goes back when it was not stored
    pub(crate) bought: bool,
}

/// What is left of a sale once its transaction is over (`finish_sale`).
pub struct Sale {
    id: u16,
    key: u64,
    char_id: u32,
    npc_id: u16,
    npc_type_id: u32,
    merchant_id: u32,
    keeps_sold_items: bool,
    /// the item as it was before the sale
    inst: ItemInstance,
    slot: i16,
    /// charges taken off a stack that stays; 0: the whole item went
    del_qty: i16,
    quantity: u32,
    actual_qty: u32,
    price: u32,
}

// -------------------------------------------------------------------------
// Server merchant methods
// -------------------------------------------------------------------------

impl Server {
    /// `Client::CalcPriceMod(other, reverse)` for the merchant NPC `npc` (an entity id): `GetFactionLevel` of the
    /// NPC's primary faction (the alliance and item faction bonuses, feign, invisibility, pets), `GetCHA()` and the
    /// NPC's greed (`CalcClassicPriceMod`). Before, the base charisma, the personal faction alone and no greed.
    pub fn get_client_price_mod(&self, id: u16, npc: u16, reverse: bool) -> f32 {
        let Some(cl) = self.entity.clients.get(&id) else {
            return 1.0;
        };
        let Some(n) = self.entity.npcs.get(&npc) else {
            // other == nullptr: CalcNewPriceMod gives 1.0, CalcClassicPriceMod its 0.8 start
            return if self.rules.b("Merchant:UseClassicPriceMod") {
                0.8
            } else {
                1.0
            };
        };
        let primary_faction = self.primary_faction_of(npc);
        // CalcNewPriceMod looks at GetFactionRace(), CalcClassicPriceMod at GetRace()
        let race = if self.rules.b("Merchant:UseClassicPriceMod") {
            u32::from(cl.race)
        } else {
            crate::faction::faction_race(cl)
        };
        let faction_level = self.lua_faction_level(
            id,
            eq_quest_lua::FactionArgs {
                char_id: cl.character_id,
                race,
                class: u32::from(cl.class_),
                deity: cl.deity,
                faction: primary_faction,
                npc: Some(u32::from(npc)),
            },
        );
        let cha = self.lua_client_stat(id, 6);
        calc_price_mod(cha, faction_level, n.npc_type.greed, reverse, &self.rules)
    }

    /// Client::SendMerchantEnd (zone/client.cpp:13276).
    pub async fn send_merchant_end(&mut self, id: u16) {
        if let Some(cl) = self.entity.clients.get_mut(&id) {
            cl.merchant_session_entity_id = 0;
        }
        if self.rules.b("Parcel:EnableParcelMerchants") {
            self.do_parcel_cancel(id).await;
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                cl.parcel.engaged = false;
            }
        }
        if let Some(cl) = self.entity.clients.get_mut(&id) {
            cl.queue(OP_ShopEndConfirm, vec![]);
        }
    }

    /// Client::Handle_OP_ShopEnd (zone/client_packet.cpp:14121).
    pub async fn handle_shop_end(&mut self, id: u16, _d: &[u8]) {
        self.send_merchant_end(id).await;
    }

    /// Client::MerchantRejectMessage: the merchant says why it will not deal with you, by what
    /// weighs most in the faction: your own standing or the faction's deity, class or race modifier.
    pub(crate) fn merchant_reject_message(&mut self, id: u16, merchant: u16, primary_faction: i32) {
        let Some(cl) = self.entity.clients.get(&id) else {
            return;
        };
        let (class, race, deity) = (cl.class_, crate::faction::faction_race(cl) as u16, cl.deity);
        // the race line and its argument are GetRace(), the mods GetFactionRace()'s
        let own_race = cl.race;
        let standing = cl
            .combat
            .factions
            .get(&primary_faction)
            .copied()
            .unwrap_or(0);
        // GetFactionData fails (no mods, standing 0) without a faction
        let mods = if primary_faction > 0 {
            self.rules.f().faction_data(
                self.combat_data.factions.get(&primary_faction),
                u32::from(class),
                u32::from(race),
                deity,
            )
        } else {
            None
        };
        let (tmp, fm) = match &mods {
            Some(m) => (standing, *m),
            None => (0, Default::default()),
        };
        let lowest = tmp.min(fm.deity_mod).min(fm.class_mod.min(fm.race_mod));
        let Some(z) = self.zone.as_mut() else { return };
        let mut roll = |a: i32, b: i32| z.spawns.random.int(a, b);
        let (string_id, args): (u32, Vec<Vec<u8>>) = if primary_faction <= 0 || lowest == tmp {
            (WONT_SELL_DEEDS1 + roll(0, 5) as u32, vec![])
        } else if lowest == fm.race_mod {
            if !crate::npc::is_player_race(own_race) {
                let ids = [
                    WONT_SELL_NONSTDRACE1,
                    WONT_SELL_NONSTDRACE2,
                    WONT_SELL_NONSTDRACE3,
                ];
                (ids[(roll(1, 3) - 1) as usize], vec![])
            } else {
                let ids = [
                    WONT_SELL_RACE1,
                    WONT_SELL_RACE2,
                    WONT_SELL_RACE3,
                    WONT_SELL_RACE4,
                ];
                (
                    ids[(roll(1, 4) - 1) as usize],
                    vec![own_race.to_string().into_bytes()],
                )
            }
        } else if lowest == fm.class_mod {
            (
                WONT_SELL_CLASS1 + roll(0, 4) as u32,
                vec![class.to_string().into_bytes()],
            )
        } else {
            // deity: two plain texts
            (WONT_SELL_DEEDS1 + roll(0, 1) as u32, vec![])
        };
        self.pet_say_close(merchant, string_id, &args);
    }

    /// Client::Handle_OP_ShopRequest (zone/client_packet.cpp:14589).
    pub async fn handle_shop_request(&mut self, id: u16, d: &[u8]) {
        let Some(mc) = exact::<MerchantClick_Struct>(d) else {
            log!(
                Merchants,
                "OP_ShopRequest from [{id}] ignored: wrong size {} (expected {})",
                d.len(),
                std::mem::size_of::<MerchantClick_Struct>()
            );
            return;
        };

        let (npc_class, merchant_id, is_parcel, npc_pos, npc_type_id, is_engaged) = {
            let Some(npc) = self
                .entity
                .npcs
                .get(&(u16::try_from(mc.npc_id).unwrap_or(u16::MAX)))
            else {
                log!(
                    Merchants,
                    "OP_ShopRequest from [{id}] ignored: no NPC with entity id [{}]",
                    { mc.npc_id }
                );
                return;
            };
            (
                npc.class_,
                npc.npc_type.merchanttype,
                npc.npc_type.is_parcel_merchant,
                npc.position,
                npc.npc_type.npc_id,
                npc.combat.hate.target().is_some(),
            )
        };

        // Must be merchant class
        if npc_class != 41 {
            log!(
                Merchants,
                "OP_ShopRequest from [{id}] ignored: NPC [{}] is class [{npc_class}], not a merchant",
                { mc.npc_id }
            );
            return;
        }

        // Distance check (USE_NPC_RANGE2 = 200 * 200)
        let in_range = {
            let Some(cl) = self.entity.clients.get(&id) else {
                return;
            };
            let dx = cl.position[0] - npc_pos[0];
            let dy = cl.position[1] - npc_pos[1];
            let dz = cl.position[2] - npc_pos[2];
            dx * dx + dy * dy + dz * dz <= USE_NPC_RANGE2
        };
        if !in_range {
            log!(
                Merchants,
                "OP_ShopRequest from [{id}] ignored: merchant [{}] is out of range",
                { mc.npc_id }
            );
            return;
        }

        let tabs_to_display = if is_parcel {
            TAB_SELL_BUY_PARCEL
        } else {
            TAB_SELL_BUY
        };

        let mut action = MERCHANT_OPEN;
        if merchant_id == 0 {
            let mco = MerchantClick_Struct {
                npc_id: mc.npc_id,
                player_id: 0,
                command: MERCHANT_OPEN,
                rate: 1.0,
                tab_display: tabs_to_display,
                unknown020: 0,
            };
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                cl.queue(OP_ShopRequest, pod::to_vec(&mco));
            }
            return;
        }

        if is_engaged {
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                cl.message_string(chat_color::WHITE, MERCHANT_BUSY);
            }
            action = MERCHANT_CLOSE;
        }

        // `GetFeigned() || IsInvisible()`: IsInvisible() without a mob is always false (mob.cpp:701)
        if self.is_feigned(id) {
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                cl.message(chat_color::WHITE, "You cannot use a merchant right now.");
            }
            action = MERCHANT_CLOSE;
        }

        // Faction check: the same GetFactionLevel as /con, but with GetRace() (client_packet.cpp)
        let npc_u16 = u16::try_from(mc.npc_id).unwrap_or(u16::MAX);
        let primary_faction = self.primary_faction_of(npc_u16);
        let Some(race) = self.entity.clients.get(&id).map(|c| u32::from(c.race)) else {
            return;
        };
        let faction_level = self.client_faction_toward(id, npc_u16, race);

        if faction_level >= 7 {
            // Dubious or worse (7, 8, 9)
            self.merchant_reject_message(id, npc_u16, primary_faction);
            action = MERCHANT_CLOSE;
        }

        // tmp->Charmed()
        if self
            .entity
            .npcs
            .get(&(u16::try_from(mc.npc_id).unwrap_or(u16::MAX)))
            .is_some_and(|n| {
                n.pet.as_ref().map(|p| p.pet_type).or(n.loose_pet_type)
                    == Some(crate::pets::pet_type::CHARMED)
            })
        {
            action = MERCHANT_CLOSE;
        }

        // a closed shop (NPC::MerchantCloseShop): the merchant says so and the window closes
        let open = self
            .entity
            .npcs
            .get(&(u16::try_from(mc.npc_id).unwrap_or(u16::MAX)))
            .is_none_or(|n| n.merchant_open);
        if !open {
            // MERCHANT_CLOSED_ONE..THREE
            let sid = 1199 + self.zone.as_mut().map_or(0, |z| z.spawns.random.int(0, 2)) as u32;
            self.pet_say_close(u16::try_from(mc.npc_id).unwrap_or(u16::MAX), sid, &[]);
            action = MERCHANT_CLOSE;
        }

        let buy_cost_mod = if !self.rules.b("Merchant:UseClassicPriceMod") {
            self.rules.r("Merchant:BuyCostMod")
        } else {
            1.0
        };
        // a window that opens asks the price mods again
        if let Some(cl) = self.entity.clients.get_mut(&id) {
            cl.merchant_mods = None;
        }
        let price_mod = self.client_price_mod(id, mc.npc_id as u16, true);
        let rate = if self.rules.b("Merchant:UsePriceMod") {
            1.0 / (buy_cost_mod * price_mod)
        } else {
            1.0 / buy_cost_mod
        };

        let mco = MerchantClick_Struct {
            npc_id: mc.npc_id,
            player_id: 0,
            command: action,
            rate,
            tab_display: tabs_to_display,
            unknown020: 0,
        };
        if let Some(cl) = self.entity.clients.get_mut(&id) {
            cl.queue(OP_ShopRequest, pod::to_vec(&mco));
        }

        if action == MERCHANT_OPEN {
            self.bulk_send_merchant_inventory(id, merchant_id, npc_type_id)
                .await;
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                cl.merchant_session_entity_id = mc.npc_id;
            }
            if tabs_to_display == TAB_SELL_BUY_PARCEL {
                self.send_bulk_parcels(id).await;
            }
            // EVENT_MERCHANT_OPEN: the merchant is `e.other`
            if self
                .quests
                .as_ref()
                .is_some_and(|q| q.event_mentioned("merchant_open"))
            {
                self.quest_event_player_with(
                    crate::quest::Event::MerchantOpen,
                    id,
                    "",
                    None,
                    Some(eq_quest_lua::EntRef::npc(mc.npc_id)),
                );
            }
        }
    }

    /// EVENT_MERCHANT_BUY / EVENT_MERCHANT_SELL: `[npc type, merchant type, item, quantity, price]`.
    pub(crate) fn quest_merchant_trade(
        &mut self,
        id: u16,
        event: crate::quest::Event,
        f: [u32; 5],
    ) {
        if self.quest_player_has_sub(event) {
            let data = format!("{} {} {} {} {}", f[0], f[1], f[2], f[3], f[4]);
            self.quest_event_player(event, id, &data);
        }
    }

    /// EVENT_MERCHANT_PRESELL before a sale of the item in `slot`: true when a script answered -1 (cancel).
    pub(crate) fn quest_merchant_presell(
        &mut self,
        id: u16,
        npc: u16,
        slot: u32,
        inst: &crate::item_instance::ItemInstance,
    ) -> bool {
        let event = crate::quest::Event::MerchantPresell;
        if !self.quest_player_has_sub(event) {
            return false;
        }
        let data = format!("{slot} {} {}", { inst.item.ID }, { inst.item.ItemType });
        let r = self.quest_event_player_with(
            event,
            id,
            &data,
            Some(crate::item_scripts::item_info(inst)),
            Some(eq_quest_lua::EntRef::npc(u32::from(npc))),
        );
        r == -1
    }

    /// Client::BulkSendMerchantInventory (zone/client_process.cpp:839).
    pub async fn bulk_send_merchant_inventory(&mut self, id: u16, merchant_id: u32, npcid: u32) {
        if !self.merchants.permanent.contains_key(&merchant_id) {
            self.load_new_merchant_data(merchant_id).await;
        }
        if !self.merchants.temporary.contains_key(&npcid) {
            self.load_new_temp_merchant_data(npcid).await;
        }

        let perm_list = self
            .merchants
            .permanent
            .get(&merchant_id)
            .cloned()
            .unwrap_or_default();
        // `if (merchant_list.empty()) return;` after the reload (client_process.cpp:844-850): no temp items either
        if perm_list.is_empty() {
            return;
        }
        let temp_list = self
            .merchants
            .temporary
            .get(&npcid)
            .cloned()
            .unwrap_or_default();

        let mut item_ids: Vec<u32> = perm_list.iter().map(|m| m.item).collect();
        item_ids.extend(temp_list.iter().map(|t| t.item));
        self.load_items(item_ids).await;

        let npc_entity = self
            .entity
            .npcs
            .values()
            .find(|n| n.npc_type.npc_id == npcid)
            .map_or(0, |n| n.id);
        let price_mod = self.client_price_mod(id, npc_entity, false);

        let (level, class_, admin, char_id, sneaking, player_name) =
            match self.entity.clients.get(&id) {
                Some(cl) => (
                    cl.level,
                    cl.class_,
                    cl.admin,
                    cl.character_id,
                    cl.combat.sneaking,
                    cl.name.clone(),
                ),
                None => return,
            };
        // the faction the rows are asked about is the merchant's primary one: none, or sneaking, is 0
        let faction_id = self.primary_faction_of(npc_entity);
        let faction_level = if faction_id == 0 || sneaking {
            0
        } else {
            self.lua_mod_faction_level(id, faction_id)
        };

        let merchant_slots = MERCHANT_SIZE as u32;
        let mut slot_id = 1u32;
        let mut handy_item: Option<Arc<crate::item_data::ItemData>> = None;
        let mut handy_chance = 0i32;
        let list_len = (perm_list.len() + temp_list.len()) as i32;

        for ml in &perm_list {
            if slot_id > merchant_slots {
                break;
            }
            // a data bucket that must hold (`GetScopedBucketKeys` of a client is its character scope)
            if !ml.bucket_name.is_empty() && !ml.bucket_value.is_empty() {
                let value = crate::data_bucket::run(
                    &self.db,
                    eq_quest_lua::DataCall::BucketGet {
                        scope: eq_quest_lua::BucketScope {
                            character_id: char_id,
                            ..Default::default()
                        },
                        key: ml.bucket_name.clone(),
                    },
                )
                .await
                .unwrap_or_default();
                if value.is_empty()
                    || !crate::spell_gates::compare_data_bucket(
                        ml.bucket_comparison,
                        &ml.bucket_value,
                        &value,
                    )
                {
                    continue;
                }
            }
            // `ml.probability != 100 && zone->random.Int(1, 100) > ml.probability`
            if ml.probability != 100
                && self
                    .zone
                    .as_mut()
                    .map_or(0, |z| z.spawns.random.int(1, 100))
                    > i32::from(ml.probability)
            {
                continue;
            }
            if level < ml.level_required {
                continue;
            }
            // (a class id over 32, as `#set class_permanent` allows, has no bit: the shift does not wrap)
            if class_ > 0
                && (ml.classes_required & 1u32.checked_shl(u32::from(class_) - 1).unwrap_or(0)) == 0
            {
                continue;
            }
            if admin < ml.min_status as i16 || admin > ml.max_status as i16 {
                continue;
            }
            if faction_level < i32::from(ml.faction_required) {
                continue;
            }
            // which item the greeting mentions: one in `handy_chance` of the rows that got this far
            handy_chance = self
                .zone
                .as_mut()
                .map_or(0, |z| z.spawns.random.int(0, (list_len - 1).max(0)));

            let Some(item) = self.get_item(ml.item) else {
                if ml.slot >= slot_id {
                    slot_id = ml.slot + 1;
                }
                continue;
            };
            if handy_chance == 0 {
                handy_item = Some(Arc::clone(&item));
            } else {
                handy_chance -= 1;
            }
            let charges = if item.is_class_common() {
                item.MaxCharges
            } else {
                1
            };
            let mut inst = ItemInstance::new(Arc::clone(&item), charges, &mut self.items.serials);
            let item_price = calc_buy_price(
                item.Price,
                item.SellRate,
                1,
                item.MaxCharges,
                price_mod,
                &self.rules,
            );
            inst.charges = if charges != 0 { charges } else { 1 };
            inst.merchant_count = -1;
            inst.merchant_slot = ml.slot;
            inst.price = item_price;

            self.send_item_packet(id, (ml.slot - 1) as i16, &inst, packet_type::MERCHANT);

            if ml.slot >= slot_id {
                slot_id = ml.slot + 1;
            }
        }

        // Temporary merchant items
        let mut updated_temp = Vec::new();
        for mut tl in temp_list {
            if slot_id > merchant_slots {
                break;
            }
            tl.slot = slot_id;
            if let Some(item) = self.get_item(tl.item) {
                if handy_chance == 0 {
                    handy_item = Some(Arc::clone(&item));
                } else {
                    handy_chance -= 1;
                }
                let charges = item.MaxCharges;
                let mut inst =
                    ItemInstance::new(Arc::clone(&item), charges, &mut self.items.serials);
                let item_price = calc_buy_price(
                    item.Price,
                    item.SellRate,
                    1,
                    item.MaxCharges,
                    price_mod,
                    &self.rules,
                );
                inst.charges = if charges != 0 { charges } else { 1 };
                inst.merchant_count = tl.charges as i32;
                inst.merchant_slot = tl.slot;
                inst.price = item_price;

                self.send_item_packet(id, (tl.slot - 1) as i16, &inst, packet_type::MERCHANT);
            }
            updated_temp.push(tl);
            slot_id += 1;
        }
        self.merchants.temporary.insert(npcid, updated_temp);

        // the greeting (MERCHANT_GREETING 1144 .. MERCHANT_HANDY_ITEM4 1148), the first without an item
        if let (true, Some(handy)) = (npc_entity != 0, handy_item) {
            let greet = self
                .zone
                .as_mut()
                .map_or(1144, |z| z.spawns.random.int(1144, 1148));
            let npc_name = self.clean_name(npc_entity);
            let greet_id = greet.to_string();
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                if greet != 1144 {
                    cl.message_string_args(
                        crate::pets::NPC_QUEST_SAY,
                        crate::pets::sid::GENERIC_STRINGID_SAY,
                        &[
                            &npc_name,
                            greet_id.as_bytes(),
                            &player_name,
                            handy.name().as_bytes(),
                        ],
                    );
                } else {
                    cl.message_string_args(
                        crate::pets::NPC_QUEST_SAY,
                        crate::pets::sid::GENERIC_STRINGID_SAY,
                        &[&npc_name, greet_id.as_bytes(), &player_name],
                    );
                }
            }
        }
    }

    /// Client::Handle_OP_ShopPlayerBuy (zone/client_packet.cpp:14126).
    pub async fn handle_shop_player_buy(&mut self, id: u16, d: &[u8]) {
        let Some(mp) = exact::<Merchant_Sell_Struct>(d) else {
            log!(Error, "Invalid size on OP_ShopPlayerBuy");
            return;
        };

        let (npc_class, merchant_id, npc_pos, npc_type_id, npc_name) = {
            let Some(npc) = self.entity.npcs.get(&(mp.npcid as u16)) else {
                self.send_merchant_end(id).await;
                return;
            };
            (
                npc.class_,
                npc.npc_type.merchanttype,
                npc.position,
                npc.npc_type.npc_id,
                npc.name.clone(),
            )
        };

        if npc_class != 41 {
            self.send_merchant_end(id).await;
            return;
        }

        if mp.quantity < 1 {
            self.send_merchant_end(id).await;
            return;
        }

        let in_range = {
            let Some(cl) = self.entity.clients.get(&id) else {
                return;
            };
            let dx = cl.position[0] - npc_pos[0];
            let dy = cl.position[1] - npc_pos[1];
            let dz = cl.position[2] - npc_pos[2];
            dx * dx + dy * dy + dz * dz <= USE_NPC_RANGE2
        };
        if !in_range {
            self.send_merchant_end(id).await;
            return;
        }

        let (level, char_id) = match self.entity.clients.get(&id) {
            Some(cl) => (cl.level, cl.character_id),
            None => return,
        };
        let mut item_id = 0u32;
        let mut tmpmer_used = false;
        let mut prevcharges = 0u32;

        if let Some(merlist) = self.merchants.permanent.get(&merchant_id) {
            for ml in merlist {
                if level < ml.level_required {
                    continue;
                }
                if mp.itemslot == ml.slot {
                    item_id = ml.item;
                    break;
                }
            }
        }

        if item_id == 0
            && let Some(tmp_merlist) = self.merchants.temporary.get(&npc_type_id)
        {
            for ml in tmp_merlist {
                if mp.itemslot == ml.slot {
                    item_id = ml.item;
                    tmpmer_used = true;
                    prevcharges = ml.charges;
                    break;
                }
            }
        }

        self.load_items(vec![item_id]).await;
        let item = self.get_item(item_id);
        let Some(item) = item else {
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                cl.message_string(chat_color::WHITE, ALREADY_SOLD);
            }
            // `entity_list.SendMerchantInventory(tmp, slot, true)` (entity.cpp:5951): the slot is taken out of the
            // window of every client that has this merchant open
            let merchant = u32::from(mp.npcid as u16);
            for (cid, cl) in self.entity.clients.iter_mut() {
                if cl.merchant_session_entity_id == merchant {
                    let delitem = Merchant_DelItem_Struct {
                        npcid: merchant,
                        playerid: u32::from(*cid),
                        itemslot: mp.itemslot,
                        unknown012: 0,
                    };
                    cl.queue(OP_ShopDelItem, pod::to_vec(&delitem));
                }
            }
            self.send_merchant_end(id).await;
            return;
        };

        let has_lore_conflict = {
            let Some(cl) = self.entity.clients.get(&id) else {
                return;
            };
            check_lore_conflict(&cl.items.inv, &item)
        };
        if has_lore_conflict {
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                let mob_name = clean_mob_name(&npc_name);
                let item_name = item.name();
                cl.message_string_args(
                    chat_color::WHITE,
                    DUPE_LORE_MERCHANT,
                    &[&mob_name, item_name.as_bytes()],
                );
            }
            return;
        }

        let mut quantity = mp.quantity;
        if tmpmer_used && (quantity > prevcharges || item.MaxCharges > 1) {
            if prevcharges > item.MaxCharges as u32 && item.MaxCharges > 1 {
                quantity = item.MaxCharges as u32;
            } else {
                quantity = prevcharges;
            }
        }
        if item.Stackable != 0 && quantity > item.StackSize as u32 {
            quantity = item.StackSize as u32;
        }

        let price_mod = self.client_price_mod(id, mp.npcid as u16, false);
        let total_price = calc_buy_price(
            item.Price,
            item.SellRate,
            quantity,
            item.MaxCharges,
            price_mod,
            &self.rules,
        );

        let charges = if item.Stackable != 0 || tmpmer_used {
            quantity as i16
        } else if item.MaxCharges >= 1 {
            item.MaxCharges
        } else {
            // `(Stackable || tmpmer_used) ? qty : (MaxCharges >= 1 ? MaxCharges : 0)` (client_packet.cpp:14222)
            0
        };
        let mut inst = ItemInstance::new(Arc::clone(&item), charges, &mut self.items.serials);

        // Deliberate fix of the C++ order (it takes the coin first and never refunds): refuse
        // before any coin moves when the item cannot be delivered.
        let affordable = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|cl| cl.get_carried_money() >= total_price as u64);
        if !affordable {
            if let Some(c) = self.entity.clients.get(&id) {
                let msg = format!(
                    "Vendor Cheat attempted to buy qty [{}] of item_id [{}] item_name[{}] that cost [{}] copper but only has platinum [{}] gold [{}] silver [{}] copper [{}]",
                    quantity,
                    { item.ID },
                    item.name(),
                    total_price,
                    { c.pp.platinum },
                    { c.pp.gold },
                    { c.pp.silver },
                    { c.pp.copper }
                );
                self.pe_possible_hack(id, &msg);
            }
            return;
        }
        if !self.buy_has_room(id, &inst) {
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                cl.message(chat_color::RED, "You do not have room for any more items.");
            }
            return;
        }

        let took_money = match self.entity.clients.get_mut(&id) {
            Some(cl) => cl.take_money_from_pp(total_price as u64, false),
            None => return,
        };
        if !took_money {
            return;
        }
        // the coin and the item: one transaction
        self.hold_pay(char_id);
        let stacked = self.try_stacking_buy(id, &mut inst).await;

        if !stacked {
            let free_slot = self
                .entity
                .clients
                .get(&id)
                .map(|cl| cl.items.inv.find_free_slot(false, true, item.Size, false));
            if let Some(free_slot) = free_slot {
                self.put_item_in_inventory(id, free_slot, inst.clone(), true)
                    .await;
            }
        }
        self.hold_coin(id);
        let mark = self.writer.mark(char_id);
        self.commit_pay(char_id).await;
        self.watch_buy(id, mark, total_price);

        let mpo = Merchant_Sell_Struct {
            npcid: mp.npcid,
            playerid: mp.playerid,
            itemslot: mp.itemslot,
            unknown12: 0,
            quantity,
            price: total_price,
        };
        if let Some(cl) = self.entity.clients.get_mut(&id) {
            cl.queue(OP_ShopPlayerBuy, pod::to_vec(&mpo));
        }
        self.pe_merchant(
            id,
            crate::player_events::kind::MERCHANT_PURCHASE,
            mp.npcid as u16,
            &item,
            quantity as i16,
            total_price,
        );
        self.quest_merchant_trade(
            id,
            crate::quest::Event::MerchantBuy,
            [npc_type_id, merchant_id, item_id, quantity, total_price],
        );
        self.check_item_discoverability(id, item_id).await;

        if tmpmer_used {
            let new_charges = prevcharges.saturating_sub(quantity);
            self.save_temp_item(merchant_id, npc_type_id, item_id, new_charges, false)
                .await;
            if new_charges == 0 {
                let delitem = Merchant_DelItem_Struct {
                    npcid: mp.npcid,
                    playerid: mp.playerid,
                    itemslot: mp.itemslot,
                    unknown012: 0,
                };
                self.entity
                    .queue_clients(None, false, OP_ShopDelItem, pod::bytes(&delitem));
            } else {
                inst.charges = new_charges as i16;
                inst.price = calc_buy_price(
                    item.Price,
                    item.SellRate,
                    1,
                    item.MaxCharges,
                    price_mod,
                    &self.rules,
                );
                inst.merchant_slot = mp.itemslot;
                inst.merchant_count = new_charges as i32;
                self.send_item_packet(id, (mp.itemslot - 1) as i16, &inst, packet_type::MERCHANT);
            }
        }
    }

    /// Client::Handle_OP_ShopPlayerSell (zone/client_packet.cpp:14374).
    pub async fn handle_shop_player_sell(&mut self, id: u16, d: &[u8]) {
        let Some(mp) = exact::<Merchant_Purchase_Struct>(d) else {
            log!(Error, "Invalid size on OP_ShopPlayerSell");
            return;
        };

        let (npc_id, npc_class, merchant_id, npc_pos, npc_type_id, keeps_sold_items) = {
            let Some(npc) = self.entity.npcs.get(&(mp.npcid as u16)) else {
                return;
            };
            (
                npc.id,
                npc.class_,
                npc.npc_type.merchanttype,
                npc.position,
                npc.npc_type.npc_id,
                npc.npc_type.keeps_sold_items,
            )
        };

        if npc_class != 41 || mp.itemslot > i16::MAX as u32 {
            return;
        }

        let in_range = {
            let Some(cl) = self.entity.clients.get(&id) else {
                return;
            };
            let dx = cl.position[0] - npc_pos[0];
            let dy = cl.position[1] - npc_pos[1];
            let dz = cl.position[2] - npc_pos[2];
            dx * dx + dy * dy + dz * dz <= USE_NPC_RANGE2
        };
        if !in_range {
            return;
        }

        // after the logout save nothing would save a later sale
        if self.entity.clients.get(&id).is_none_or(|c| c.logout_saved) {
            return;
        }

        let inst = match self.entity.clients.get(&id) {
            Some(cl) => cl.items.inv.get(mp.itemslot as i16).cloned(),
            None => return,
        };
        let Some(inst) = inst else {
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                cl.message(chat_color::RED, "You seem to have misplaced that item..");
            }
            return;
        };

        if inst.item.NoDrop == 0 {
            return;
        }

        if mp.quantity > 1 && (inst.charges < 0 || mp.quantity > inst.charges as u32) {
            return;
        }

        // the sale takes the whole item, so its augments or a bag's contents would be destroyed. Neither C++
        // sell handler looks (`Handle_OP_ShopPlayerSell`); kept as a guard against item loss
        let holds_items = !inst.contents.is_empty();
        if holds_items && let Some(cl) = self.cl(id) {
            cl.message(chat_color::RED, SELL_HOLDS_ITEMS);
        }

        // a refused sale, ours or a script's (it answers -1): a dummy packet keeps the client's item
        if holds_items || self.quest_merchant_presell(id, npc_id, mp.itemslot, &inst) {
            let mco = Merchant_Purchase_Struct {
                npcid: npc_id as u32,
                itemslot: u32::MAX,
                quantity: 0,
                price: 0,
            };
            if let Some(cl) = self.entity.clients.get_mut(&id) {
                cl.queue(OP_ShopPlayerSell, pod::to_vec(&mco));
            }
            return;
        }

        let cost_quantity = if inst.is_charged() { 1 } else { mp.quantity };
        let price_mod = self.client_price_mod(id, npc_id, true);
        let mut price = calc_sell_price(inst.item.Price, cost_quantity, price_mod, &self.rules);
        price = self.mod_sale_price(id, npc_id, price, &inst.item, cost_quantity);

        let Some(char_id) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };

        let mut actual_qty = mp.quantity;
        if inst.is_stackable() || inst.is_charged() {
            let i_quan = inst.charges.max(0) as u32;
            if actual_qty > i_quan || inst.is_charged() {
                actual_qty = i_quan;
            }
        } else {
            actual_qty = 1;
        }

        let del_qty = if !inst.is_stackable() {
            0
        } else {
            actual_qty as i16
        };
        // client_update stays false as in C++ (a client delete packet makes the client
        // print "Tried to sell possessions that were NULL")
        // raised while the item is still there, as upstream: also for a sale the database then refuses
        // shortcut: the script sees the purse before the price, where C++ has paid already
        // (client_packet.cpp:14464, :14526); pay first if a script reads or takes money here
        self.quest_merchant_trade(
            id,
            crate::quest::Event::MerchantSell,
            [
                npc_type_id,
                merchant_id,
                { inst.item.ID },
                mp.quantity,
                price,
            ],
        );
        // the item and the coin: one transaction. The price is in its row only: the purse gets it, and
        // the client is answered, when the write is over (a refused sale must not have paid)
        self.hold_pay(char_id);
        self.delete_item_in_inventory(id, mp.itemslot as i16, del_qty, false, true)
            .await;
        self.hold_coin_plus(id, price as u64);
        let mark = self.writer.mark(char_id);
        self.commit_pay(char_id).await;

        let sale = Sale {
            id,
            key: rand::random(),
            char_id,
            npc_id,
            npc_type_id,
            merchant_id,
            keeps_sold_items,
            inst,
            slot: mp.itemslot as i16,
            del_qty,
            quantity: mp.quantity,
            actual_qty,
            price,
        };
        if let Some(c) = self.cl(id) {
            c.pending_sales.push(PendingSale {
                key: sale.key,
                mark: mark.clone(),
                price,
                bought: false,
            });
        }
        // nothing queued (a locked character, nothing loaded to write): nothing is sold
        if !mark.queued() {
            self.finish_sale(sale, false).await;
            return;
        }
        if self.writer.is_sync() || self.db.pool.is_none() {
            let written = mark.next_written().await != Some(false);
            self.finish_sale(sale, written).await;
            return;
        }
        let loop_tx = self.answers.sender();
        tokio::spawn(async move {
            // None: the process is going down, and nobody is left to answer
            if let Some(written) = mark.next_written().await {
                let sale = Box::new(sale);
                let _ = loop_tx.send(Box::new(move |s: &mut Server| {
                    s.defer(Deferred::Sale(sale, written))
                }));
            }
        });
    }

    /// A purchase shows at once, as upstream; what its transaction came to is looked at when it is over.
    ///
    /// shortcut: another coin save before the answer writes the purse without the price, and a temporary
    /// merchant's stock stays reduced; holding the purchase until its commit would close both.
    fn watch_buy(&mut self, id: u16, mark: Mark, price: u32) {
        // a sync writer and no database keep no count of what was lost
        if self.writer.is_sync() || self.db.pool.is_none() || !mark.queued() {
            return;
        }
        let key: u64 = rand::random();
        let Some(c) = self.cl(id) else { return };
        c.pending_sales.push(PendingSale {
            key,
            mark: mark.clone(),
            price,
            bought: true,
        });
        let loop_tx = self.answers.sender();
        tokio::spawn(async move {
            if let Some(written) = mark.next_written().await {
                // an error: the loop is gone, and nobody is left to tell
                if loop_tx
                    .send(Box::new(move |s: &mut Server| s.finish_buy(key, written)))
                    .is_err()
                {
                    log!(Debug, "No zone loop left for the answer to a purchase");
                }
            }
        });
    }

    /// The end of a purchase's transaction. Refused: the tables have neither the item nor the price, so
    /// the purse gets the price back and the buyer reads both anew (the memory has an item they do not).
    fn finish_buy(&mut self, key: u64, written: bool) {
        // by the key: a death gives the buyer a new entity id. A session that left is not here: its
        // leaving save has added the price
        let found = self.entity.clients.values_mut().find_map(|c| {
            let n = c.pending_sales.iter().position(|p| p.key == key)?;
            let price = c.pending_sales.remove(n).price;
            Some((c, price))
        });
        let Some((c, price)) = found else { return };
        if written {
            return;
        }
        log!(
            Error,
            "A purchase by character [{}] was not stored",
            c.character_id
        );
        c.add_money_to_pp(u64::from(price), false);
        c.send_money_update();
        c.message(
            chat_color::RED,
            "Your purchase could not be saved. You have not been charged.",
        );
        // nothing more of the inventory is written from this memory
        c.items.loaded = false;
        c.kick("the purchase was not saved");
    }

    /// The rest of `handle_shop_player_sell` once its transaction is over. The session that sold may
    /// be gone: its leaving save then adds the price (`client_save`).
    pub(crate) async fn finish_sale(&mut self, sale: Sale, written: bool) {
        let Sale {
            id,
            key,
            char_id,
            npc_id,
            npc_type_id,
            merchant_id,
            keeps_sold_items,
            inst,
            slot,
            del_qty,
            quantity,
            mut actual_qty,
            price,
        } = sale;
        // taken off the list before the save below, which would else pay it a second time
        // by the key, not the ids: a death gives the seller a new entity id, and a session that came
        // back read the price from the leaving save
        let holder = self.entity.clients.values_mut().find_map(|c| {
            let n = c.pending_sales.len();
            c.pending_sales.retain(|p| p.key != key);
            (c.pending_sales.len() < n).then_some(c.id)
        });
        let (here, id) = (holder.is_some(), holder.unwrap_or(id));
        if !written {
            log!(
                Error,
                "The sale of item [{}] by character [{char_id}] was not stored",
                { inst.item.ID }
            );
            if here {
                self.give_back_sale(id, npc_id, slot, del_qty, inst).await;
            }
            return;
        }
        if here && let Some(cl) = self.entity.clients.get_mut(&id) {
            cl.add_money_to_pp(price as u64, false);
        }

        let charges = actual_qty;
        if keeps_sold_items {
            let freeslot = self
                .save_temp_item(merchant_id, npc_type_id, inst.item.ID, charges, true)
                .await;
            if here && freeslot > 0 {
                let mut inst2 = inst.clone();
                let buy_price_mod = self.client_price_mod(id, npc_id, false);
                let item_price = calc_buy_price(
                    inst2.item.Price,
                    inst2.item.SellRate,
                    1,
                    inst2.item.MaxCharges,
                    buy_price_mod,
                    &self.rules,
                );
                inst2.price = item_price;
                inst2.merchant_slot = freeslot;
                let merchant_quantity = self.get_temp_merchant_quantity(npc_type_id, freeslot);
                if inst2.is_stackable() {
                    inst2.charges = merchant_quantity as i16;
                }
                inst2.merchant_count = merchant_quantity as i32;
                self.send_item_packet(id, (freeslot - 1) as i16, &inst2, packet_type::MERCHANT);
            }
        }
        // shortcut: no player event for a seller who left before the answer; keep what it needs in the
        // `Sale` if the log must have it
        if !here {
            return;
        }

        if inst.is_charged() {
            actual_qty = 1;
        }

        self.pe_merchant(
            id,
            crate::player_events::kind::MERCHANT_SELL,
            npc_id,
            &inst.item,
            quantity as i16,
            price,
        );
        let mco = Merchant_Purchase_Struct {
            npcid: npc_id as u32,
            itemslot: slot as u32,
            quantity: actual_qty,
            price,
        };
        if let Some(cl) = self.entity.clients.get_mut(&id) {
            cl.queue(OP_ShopPlayerSell, pod::to_vec(&mco));
            cl.send_money_update();
        }
        // `Save(1)`: a later job of the same queue, so it writes after the trade's
        self.client_save(id, 1).await;
    }

    /// A refused sale: the item goes back where it was (a slot filled since: the cursor) and the
    /// client is told that nothing was sold.
    async fn give_back_sale(
        &mut self,
        id: u16,
        npc_id: u16,
        slot: i16,
        del_qty: i16,
        inst: ItemInstance,
    ) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let left = c.items.inv.get(slot).cloned();
        // its bag may be gone by now, and an item put into such a slot is destroyed
        let homeless = !c.items.inv.has_room_at(slot);
        let mut back = inst.clone();
        if del_qty > 0 {
            back.charges = del_qty;
        }
        match left {
            None if !homeless => {
                self.put_item_in_inventory(id, slot, back, true).await;
            }
            // the rest of the stack is still there
            Some(mut left)
                if del_qty > 0
                    && slot != invslot::slotCursor
                    && { left.item.ID } == { inst.item.ID }
                    && i32::from(left.charges) + i32::from(del_qty)
                        <= left.item.StackSize as i32 =>
            {
                left.charges += del_qty;
                self.put_item_in_inventory(id, slot, left, true).await;
            }
            _ => {
                self.push_item_on_cursor(id, back, true).await;
                // the refused sale kept the slot's row: it would be a second copy
                if homeless {
                    self.inv_save(id, crate::inventory::Save::Clear(slot)).await;
                }
            }
        }
        // a dummy answer keeps the client's item (as a cancelled presell)
        let mco = Merchant_Purchase_Struct {
            npcid: npc_id as u32,
            itemslot: u32::MAX,
            quantity: 0,
            price: 0,
        };
        if let Some(cl) = self.entity.clients.get_mut(&id) {
            cl.queue(OP_ShopPlayerSell, pod::to_vec(&mco));
            cl.message(
                chat_color::RED,
                "The sale could not be saved: nothing was sold.",
            );
            cl.send_money_update();
        }
    }

    /// Zone::SaveTempItem (zone/zone.cpp:390).
    pub async fn save_temp_item(
        &mut self,
        merchant_id: u32,
        npcid: u32,
        item_id: u32,
        charges: u32,
        sold: bool,
    ) -> u32 {
        if self.merchants.is_permanent_item(merchant_id, item_id) {
            return 0;
        }

        let temp_slot_index = self.merchants.temp_slot_start(merchant_id);
        let list = self.merchants.temporary.entry(npcid).or_default();
        let existing_pos = list.iter().position(|m| m.item == item_id);

        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id) as i32;
        let instance_id = self.zone.as_ref().map_or(0, |z| z.instance_id) as i32;

        if let Some(pos) = existing_pos {
            let origslot = if list[pos].origslot != 0 {
                list[pos].origslot
            } else {
                list[pos].slot
            };
            list[pos].origslot = origslot;

            let new_charges = if sold {
                list[pos].charges.saturating_add(charges)
            } else {
                charges
            };
            list[pos].charges = new_charges;
            let mslot = list[pos].slot;

            if new_charges > 0 {
                let e = MerchantlistTemp {
                    npcid,
                    slot: origslot,
                    zone_id,
                    instance_id,
                    itemid: item_id,
                    charges: new_charges,
                };
                self.writer
                    .submit(0x8000_0000 | npcid, move |db| {
                        let e = e.clone();
                        async move {
                            let _ = ok(
                                async {
                                    let mut c = db.conn().await?;
                                    db.repo::<MerchantlistTemp>().replace_one(&mut c, &e).await
                                }
                                .await,
                                "SaveMerchantTemp",
                            );
                        }
                    })
                    .await;
            } else {
                let w = format!(
                    "`npcid` = {npcid} AND `slot` = {origslot} AND `zone_id` = {zone_id} AND `instance_id` = {instance_id}"
                );
                self.writer
                    .submit(0x8000_0000 | npcid, move |db| {
                        let w = w.clone();
                        async move {
                            let _ = ok(
                                async {
                                    let mut c = db.conn().await?;
                                    db.repo::<MerchantlistTemp>().delete_where(&mut c, &w).await
                                }
                                .await,
                                "DeleteMerchantTemp",
                            );
                        }
                    })
                    .await;
                list.remove(pos);
            }
            return mslot;
        }

        // not in the temp list: a new entry, whether sold to the merchant or set by a script (`MerchantSetItem`)
        // Find an unused db slot and mslot: the C++ walks the sorted slots from the end of the main list
        let first_gap = |mut slots: Vec<u32>| {
            slots.sort_unstable();
            let mut idx = temp_slot_index;
            for s in slots {
                if s > idx {
                    break;
                }
                idx += 1;
            }
            idx
        };
        let first_empty_slot = first_gap(list.iter().map(|m| m.origslot).collect());
        let first_empty_mslot = first_gap(list.iter().map(|m| m.slot).collect());

        let e = MerchantlistTemp {
            npcid,
            slot: first_empty_slot,
            zone_id,
            instance_id,
            itemid: item_id,
            charges,
        };
        self.writer
            .submit(0x8000_0000 | npcid, move |db| {
                let e = e.clone();
                async move {
                    let _ = ok(
                        async {
                            let mut c = db.conn().await?;
                            db.repo::<MerchantlistTemp>().replace_one(&mut c, &e).await
                        }
                        .await,
                        "SaveMerchantTemp",
                    );
                }
            })
            .await;

        let ml2 = TempMerchantEntry {
            npcid,
            slot: first_empty_mslot,
            item: item_id,
            charges,
            origslot: first_empty_slot,
        };
        list.push(ml2);
        first_empty_mslot
    }

    /// Zone::GetTempMerchantQuantity (zone/zone.cpp:525).
    pub fn get_temp_merchant_quantity(&self, npcid: u32, slot: u32) -> u32 {
        self.merchants.get_temp_quantity(npcid, slot)
    }

    /// Dry run of `try_stacking_buy` + the free slot lookup: can the whole item be delivered?
    fn buy_has_room(&self, id: u16, item: &ItemInstance) -> bool {
        let Some(cl) = self.entity.clients.get(&id) else {
            return false;
        };
        let inv = &cl.items.inv;
        let mut left = item.charges as i32;
        if item.is_stackable() && item.charges < item.item.StackSize {
            let mut slots: Vec<i16> = (invslot::GENERAL_BEGIN..=invslot::slotGeneral10).collect();
            for i in invslot::GENERAL_BEGIN..=invslot::slotGeneral10 {
                if let Some(bag) = inv
                    .get(i)
                    .filter(|b| inv.slot_enabled(i) && b.is_class_bag())
                {
                    let base = crate::inventory_profile::InventoryProfile::calc_slot_id2(i, 0);
                    slots.extend((0..bag.item.BagSlots).map(|j| base.wrapping_add(j as i16)));
                }
            }
            for s in slots {
                if let Some(e) = inv.get(s)
                    && e.item.ID == item.item.ID
                    && e.charges < item.item.StackSize
                    && (s > invslot::slotGeneral10 || inv.slot_enabled(s))
                {
                    left -= (item.item.StackSize - e.charges) as i32;
                }
            }
            if left <= 0 {
                return true;
            }
        }
        let s = inv.find_free_slot(false, true, item.item.Size, false);
        s != INVALID_INDEX && !(s == invslot::slotCursor && inv.get(invslot::slotCursor).is_some())
    }

    /// Client::TryStacking (zone/inventory.cpp:1154).
    pub async fn try_stacking_buy(&mut self, id: u16, item: &mut ItemInstance) -> bool {
        if !item.is_stackable() || item.charges >= item.item.StackSize {
            return false;
        }
        let item_id = item.item.ID;
        let stack_size = item.item.StackSize;

        for slot in invslot::GENERAL_BEGIN..=invslot::slotGeneral10 {
            let update = {
                let Some(cl) = self.entity.clients.get_mut(&id) else {
                    return false;
                };
                if !cl.items.inv.slot_enabled(slot) {
                    None
                } else if let Some(mut existing) = cl.items.inv.get(slot).cloned() {
                    if existing.item.ID == item_id && existing.charges < stack_size {
                        let room = stack_size - existing.charges;
                        let to_move = item.charges.min(room);
                        existing.charges += to_move;
                        item.charges -= to_move;
                        cl.items.inv.put_item(slot, existing.clone());
                        Some(existing)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(existing) = update {
                self.send_item_packet(id, slot, &existing, packet_type::TRADE);
                self.inv_save(id, Save::Inst(&existing, slot)).await;
                if item.charges == 0 {
                    return true;
                }
            }
        }

        for i in invslot::GENERAL_BEGIN..=invslot::slotGeneral10 {
            let bag_info = {
                let Some(cl) = self.entity.clients.get(&id) else {
                    return false;
                };
                if !cl.items.inv.slot_enabled(i) {
                    None
                } else if let Some(bag) = cl.items.inv.get(i).cloned() {
                    if bag.is_class_bag() {
                        Some(bag.item.BagSlots)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            let Some(bag_slots) = bag_info else { continue };

            let base = crate::inventory_profile::InventoryProfile::calc_slot_id2(i, 0);
            for j in 0..bag_slots {
                let slot = base.wrapping_add(j as i16);
                let update = {
                    let Some(cl) = self.entity.clients.get_mut(&id) else {
                        return false;
                    };
                    if let Some(mut existing) = cl.items.inv.get(slot).cloned() {
                        if existing.item.ID == item_id && existing.charges < stack_size {
                            let room = stack_size - existing.charges;
                            let to_move = item.charges.min(room);
                            existing.charges += to_move;
                            item.charges -= to_move;
                            cl.items.inv.put_item(slot, existing.clone());
                            Some(existing)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some(existing) = update {
                    self.send_item_packet(id, slot, &existing, packet_type::TRADE);
                    self.inv_save(id, Save::Inst(&existing, slot)).await;
                    if item.charges == 0 {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Zone::LoadMerchants (zone/zone.cpp:660).
    pub async fn load_merchants(&mut self) {
        let (short_name, version) = match self.zone.as_ref() {
            Some(z) => (z.short_name.clone(), i32::from(self.content_version())),
            None => return,
        };
        let filter = self.content.filter_criteria();
        let db = self.db.clone();
        let query = format!(
            "`merchantid` IN (\
                SELECT `merchant_id` FROM {} WHERE `id` IN (\
                    SELECT `npcID` FROM {} WHERE `spawngroupID` IN (\
                        SELECT `spawngroupID` FROM {} WHERE `zone` = '{}' AND (`version` = {} OR `version` = -1)\
                    )\
                )\
            ) {} ORDER BY `slot`",
            db.t("npc_types"),
            db.t("spawnentry"),
            db.t("spawn2"),
            eq_db_repos::escape(&short_name),
            version,
            filter
        );
        let entries = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Merchantlist>().get_where(&mut c, &query).await
            }
            .await,
            "LoadMerchants",
        );
        for e in entries {
            self.merchants.add_permanent(e);
        }
    }

    /// Zone::LoadTempMerchantData (zone/zone.cpp:539).
    pub async fn load_temp_merchants(&mut self) {
        let (zone_id, instance_id) = match self.zone.as_ref() {
            Some(z) => (z.zone_id as i32, z.instance_id as i32),
            None => return,
        };
        let db = self.db.clone();
        let query =
            format!("`zone_id` = {zone_id} AND `instance_id` = {instance_id} ORDER BY `slot`");
        let entries = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<MerchantlistTemp>()
                    .get_where(&mut c, &query)
                    .await
            }
            .await,
            "LoadTempMerchantData",
        );
        for e in entries {
            self.merchants.add_temporary(e);
        }
    }

    /// Zone::LoadNewMerchantData (zone/zone.cpp:622).
    /// False: the read failed, and the list the zone had stays.
    pub async fn load_new_merchant_data(&mut self, merchant_id: u32) -> bool {
        let db = self.db.clone();
        let filter = self.content.filter_criteria();
        let query = format!("`merchantid` = {merchant_id} {filter} ORDER BY `slot`");
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Merchantlist>().get_where(&mut c, &query).await
        }
        .await;
        let Some(entries) = ok(r.map(Some), "LoadNewMerchantData") else {
            return false;
        };
        // the new list replaces the old one; an empty answer keeps it
        if !entries.is_empty() {
            self.merchants.permanent.remove(&merchant_id);
        }
        for e in entries {
            self.merchants.add_permanent(e);
        }
        true
    }

    /// On-demand load temporary merchant data for a single NPC.
    pub async fn load_new_temp_merchant_data(&mut self, npcid: u32) {
        let (zone_id, instance_id) = match self.zone.as_ref() {
            Some(z) => (z.zone_id as i32, z.instance_id as i32),
            None => (0, 0),
        };
        let db = self.db.clone();
        let query = format!(
            "`npcid` = {npcid} AND `zone_id` = {zone_id} AND `instance_id` = {instance_id} ORDER BY `slot`"
        );
        let entries = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<MerchantlistTemp>()
                    .get_where(&mut c, &query)
                    .await
            }
            .await,
            "LoadTempMerchantDataForNPC",
        );
        for e in entries {
            self.merchants.add_temporary(e);
        }
    }
}

// -------------------------------------------------------------------------
// Unit tests
// -------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn add_money_to_pp_saturates_instead_of_wrapping() {
        let rules = Default::default();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &rules);
        c.pp.platinum = 5;
        // #givemoney 3000000000: 3e9 platinum does not fit an i32 and must not go negative
        c.add_money_to_pp(3_000_000_000u64 * 1000, false);
        assert_eq!({ c.pp.platinum }, i32::MAX);
        c.pp.platinum = 5;
        c.add_money_to_pp(1234, false);
        assert_eq!(
            ({ c.pp.platinum }, { c.pp.gold }, { c.pp.silver }, {
                c.pp.copper
            }),
            (6, 2, 3, 4)
        );
    }

    use super::*;
    use crate::client::{ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_formulas::faction::Faction;

    /// A zone with one merchant (entity id returned) and one client of race 1, class 1.
    fn reject_fixture(mods: &[(&str, i16)]) -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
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
        c.race = 1;
        c.pp.race = 1;
        c.class_ = 1;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 41,
            level: 10,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        std::sync::Arc::make_mut(&mut s.combat_data)
            .factions
            .insert(
                5,
                Faction {
                    base: 0,
                    min: -2000,
                    max: 2000,
                    mods: mods.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
                },
            );
        (s, id, npc)
    }

    /// The string id the merchant said, from the OP_FormattedMessage of the client.
    fn said_string_id(s: &mut Server, id: u16) -> Option<(u32, String)> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let msgs: Vec<_> = c
            .outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_FormattedMessage)
            .collect();
        let (_, b) = msgs.last()?;
        let text = String::from_utf8_lossy(b).into_owned();
        let digits: String = text
            .split('\0')
            .filter_map(|p| p.parse::<u32>().ok().filter(|v| (1100..1300).contains(v)))
            .map(|v| v.to_string())
            .next()?;
        Some((digits.parse().unwrap(), text))
    }

    #[tokio::test]
    async fn the_reject_message_follows_what_weighs_most_in_the_faction() {
        // the race modifier is the lowest: a race speech with the race number
        let (mut s, id, npc) = reject_fixture(&[("r1", -500), ("c1", 100)]);
        s.merchant_reject_message(id, npc, 5);
        let (sid, text) = said_string_id(&mut s, id).expect("a speech");
        assert!([1154, 1161, 1162, 1163].contains(&sid), "{sid}");
        assert!(text.contains('1'), "the race number is an argument");
        // the class modifier is the lowest
        let (mut s, id, npc) = reject_fixture(&[("r1", 10), ("c1", -300)]);
        s.merchant_reject_message(id, npc, 5);
        let (sid, _) = said_string_id(&mut s, id).expect("a speech");
        assert!((1155..=1159).contains(&sid), "{sid}");
        // the deity modifier is the lowest
        let (mut s, id, npc) = reject_fixture(&[("r1", 10), ("c1", 10)]);
        std::sync::Arc::make_mut(&mut s.combat_data)
            .factions
            .get_mut(&5)
            .unwrap()
            .mods
            .insert("d201".into(), -50);
        s.entity.clients.get_mut(&id).unwrap().deity = 201;
        s.merchant_reject_message(id, npc, 5);
        let (sid, _) = said_string_id(&mut s, id).expect("a speech");
        assert!((1166..=1167).contains(&sid), "{sid}");
        // no faction, or your own standing the worst: the deeds speeches
        let (mut s, id, npc) = reject_fixture(&[]);
        s.merchant_reject_message(id, npc, 0);
        let (sid, _) = said_string_id(&mut s, id).expect("a speech");
        assert!((1166..=1171).contains(&sid), "{sid}");
    }

    /// `Client::CalcClassicPriceMod`: a greedy merchant (`npc_types.greed`, `NPC::GetGreedPercent`) charges more
    /// than a plain one. Before, the greed was never loaded and every merchant priced as greed 0.
    #[tokio::test]
    async fn a_greedy_merchant_charges_more_in_classic_pricing() {
        let (mut s, id, npc) = reject_fixture(&[]);
        s.rules.set("Merchant:UseClassicPriceMod", "true");
        s.entity.clients.get_mut(&id).unwrap().pp.CHA = 100;
        let plain = s.get_client_price_mod(id, npc, false);
        std::sync::Arc::make_mut(&mut s.entity.npcs.get_mut(&npc).unwrap().npc_type).greed = 30;
        let greedy = s.get_client_price_mod(id, npc, false);
        assert!(greedy > plain, "{greedy} {plain}");
    }

    /// `Zone::SaveTempItem` (zone.cpp:389): an item that is not in the merchant's temp list yet is added whether
    /// it was sold or not (`quest::MerchantSetItem` saves with `sold` false). Before, only a sale added it.
    #[tokio::test]
    async fn a_script_can_add_an_item_to_the_temp_list() {
        let (mut s, _, _) = reject_fixture(&[]);
        let slot = s.save_temp_item(7, 900, 123, 5, false).await;
        assert!(slot >= 1, "{slot}");
        assert_eq!(s.get_temp_merchant_quantity(900, slot), 5);
        // the same item again with sold false: the charges are replaced
        assert_eq!(s.save_temp_item(7, 900, 123, 3, false).await, slot);
        assert_eq!(s.get_temp_merchant_quantity(900, slot), 3);
    }

    /// A merchant 77 (the NPC of `reject_fixture`) selling items 1001..1004 and a client that can pay.
    fn shop_fixture(rows: Vec<MerchantEntry>) -> (Server, u16, u16) {
        let (mut s, id, npc) = reject_fixture(&[]);
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        let t = std::sync::Arc::make_mut(&mut n.npc_type);
        t.merchanttype = 77;
        t.npc_id = 900;
        s.merchants.permanent.insert(77, rows);
        let mut src = crate::item_data::DbItems::default();
        for i in 1001..=1004 {
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            d.ID = i;
            d.Price = 100;
            d.SellRate = 1.0;
            src.insert(d);
        }
        s.items.source = Box::new(src);
        s.entity.clients.get_mut(&id).unwrap().pp.platinum = 10;
        (s, id, npc)
    }

    pub(crate) fn row(slot: u32, f: impl FnOnce(&mut MerchantEntry)) -> MerchantEntry {
        let mut e = MerchantEntry {
            merchant_id: 77,
            slot,
            item: 1000 + slot,
            faction_required: -100,
            max_status: 255,
            classes_required: 65535,
            probability: 100,
            ..Default::default()
        };
        f(&mut e);
        e
    }

    /// GetMerchantPriceMod that answers something else every time it is asked: the window, the list and the
    /// purchase still use one price, and selling the item back never pays more than it cost.
    #[tokio::test]
    async fn a_price_mod_shows_what_it_charges_and_is_no_money_machine() {
        // the second mod: SellRate 0.5 makes the item cheap to buy, and the hook offers the world for it
        let lua = "local n = 0
function GetMerchantPriceMod(e)
    n = n + 1
    return { ignore_default = true, return_value = e.reverse and 1000 or n }
end
";
        for sell_rate in [1.0f32, 0.5] {
            let (mut s, id, npc) = shop_fixture(vec![row(1, |_| {})]);
            let dir = crate::quest::tests::mods_dir("shop", lua);
            // the sale needs a database to finish: what it offers is what the sell script is told
            let script = "function event_merchant_sell(e) e.self:SetEntityVariable('offered', tostring(e.item_cost)) end\n";
            std::fs::create_dir_all(dir.join("quests/global")).unwrap();
            std::fs::write(dir.join("quests/global/player.lua"), script).unwrap();
            crate::quest::tests::start_with_mods(&mut s, &dir);
            let mut src = crate::item_data::DbItems::default();
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            (d.ID, d.Price, d.SellRate, d.NoDrop) = (1001, 100, sell_rate, 1);
            src.insert(d);
            s.items.source = Box::new(src);
            s.entity.npcs.get_mut(&npc).unwrap().class_ = 41;
            let click = MerchantClick_Struct {
                npc_id: u32::from(npc),
                ..pod::zeroed()
            };
            s.handle_shop_request(id, pod::bytes(&click)).await;
            let buy_mod = s.client_price_mod(id, npc, false);
            let shown = calc_buy_price(100, sell_rate, 1, 0, buy_mod, &s.rules);
            assert!(shown > 0);
            let listed: Vec<u32> = (s.entity.clients[&id].items.refs.values())
                .map(|i| i.price)
                .collect();
            assert_eq!(listed, [shown]);

            let money = |s: &Server| s.entity.clients[&id].get_carried_money();
            let before = money(&s);
            let buy = Merchant_Sell_Struct {
                npcid: u32::from(npc),
                playerid: u32::from(id),
                itemslot: 1,
                unknown12: 0,
                quantity: 1,
                price: 0,
            };
            s.handle_shop_player_buy(id, pod::bytes(&buy)).await;
            assert_eq!(before - money(&s), u64::from(shown));
            let slot = [23, crate::inventory_profile::invslot::slotCursor]
                .into_iter()
                .find(|&i| s.entity.clients[&id].items.inv.get(i).is_some())
                .expect("the item was given");
            let sell = Merchant_Purchase_Struct {
                npcid: u32::from(npc),
                itemslot: slot as u32,
                quantity: 1,
                price: 0,
            };
            s.handle_shop_player_sell(id, pod::bytes(&sell)).await;
            s.quest_flush().await;
            let offered = crate::quest_events_raised::var(&s, id, "offered").expect("a sale");
            let offered: u32 = offered.parse().unwrap();
            assert!(offered > 0 && offered <= shown, "{offered} for {shown}");
            std::fs::remove_dir_all(dir).ok();
        }
    }

    /// `Client::BulkSendMerchantInventory` (client_process.cpp:866-905): a row the merchant's faction (none: 0) is
    /// below, or whose probability is 0, is not listed; the merchant greets the customer (the speech of the
    /// listing). Before, such rows were sent and the greeting never was.
    #[tokio::test]
    async fn the_window_lists_only_the_rows_that_pass_and_the_merchant_greets() {
        let (mut s, id, npc) = shop_fixture(vec![
            row(1, |_| {}),
            row(2, |e| e.faction_required = 1100),
            row(3, |e| e.probability = 0),
            row(4, |_| {}),
        ]);
        let _ = npc;
        s.bulk_send_merchant_inventory(id, 77, 900).await;
        let out: Vec<u16> = s.entity.clients[&id]
            .outbox
            .iter()
            .map(|(op, _)| op.0)
            .collect();
        let listed = out.iter().filter(|o| **o == OP_ItemPacket.0).count();
        assert_eq!(listed, 2, "{out:?}");
        // a list of one row: the handy item is drawn from 0..=0, so the greeting always comes
        let (mut s, id, _) = shop_fixture(vec![row(1, |_| {})]);
        s.bulk_send_merchant_inventory(id, 77, 900).await;
        let out: Vec<u16> = s.entity.clients[&id]
            .outbox
            .iter()
            .map(|(op, _)| op.0)
            .collect();
        assert!(
            out.contains(&OP_FormattedMessage.0),
            "the greeting: {out:?}"
        );
    }

    /// `Handle_OP_ShopPlayerBuy` (client_packet.cpp:14223): an item that is not stackable and holds no charges is
    /// created with 0 charges, not 1.
    #[tokio::test]
    async fn a_bought_plain_item_has_no_charges() {
        let (mut s, id, npc) = shop_fixture(vec![row(1, |_| {})]);
        s.load_items(vec![1001]).await;
        let buy = Merchant_Sell_Struct {
            npcid: u32::from(npc),
            playerid: u32::from(id),
            itemslot: 1,
            unknown12: 0,
            quantity: 1,
            price: 0,
        };
        s.handle_shop_player_buy(id, pod::bytes(&buy)).await;
        let c = &s.entity.clients[&id];
        let got = c
            .items
            .inv
            .get(23)
            .or_else(|| {
                c.items
                    .inv
                    .get(crate::inventory_profile::invslot::slotCursor)
            })
            .expect("the item was given");
        assert_eq!((got.item.ID, got.charges), (1001, 0));
    }

    /// `Handle_OP_ShopPlayerBuy` (client_packet.cpp:14186): a slot that holds no item says it was sold and takes the
    /// slot out of the window of the clients that have the merchant open.
    #[tokio::test]
    async fn buying_a_slot_with_no_item_deletes_it_from_the_open_windows() {
        let (mut s, id, npc) = shop_fixture(vec![row(1, |e| e.level_required = 60)]);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .merchant_session_entity_id = u32::from(npc);
        let buy = Merchant_Sell_Struct {
            npcid: u32::from(npc),
            playerid: u32::from(id),
            itemslot: 1,
            unknown12: 0,
            quantity: 1,
            price: 0,
        };
        s.handle_shop_player_buy(id, pod::bytes(&buy)).await;
        let ops: Vec<u16> = s.entity.clients[&id]
            .outbox
            .iter()
            .map(|(o, _)| o.0)
            .collect();
        let del = ops
            .iter()
            .position(|o| *o == OP_ShopDelItem.0)
            .expect("ShopDelItem");
        let end = ops
            .iter()
            .position(|o| *o == OP_ShopEndConfirm.0)
            .expect("ShopEndConfirm");
        assert!(del < end, "{ops:?}");
    }

    /// The merchant's answer to an OP_ShopRequest of `id`: the command of the OP_ShopRequest it got back.
    fn shop_answer(s: &mut Server, id: u16) -> Option<u32> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let ans: Vec<_> = c
            .outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_ShopRequest)
            .collect();
        let (_, b) = ans.last()?;
        pod::read::<MerchantClick_Struct>(b).map(|m| m.command)
    }

    /// `Client::Handle_OP_ShopRequest` asks `GetFactionLevel`: an invisible customer is indifferent to the
    /// merchant, and worn item faction and a player-race illusion count. Before, only the stored standing did.
    #[tokio::test]
    async fn a_merchant_reads_the_standing_the_way_get_faction_level_does() {
        let (mut s, id, npc) = shop_fixture(vec![]);
        s.zone.as_mut().unwrap().can_combat = true;
        std::sync::Arc::make_mut(&mut s.combat_data)
            .npc_factions
            .insert(9, 5);
        std::sync::Arc::make_mut(&mut s.entity.npcs.get_mut(&npc).unwrap().npc_type)
            .combat
            .faction = 9;
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.level = 20;
        c.combat.factions.insert(5, -2000);
        let p = MerchantClick_Struct {
            npc_id: u32::from(npc),
            ..pod::zeroed()
        };
        let click = pod::bytes(&p);
        s.handle_shop_request(id, click).await;
        assert_eq!(shop_answer(&mut s, id), Some(MERCHANT_CLOSE), "disliked");

        s.entity.clients.get_mut(&id).unwrap().mob.invisible = 1;
        s.handle_shop_request(id, click).await;
        assert_eq!(shop_answer(&mut s, id), Some(MERCHANT_OPEN), "invisible");

        let c = s.entity.clients.get_mut(&id).unwrap();
        c.mob.invisible = 0;
        c.combat.feigned = true;
        assert_eq!(
            s.client_faction_toward(id, npc, 1),
            eq_formulas::faction::value::INDIFFERENTLY,
            "feigned"
        );

        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.feigned = false;
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        (d.ID, d.Slots, d.Races, d.Classes) = (5001, 0xffff_ffff, 0xffff, 0xffff);
        (d.FactionMod1, d.FactionAmt1) = (5, 3000);
        let mut serials = crate::item_instance::Serials::default();
        let inst = crate::item_instance::ItemInstance::create_base(Arc::new(d), 1, &mut serials);
        c.items.inv.put_item(1, inst);
        s.handle_shop_request(id, click).await;
        assert_eq!(shop_answer(&mut s, id), Some(MERCHANT_OPEN), "item faction");

        // MerchantRejectMessage takes GetFactionRace(): the player race of an illusion, not the own race
        let (mut s, id, npc) = reject_fixture(&[("r6", -500)]);
        s.entity.clients.get_mut(&id).unwrap().race = 6;
        s.merchant_reject_message(id, npc, 5);
        let (sid, _) = said_string_id(&mut s, id).expect("a speech");
        assert!([1154, 1161, 1162, 1163].contains(&sid), "{sid}");
    }

    /// A customer at `standing` with faction 5, which the merchant's `npc_faction` points to.
    fn standing_fixture(standing: i32) -> (Server, u16, u16) {
        let (mut s, id, npc) = shop_fixture(vec![]);
        s.zone.as_mut().unwrap().can_combat = true;
        std::sync::Arc::make_mut(&mut s.combat_data)
            .npc_factions
            .insert(9, 5);
        std::sync::Arc::make_mut(&mut s.entity.npcs.get_mut(&npc).unwrap().npc_type)
            .combat
            .faction = 9;
        // the classic price mod tells the standings apart at any charisma
        s.rules.set("Merchant:UseClassicPriceMod", "true");
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.factions.insert(5, standing);
        (s, id, npc)
    }

    /// `Client::GetFactionLevel` asks the merchant `SeeInvisibleUndead()` (client.cpp:8187): one that does sees an
    /// ally, one that does not is indifferent, in the price and in /con. Before, the price was the indifferent one
    /// with both.
    #[tokio::test]
    async fn invisibility_to_undead_hides_the_price_only_from_a_merchant_that_cannot_see_it() {
        let (mut s, id, npc) = standing_fixture(2000);
        let visible = s.get_client_price_mod(id, npc, false);
        let ally = s.client_faction_toward(id, npc, 1);
        s.entity.clients.get_mut(&id).unwrap().mob.invisible_undead = 1;
        let hidden = s.get_client_price_mod(id, npc, false);
        assert_ne!(hidden, visible);
        assert_eq!(
            s.client_faction_toward(id, npc, 1),
            eq_formulas::faction::value::INDIFFERENTLY
        );
        s.entity.npcs.get_mut(&npc).unwrap().mob.see_invis_undead = 1;
        assert_eq!(s.get_client_price_mod(id, npc, false), visible);
        assert_eq!(s.client_faction_toward(id, npc, 1), ally);
    }

    /// `IsInvisible(tnpc)` in `GetFactionLevel`: an invisible customer pays the indifferent price, however hated.
    /// Before, the stored standing still set the price.
    #[tokio::test]
    async fn an_invisible_hated_customer_pays_the_indifferent_price() {
        let (mut s, id, npc) = standing_fixture(0);
        let indifferent = s.get_client_price_mod(id, npc, false);
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.factions.insert(5, -2000);
        assert_ne!(s.get_client_price_mod(id, npc, false), indifferent);
        s.entity.clients.get_mut(&id).unwrap().mob.invisible = 1;
        assert_eq!(s.get_client_price_mod(id, npc, false), indifferent);
    }

    /// `Client::CalcPriceMod` asks `GetPrimaryFaction` (client.cpp:4167, 4244): a negative npc_faction_id is its own
    /// special faction, here one that players are disliked by. Before, the price was the indifferent one.
    #[tokio::test]
    async fn a_special_faction_merchant_prices_by_its_special_standing() {
        let (mut s, id, npc) = standing_fixture(0);
        let indifferent = s.get_client_price_mod(id, npc, false);
        std::sync::Arc::make_mut(&mut s.entity.npcs.get_mut(&npc).unwrap().npc_type)
            .combat
            .faction = -4;
        assert_ne!(s.get_client_price_mod(id, npc, false), indifferent);
    }

    /// `Client::GetReverseFactionCon` goes through `GetFactionLevel` with the NPC (client.cpp:8157).
    #[tokio::test]
    async fn an_npc_is_indifferent_to_a_feigned_or_invisible_player() {
        let (mut s, id, npc) = standing_fixture(-2000);
        let indifferent = eq_formulas::faction::value::INDIFFERENTLY;
        assert_ne!(s.reverse_faction_con(id, npc), indifferent);
        s.entity.clients.get_mut(&id).unwrap().combat.feigned = true;
        assert_eq!(s.reverse_faction_con(id, npc), indifferent);
        let c = s.entity.clients.get_mut(&id).unwrap();
        (c.combat.feigned, c.mob.invisible) = (false, 1);
        assert_eq!(s.reverse_faction_con(id, npc), indifferent);
    }

    /// `Client::MerchantRejectMessage` asks `IsPlayerRace(GetRace())` (client.cpp:8485): a wolf illusion is not a
    /// player race, though its faction race is. Before, the faction race was asked.
    #[tokio::test]
    async fn an_illusion_that_is_no_player_race_gets_the_nonstandard_race_speech() {
        let (mut s, id, npc) = reject_fixture(&[("r1", -500)]);
        s.entity.clients.get_mut(&id).unwrap().race = 42;
        s.merchant_reject_message(id, npc, 5);
        let c = &s.entity.clients[&id];
        let said: Vec<u32> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_FormattedMessage)
            .flat_map(|(_, b)| String::from_utf8_lossy(b).into_owned().into_bytes())
            .collect::<Vec<u8>>()
            .split(|b| *b == 0)
            .filter_map(|p| std::str::from_utf8(p).ok()?.parse().ok())
            .collect();
        assert!(
            said.iter().any(|v| [
                WONT_SELL_NONSTDRACE1,
                WONT_SELL_NONSTDRACE2,
                WONT_SELL_NONSTDRACE3
            ]
            .contains(v)),
            "{said:?}"
        );
    }

    /// Soak finding "merchant never opened in 14 tries": the zone keeps nothing per customer on a merchant. Two
    /// customers can have the window open at once, and one that leaves (camps, drops) with it open leaves the
    /// merchant as it was: the next customer gets the window. Only the merchant's own state refuses
    /// (a target it hates: busy; the closed flag; the faction), as upstream does.
    #[tokio::test]
    async fn a_customer_who_leaves_with_the_window_open_does_not_block_the_next() {
        let (mut s, a, npc) = reject_fixture(&[]);
        // a merchant list id, so the whole path runs (the list itself is empty)
        std::sync::Arc::make_mut(&mut s.entity.npcs.get_mut(&npc).unwrap().npc_type).merchanttype =
            7;
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.race = 1;
        c.pp.race = 1;
        c.class_ = 1;
        let b = s.entity.add_client(c);
        let click = |npc: u16| {
            let mut m: MerchantClick_Struct = pod::zeroed();
            m.npc_id = u32::from(npc);
            pod::to_vec(&m)
        };
        s.handle_shop_request(a, &click(npc)).await;
        assert_eq!(
            shop_answer(&mut s, a),
            Some(MERCHANT_OPEN),
            "the first customer"
        );
        // a second customer at the same time
        s.handle_shop_request(b, &click(npc)).await;
        assert_eq!(
            shop_answer(&mut s, b),
            Some(MERCHANT_OPEN),
            "two customers at once"
        );
        // the first leaves with the window open (the client is destroyed), and one more comes
        s.client_destroy(a).await;
        s.handle_shop_end(b, &[]).await;
        s.handle_shop_request(b, &click(npc)).await;
        assert_eq!(
            shop_answer(&mut s, b),
            Some(MERCHANT_OPEN),
            "after a customer left"
        );
        // a merchant that hates somebody is busy: that is the merchant's own state, and it clears with the target
        let hated = b;
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(hated, 100, 0);
        s.handle_shop_request(b, &click(npc)).await;
        assert_eq!(shop_answer(&mut s, b), Some(MERCHANT_CLOSE), "busy");
        s.client_destroy(b).await;
        assert!(
            s.entity.npcs[&npc].combat.hate.target().is_none(),
            "the hate entry of a client that left is gone: the merchant is not busy for ever"
        );
    }

    /// `Handle_OP_ShopRequest` (client_packet.cpp:14643, 14658): a feigned customer and a charmed merchant get the
    /// window closed, and only a merchant class opens one. Before, both got the window.
    #[tokio::test]
    async fn a_feigned_customer_and_a_charmed_merchant_get_no_window() {
        let (mut s, a, npc) = reject_fixture(&[]);
        std::sync::Arc::make_mut(&mut s.entity.npcs.get_mut(&npc).unwrap().npc_type).merchanttype =
            7;
        let mut m: MerchantClick_Struct = pod::zeroed();
        m.npc_id = u32::from(npc);
        let click = pod::to_vec(&m);
        s.entity.clients.get_mut(&a).unwrap().combat.feigned = true;
        s.handle_shop_request(a, &click).await;
        assert_eq!(shop_answer(&mut s, a), Some(MERCHANT_CLOSE), "feigned");
        s.entity.clients.get_mut(&a).unwrap().combat.feigned = false;
        s.entity.npcs.get_mut(&npc).unwrap().pet = Some(crate::pets::PetState::new(
            a,
            b"Owner".to_vec(),
            crate::pets::pet_type::CHARMED,
            0,
            0,
        ));
        s.handle_shop_request(a, &click).await;
        assert_eq!(shop_answer(&mut s, a), Some(MERCHANT_CLOSE), "charmed");
        // `Charmed()` is the pet type, which a script can set on an NPC that is no pet
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        (n.pet, n.loose_pet_type) = (None, Some(crate::pets::pet_type::CHARMED));
        s.handle_shop_request(a, &click).await;
        assert_eq!(shop_answer(&mut s, a), Some(MERCHANT_CLOSE), "charmed type");
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        (n.loose_pet_type, n.class_) = (None, 61);
        s.handle_shop_request(a, &click).await;
        assert_eq!(shop_answer(&mut s, a), None, "not a merchant class");
    }

    #[test]
    fn test_calc_new_price_mod_cases() {
        let rules = Rules::default();
        // Indifferent faction (<= 5)
        // At CHA 75, neutral (1.0)
        let mod_75 = calc_new_price_mod(75, 5, false, &rules);
        assert!((mod_75 - 1.0).abs() < 1e-4);

        // At CHA 100, bonus discount for buying (< 1.0)
        let mod_100_buy = calc_new_price_mod(100, 5, false, &rules);
        assert!(mod_100_buy < 1.0);

        // At CHA 100, bonus markup for selling (> 1.0)
        let mod_100_sell = calc_new_price_mod(100, 5, true, &rules);
        assert!(mod_100_sell > 1.0);

        // At CHA 50, penalty markup for buying (> 1.0)
        let mod_50_buy = calc_new_price_mod(50, 5, false, &rules);
        assert!(mod_50_buy > 1.0);

        // At CHA 50, penalty discount for selling (< 1.0)
        let mod_50_sell = calc_new_price_mod(50, 5, true, &rules);
        assert!(mod_50_sell < 1.0);

        // Apprehensive faction (>= 6)
        // Neutral point shifts to 103
        let mod_app_103 = calc_new_price_mod(103, 6, false, &rules);
        assert!((mod_app_103 - 1.0).abs() < 1e-4);

        let mod_app_75_buy = calc_new_price_mod(75, 6, false, &rules);
        assert!(mod_app_75_buy > 1.0);
    }

    #[test]
    fn test_calc_classic_price_mod_cases() {
        // Indifferent faction, cha 100, no greed
        let p_buy = calc_classic_price_mod(100, 5, 0, false);
        let p_sell = calc_classic_price_mod(100, 5, 0, true);
        assert!(p_buy > 0.0);
        assert!(p_sell > 0.0);
        // an apprehensive customer of charisma 60: the C++ computes it in double and rounds once; the rate the
        // window carries is 0x3fb67556 as the upstream zone sent it (the differential scenario `tmerchc`)
        let m = calc_classic_price_mod(60, 6, 0, true);
        assert_eq!((1.0f32 / (1.0 * m)).to_bits(), 0x3fb67556);
    }

    /// `Handle_OP_ShopPlayerBuy`: `int single_price` truncates after the sell rate, the sell cost modifier and the
    /// price modifier. Before, the fractions were kept to the end and the price came out one copper higher.
    #[test]
    fn the_buy_price_truncates_at_every_step() {
        let rules = Rules::default();
        assert_eq!(calc_buy_price(5, 0.75, 1, 1, 1.1, &rules), 3);
    }

    /// `Handle_OP_ShopPlayerSell`: the `uint32 price` truncates; the `price += 0.5` after it rounds nothing. Before,
    /// the sale was rounded up (a copper more).
    #[test]
    fn the_sell_price_truncates() {
        let rules = Rules::default();
        // 3 * 1.0 * 0.95 = 2.85
        assert_eq!(calc_sell_price(3, 1, 1.0, &rules), 2);
    }

    #[test]
    fn test_calc_buy_and_sell_prices() {
        let rules = Rules::default();
        // Item price 1000, sell rate 1.0, SellCostMod 1.05
        let buy_price = calc_buy_price(1000, 1.0, 1, 1, 1.0, &rules);
        assert_eq!(buy_price, 1050);

        // 3 items bought
        let buy_3 = calc_buy_price(1000, 1.0, 3, 1, 1.0, &rules);
        assert_eq!(buy_3, 3150);

        // Charged item (max_charges > 1) pays single price
        let buy_charged = calc_buy_price(1000, 1.0, 5, 10, 1.0, &rules);
        assert_eq!(buy_charged, 1050);

        // Sell price: Item price 1000, BuyCostMod 0.95
        let sell_price = calc_sell_price(1000, 1, 1.0, &rules);
        assert_eq!(sell_price, 950);

        let sell_3 = calc_sell_price(1000, 3, 1.0, &rules);
        assert_eq!(sell_3, 2850);
    }

    /// The Merchant price rules: client_packet.cpp:14237-14241 (buy), :14435-14455 (sell) and client.cpp:4239
    /// `CalcNewPriceMod` with its charisma slopes and caps. An item of 1000 copper, a merchant's 1.0 sell rate.
    #[test]
    fn merchant_price_rules() {
        let with = |name: &str, value: &str| {
            let mut r = Rules::default();
            assert!(r.set(name, value), "{name}");
            r
        };
        // buy with a price modifier of 1.5, sell with one of 0.5
        let buy = |r: &Rules| calc_buy_price(1000, 1.0, 1, 1, 1.5, r);
        let sell = |r: &Rules| calc_sell_price(1000, 1, 0.5, r);
        for (name, value, bought, sold) in [
            ("Merchant:SellCostMod", "1.05", 1575, 475),
            ("Merchant:SellCostMod", "2.0", 3000, 475),
            ("Merchant:BuyCostMod", "0.5", 1575, 250),
            ("Merchant:UsePriceMod", "false", 1050, 950),
            // the classic price formula replaces both cost modifiers
            ("Merchant:UseClassicPriceMod", "true", 1500, 500),
        ] {
            let r = with(name, value);
            assert_eq!((buy(&r), sell(&r)), (bought, sold), "{name} {value}");
        }
        // (charisma, faction level): 10 over the neutral 103 of an apprehensive one, 10 under it, and the same
        // around the 75 of the rest; 4 percent is the most either way
        for (name, value, cha, faction, expected) in [
            ("Merchant:ChaBonusMod", "3.45", 113, 6, 0.986_2),
            ("Merchant:ChaBonusMod", "20", 113, 6, 0.96),
            ("Merchant:PriceBonusPct", "8", 133, 6, 0.92),
            ("Merchant:PriceBonusPct", "8", 105, 5, 0.92),
            ("Merchant:ChaPenaltyMod", "1.52", 93, 6, 1.006_08),
            ("Merchant:ChaPenaltyMod", "20", 93, 6, 1.04),
            ("Merchant:PricePenaltyPct", "8", 33, 6, 1.08),
            ("Merchant:PricePenaltyPct", "8", 5, 5, 1.08),
        ] {
            let got = calc_new_price_mod(cha, faction, false, &with(name, value));
            assert!((got - expected).abs() < 1e-4, "{name} {value}: {got}");
        }
    }

    #[test]
    fn test_money_helpers() {
        let rules = Rules::default();
        let mut cl = Client::new("127.0.0.1:12345".parse().unwrap(), 0x7f000001, &rules);
        // Start with 1 plat = 1000 copper
        cl.pp.platinum = 1;
        cl.pp.gold = 0;
        cl.pp.silver = 0;
        cl.pp.copper = 0;
        assert_eq!(cl.get_carried_money(), 1000);

        // Take 450 copper -> should leave 0 plat, 5 gold, 5 silver, 0 copper = 550 copper
        assert!(cl.take_money_from_pp(450, false));
        assert_eq!({ cl.pp.platinum }, 0);
        assert_eq!({ cl.pp.gold }, 5);
        assert_eq!({ cl.pp.silver }, 5);
        assert_eq!({ cl.pp.copper }, 0);
        assert_eq!(cl.get_carried_money(), 550);

        // Cannot take more than total
        assert!(!cl.take_money_from_pp(600, false));
        assert_eq!(cl.get_carried_money(), 550);

        // Add 1500 copper -> 1 plat, 5 gold
        cl.add_money_to_pp(1500, false);
        assert_eq!(cl.get_carried_money(), 2050);
        assert_eq!({ cl.pp.platinum }, 1);
        assert_eq!({ cl.pp.gold }, 10); // 5 + 5
        assert_eq!({ cl.pp.silver }, 5);
        assert_eq!({ cl.pp.copper }, 0);
    }

    /// The window a player has open shows the old list after `#reload merchants`: a slot that is gone
    /// gives nothing and takes no money.
    #[tokio::test]
    async fn an_open_window_cannot_buy_a_slot_a_reload_removed() {
        let (mut s, id, npc) = shop_fixture(vec![row(1, |_| {})]);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .merchant_session_entity_id = u32::from(npc);
        s.merchants.permanent.insert(77, vec![row(2, |_| {})]);
        let buy = Merchant_Sell_Struct {
            npcid: u32::from(npc),
            playerid: u32::from(id),
            itemslot: 1,
            unknown12: 0,
            quantity: 1,
            price: 0,
        };
        s.handle_shop_player_buy(id, pod::bytes(&buy)).await;
        let c = &s.entity.clients[&id];
        assert_eq!({ c.pp.platinum }, 10);
        assert!(c.items.inv.get(23).is_none());
        assert!(c.outbox.iter().any(|(o, _)| *o == OP_ShopDelItem));
    }

    /// A merchant sale or purchase of the fixture's client, saving to `db`.
    async fn coin_trade(db: &crate::db::Db, buy: bool, loaded: (bool, bool)) -> (Server, u16) {
        let (mut s, id, npc) = shop_fixture(vec![row(1, |_| {})]);
        s.writer = crate::writer::DbWriter::new(db.clone());
        s.writer.set_sync(true);
        s.db = db.clone();
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.character_id = 9;
        c.client_data_loaded = true;
        (c.currency_loaded, c.items.loaded) = loaded;
        s.load_items(vec![1001]).await;
        if buy {
            let buy = Merchant_Sell_Struct {
                npcid: u32::from(npc),
                playerid: u32::from(id),
                itemslot: 1,
                unknown12: 0,
                quantity: 1,
                price: 0,
            };
            s.handle_shop_player_buy(id, pod::bytes(&buy)).await;
        } else {
            let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            (d.ID, d.Price, d.NoDrop) = (1005, 1000, 1);
            let inst = ItemInstance::new(std::sync::Arc::new(d), 0, &mut s.items.serials);
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.items.inv.inv.insert(23, inst);
            let sell = Merchant_Purchase_Struct {
                npcid: u32::from(npc),
                itemslot: 23,
                quantity: 1,
                price: 0,
            };
            s.handle_shop_player_sell(id, pod::bytes(&sell)).await;
        }
        (s, id)
    }

    /// The item and the coin are one transaction, bought or sold.
    #[tokio::test]
    async fn a_coin_trade_saves_the_item_and_the_coin_together_or_neither() {
        // the purchase's item cannot be written
        crate::itest::with_scratch(&[("character_currency", "1=0")], |db| async move {
            db.raw(&format!("DROP TABLE IF EXISTS {}", db.t("inventory")))
                .await;
            let (s, id) = coin_trade(&db, true, (true, true)).await;
            assert!({ s.entity.clients[&id].pp.platinum } < 10, "bought");
            let coins = format!("SELECT id FROM {}", db.t("character_currency"));
            assert!(db.raw(&coins).await.is_empty(), "the coin was saved");
        })
        .await;
        // the sale's coin cannot be written: the item stays, whatever `Save` does afterwards
        crate::itest::with_scratch(&[("inventory", "1=0")], |db| async move {
            db.raw(&format!(
                "DROP TABLE IF EXISTS {}",
                db.t("character_currency")
            ))
            .await;
            db.raw(&format!(
                "INSERT INTO {} (character_id, slot_id, item_id) VALUES (9, 23, 1005)",
                db.t("inventory")
            ))
            .await;
            let (s, id) = coin_trade(&db, false, (true, true)).await;
            assert!(s.entity.clients[&id].items.inv.get(23).is_none(), "sold");
            // the trade's job and `Save(1)` behind it (client_packet.cpp)
            assert!(s.writer.submitted(9) >= 2, "{}", s.writer.submitted(9));
            let rows = format!("SELECT item_id FROM {}", db.t("inventory"));
            assert_eq!(db.raw(&rows).await.len(), 1, "the item was deleted");
        })
        .await;
    }

    /// Coin that was never read, or an inventory that was never loaded: no coin row is written.
    #[tokio::test]
    async fn an_unloaded_coin_or_inventory_writes_no_coin() {
        crate::itest::with_scratch(&[("character_currency", "1=0")], |db| async move {
            for loaded in [(false, true), (true, false)] {
                coin_trade(&db, true, loaded).await;
                let coins = format!("SELECT id FROM {}", db.t("character_currency"));
                assert!(db.raw(&coins).await.is_empty(), "{loaded:?}");
            }
        })
        .await;
    }

    /// Character 991003 with 10 platinum and `charges` of a ware to sell (more than one: a stack), rows
    /// and all, the writes queued as in a running zone: (server, client, merchant, slot, the sale of one).
    pub(crate) async fn a_seller(
        db: &crate::db::Db,
        charges: i16,
    ) -> (Server, u16, u16, i16, Merchant_Purchase_Struct) {
        let (mut s, id, npc) = shop_fixture(vec![]);
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        std::sync::Arc::make_mut(&mut n.npc_type).keeps_sold_items = true;
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        (d.ID, d.NoDrop, d.Price, d.SellRate) = (1001, 1, 1000, 1.0);
        (d.Stackable, d.StackSize) = (u8::from(charges > 1), 20);
        let ware = ItemInstance::new(std::sync::Arc::new(d), charges, &mut s.items.serials);
        let slot = crate::inventory_profile::invslot::GENERAL_BEGIN;
        let c = s.cl(id).unwrap();
        (c.character_id, c.account_id) = (991003, 2);
        (c.client_data_loaded, c.data_loaded, c.currency_loaded) = (true, true, true);
        c.items.loaded = true;
        c.items.inv.put_item(slot, ware);
        for (table, row) in [
            (
                "character_data",
                "(id, account_id, name) VALUES (991003, 2, 'zzseller')".to_string(),
            ),
            (
                "character_currency",
                "(id, platinum) VALUES (991003, 10)".to_string(),
            ),
            (
                "inventory",
                format!(
                    "(character_id, slot_id, item_id, charges, custom_data, guid) \
                     VALUES (991003, {slot}, 1001, {charges}, '', 0)"
                ),
            ),
        ] {
            db.raw(&format!("INSERT INTO {} {row}", db.t(table))).await;
        }
        s.db = db.clone();
        s.writer = crate::writer::DbWriter::new(db.clone());
        let sell = Merchant_Purchase_Struct {
            npcid: u32::from(npc),
            itemslot: slot as u32,
            quantity: 1,
            price: 0,
        };
        (s, id, npc, slot, sell)
    }

    pub(crate) const SELLER_TABLES: &[(&str, &str)] = &[
        ("inventory", ""),
        ("character_currency", ""),
        ("character_data", ""),
        ("character_tribute", ""),
        ("merchantlist_temp", ""),
    ];

    /// The coin of the seller's row, in copper.
    pub(crate) async fn coin_row(db: &crate::db::Db) -> i64 {
        let sql = format!(
            "SELECT platinum * 1000 + gold * 100 + silver * 10 + copper FROM {} WHERE id = 991003",
            db.t("character_currency")
        );
        let rows = db.raw(&sql).await;
        std::str::from_utf8(rows[0][0].as_ref().unwrap())
            .unwrap()
            .parse()
            .unwrap()
    }

    /// The `OP_ShopPlayerSell` answers: (item slot, price).
    fn sale_answers(s: &Server, id: u16) -> Vec<(u32, u32)> {
        let word = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_ShopPlayerSell)
            .map(|(_, b)| (word(b, 4), word(b, 12)))
            .collect()
    }

    /// A negative npc_faction_id is a special primary faction (`GetPrimaryFaction`): -4 scowls at players and keeps
    /// the window shut, -5 is indifferent, lists its wares, buys and sells.
    #[tokio::test]
    async fn a_special_faction_merchant_refuses_or_trades_by_its_special_faction() {
        crate::itest::with_scratch(SELLER_TABLES, |db| async move {
            let (mut s, id, npc, slot, sell) = a_seller(&db, 1).await;
            s.zone.as_mut().unwrap().can_combat = true;
            s.merchants.permanent.insert(77, vec![row(1, |_| {})]);
            let click = MerchantClick_Struct {
                npc_id: u32::from(npc),
                ..pod::zeroed()
            };
            let set = |s: &mut Server, f: i32| {
                let n = s.entity.npcs.get_mut(&npc).unwrap();
                std::sync::Arc::make_mut(&mut n.npc_type).combat.faction = f;
            };
            set(&mut s, -4);
            s.handle_shop_request(id, pod::bytes(&click)).await;
            assert_eq!(shop_answer(&mut s, id), Some(MERCHANT_CLOSE));
            set(&mut s, -5);
            s.handle_shop_request(id, pod::bytes(&click)).await;
            let listed = s.entity.clients[&id]
                .outbox
                .iter()
                .filter(|(op, _)| *op == OP_ItemPacket)
                .count();
            assert_eq!(listed, 1);
            assert_eq!(shop_answer(&mut s, id), Some(MERCHANT_OPEN));

            let start = s.entity.clients[&id].get_carried_money();
            s.handle_shop_player_sell(id, pod::bytes(&sell)).await;
            s.finish_one().await;
            s.run_deferred().await;
            let sold = s.entity.clients[&id].get_carried_money();
            assert!(sold > start, "{start} {sold}");
            assert!(s.entity.clients[&id].items.inv.get(slot).is_none());

            let buy = Merchant_Sell_Struct {
                npcid: u32::from(npc),
                playerid: u32::from(id),
                itemslot: 1,
                unknown12: 0,
                quantity: 1,
                price: 0,
            };
            s.load_items(vec![1001]).await;
            s.handle_shop_player_buy(id, pod::bytes(&buy)).await;
            let c = &s.entity.clients[&id];
            assert!(c.get_carried_money() < sold);
            let cursor = crate::inventory_profile::invslot::slotCursor;
            assert!(c.items.inv.get(slot).or(c.items.inv.get(cursor)).is_some());
        })
        .await;
    }

    /// A refused item whose bag is gone by the answer goes to the cursor.
    #[tokio::test]
    async fn a_refused_sale_from_a_bag_that_is_gone_goes_to_the_cursor() {
        use crate::inventory_profile::{InventoryProfile, invslot};
        let (mut s, id, npc) = shop_fixture(vec![]);
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1001;
        let ware = ItemInstance::new(std::sync::Arc::new(d), 1, &mut s.items.serials);
        s.cl(id).unwrap().items.loaded = true;
        let slot = InventoryProfile::calc_slot_id2(invslot::GENERAL_BEGIN, 0);
        s.give_back_sale(id, npc, slot, 0, ware).await;
        let inv = &s.entity.clients[&id].items.inv;
        assert!(inv.get(slot).is_none());
        assert_eq!(inv.get(invslot::slotCursor).map(|i| i.id()), Some(1001));
    }

    /// Selling takes the whole item, so one with augments or with things in it is not bought.
    /// Before, the augments and the bag's contents were destroyed.
    #[tokio::test]
    async fn an_item_that_holds_others_is_not_bought() {
        let (mut s, id, npc) = shop_fixture(vec![]);
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1001;
        d.NoDrop = 1;
        let d = std::sync::Arc::new(d);
        let mut item = ItemInstance::new(d.clone(), 1, &mut s.items.serials);
        item.contents
            .insert(0, ItemInstance::new(d, 1, &mut s.items.serials));
        s.cl(id).unwrap().items.inv.put_item(23, item);
        let sell = Merchant_Purchase_Struct {
            npcid: u32::from(npc),
            itemslot: 23,
            quantity: 1,
            price: 0,
        };
        s.handle_shop_player_sell(id, pod::bytes(&sell)).await;
        assert!(s.cl(id).unwrap().items.inv.get(23).is_some());
        assert_eq!(sale_answers(&s, id), [(u32::MAX, 0)]);
    }

    /// A bag with nothing in it and sockets with no augment are nothing to lose: the item sells.
    #[tokio::test]
    async fn an_empty_bag_and_empty_sockets_still_sell() {
        for bag in [true, false] {
            crate::itest::with_scratch(SELLER_TABLES, |db| async move {
                let (mut s, id, _, slot, sell) = a_seller(&db, 1).await;
                let ware = s.cl(id).unwrap().items.inv.inv.get_mut(&slot).unwrap();
                let d = std::sync::Arc::make_mut(&mut ware.item);
                if bag {
                    (d.ItemClass, d.BagSlots) = (1, 10);
                } else {
                    d.AugSlotType[0] = 7;
                }
                s.handle_shop_player_sell(id, pod::bytes(&sell)).await;
                s.finish_one().await;
                s.run_deferred().await;
                assert!(s.cl(id).unwrap().items.inv.get(slot).is_none(), "bag {bag}");
            })
            .await;
        }
    }

    /// EVENT_MERCHANT_SELL runs while the sold item is still in its slot (client_packet.cpp:14526, before
    /// DeleteItemInInventory).
    #[tokio::test]
    async fn the_sell_script_still_finds_the_item() {
        crate::itest::with_scratch(SELLER_TABLES, |db| async move {
            let (mut s, id, _, slot, sell) = a_seller(&db, 1).await;
            let script = format!(
                "function event_merchant_sell(e) e.self:SetEntityVariable('held', tostring(e.self:GetItemIDAt({slot}))) end\n"
            );
            let dir = crate::quest_events_raised::scripts(&mut s, &[("global/player.lua", &script)]);
            s.handle_shop_player_sell(id, pod::bytes(&sell)).await;
            s.finish_one().await;
            s.run_deferred().await;
            s.quest_flush().await;
            assert_eq!(crate::quest_events_raised::var(&s, id, "held").as_deref(), Some("1001"));
            let _ = std::fs::remove_dir_all(dir);
        })
        .await;
    }

    /// A sale the database refuses: no coin, the item (all of the stack) stays, and the player is told
    /// so, also one who died meanwhile; no coin either when the seller left before the answer.
    #[tokio::test]
    async fn a_refused_sale_pays_nothing_and_says_so() {
        for (charges, then) in [(1, ""), (1, "leaves"), (5, ""), (1, "dies")] {
            crate::itest::with_scratch(SELLER_TABLES, move |db| async move {
                let (mut s, mut id, _, slot, sell) = a_seller(&db, charges).await;
                let before = s.entity.clients[&id].get_carried_money();
                // the item's row (or, for a stack that stays, the coin's) cannot be written
                let (table, when, column) = if charges > 1 {
                    ("character_currency", "BEFORE INSERT", "NEW.id")
                } else {
                    ("inventory", "BEFORE DELETE", "OLD.character_id")
                };
                let table = db.t(table);
                db.raw(&format!(
                    "CREATE TRIGGER {table}_kept {when} ON {table} FOR EACH ROW \
                     BEGIN IF {column} = 991003 THEN SIGNAL SQLSTATE '45000'; END IF; END"
                ))
                .await;
                s.handle_shop_player_sell(id, pod::bytes(&sell)).await;
                if then == "leaves" {
                    s.client_save(id, 2).await;
                    s.entity.clients.remove(&id);
                }
                // a death moves the client to a new entity id
                if then == "dies" {
                    id = s.entity.rekey_client(id).unwrap();
                }
                s.finish_one().await;
                s.run_deferred().await;
                let _ = s.writer.hold_all().await;
                assert_eq!(coin_row(&db).await, 10_000, "the refused sale paid");
                let temp = format!("SELECT itemid FROM {}", db.t("merchantlist_temp"));
                assert!(db.raw(&temp).await.is_empty(), "the merchant has it too");
                if then == "leaves" {
                    return;
                }
                let c = &s.entity.clients[&id];
                assert_eq!(c.get_carried_money(), before);
                assert_eq!(c.items.inv.get(slot).map(|i| i.charges), Some(charges));
                assert_eq!(sale_answers(&s, id), [(u32::MAX, 0)]);
            })
            .await;
        }
    }

    /// Two sales from one stack, the second made before the first is answered: each is paid once.
    #[tokio::test]
    async fn two_sales_pending_at_once_are_each_paid_once() {
        crate::itest::with_scratch(SELLER_TABLES, |db| async move {
            use mysql_async::prelude::Queryable;
            let (mut s, id, npc, slot, sell) = a_seller(&db, 5).await;
            let price_mod = s.get_client_price_mod(id, npc, true);
            let price = calc_sell_price(1000, 1, price_mod, &s.rules);
            let before = s.entity.clients[&id].get_carried_money();
            let mut lock = db.conn().await.unwrap();
            lock.query_drop("BEGIN").await.unwrap();
            let cur = db.t("character_currency");
            lock.query_drop(format!("SELECT id FROM {cur} WHERE id = 991003 FOR UPDATE"))
                .await
                .unwrap();
            s.handle_shop_player_sell(id, pod::bytes(&sell)).await;
            s.handle_shop_player_sell(id, pod::bytes(&sell)).await;
            assert!(sale_answers(&s, id).is_empty());
            lock.query_drop("COMMIT").await.unwrap();
            for _ in 0..2 {
                s.finish_one().await;
                s.run_deferred().await;
            }
            let _ = s.writer.hold_all().await;
            assert_eq!(coin_row(&db).await, 10_000 + 2 * i64::from(price));
            let c = &s.entity.clients[&id];
            assert_eq!(c.get_carried_money(), before + 2 * u64::from(price));
            assert_eq!(c.items.inv.get(slot).map(|i| i.charges), Some(3));
            assert_eq!(sale_answers(&s, id), [(sell.itemslot, price); 2]);
            let sql = format!("SELECT charges FROM {}", db.t("inventory"));
            assert_eq!(db.raw(&sql).await[0][0].as_deref(), Some(&b"3"[..]));
        })
        .await;
    }

    /// A sale whose write waits (a locked row): the zone does not, nobody is paid before the answer,
    /// and then the coin is there once, also for a seller who left or died before it.
    #[tokio::test]
    async fn a_slow_sale_holds_nobody_up_and_pays_once() {
        for then in ["", "leaves", "dies"] {
            crate::itest::with_scratch(SELLER_TABLES, move |db| async move {
                use mysql_async::prelude::Queryable;
                let (mut s, mut id, npc, _, sell) = a_seller(&db, 1).await;
                let price_mod = s.get_client_price_mod(id, npc, true);
                let price = calc_sell_price(1000, 1, price_mod, &s.rules);
                assert!(price > 0);
                let before = s.entity.clients[&id].get_carried_money();
                let mut lock = db.conn().await.unwrap();
                lock.query_drop("BEGIN").await.unwrap();
                let cur = db.t("character_currency");
                lock.query_drop(format!("SELECT id FROM {cur} WHERE id = 991003 FOR UPDATE"))
                    .await
                    .unwrap();
                let soon = std::time::Duration::from_secs(5);
                tokio::time::timeout(soon, s.handle_shop_player_sell(id, pod::bytes(&sell)))
                    .await
                    .expect("the zone waited for the sale's write");
                assert_eq!(s.entity.clients[&id].get_carried_money(), before);
                assert!(sale_answers(&s, id).is_empty());
                if then == "leaves" {
                    tokio::time::timeout(soon, s.client_save(id, 2))
                        .await
                        .expect("the leaving save waited");
                    s.entity.clients.remove(&id);
                }
                if then == "dies" {
                    id = s.entity.rekey_client(id).unwrap();
                }
                lock.query_drop("COMMIT").await.unwrap();
                s.finish_one().await;
                s.run_deferred().await;
                let _ = s.writer.hold_all().await;
                assert_eq!(coin_row(&db).await, 10_000 + i64::from(price), "{then}");
                if then != "leaves" {
                    let now = s.entity.clients[&id].get_carried_money();
                    assert_eq!(now, before + u64::from(price));
                    assert_eq!(sale_answers(&s, id), [(sell.itemslot, price)]);
                }
            })
            .await;
        }
    }
}
