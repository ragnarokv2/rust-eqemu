//! The bazaar search window (common/bazaar.cpp `Bazaar::GetSearchResults`; zone/trading.cpp
//! `DoBazaarSearch`, `DoBazaarInspect`, `SendBazaarWelcome`, `SendBulkBazaarTraders`,
//! `SendBazaarDone`, `SendBazaarDeliveryCosts`; client_packet.cpp `Handle_OP_BazaarSearch`,
//! `Handle_OP_BazaarInspect`). RoF2 only.
//!
//! The search runs over the `trader` rows (what traders in this zone instance, or any trader, have
//! for sale) and the items table, and answers with the cereal archive the RoF2 encoder turns into
//! the result list. A purchase out of the search window by parcel is in the parcel system.
//!
//! With `Bazaar:UseAlternateBazaarSearch` the traders of another shard are answered under a shard trader id.

use eq_db_repos::tables::items::Items;
use eq_db_repos::tables::trader::Trader;
use eq_rof2::cereal::{BazaarResult, bazaar_results_write};
use eq_rof2::ops::*;
use eq_rof2::structs::emu::{
    BazaarDeliveryCost_Struct, BazaarInspect_Struct, BazaarSearchCriteria_Struct,
    BazaarWelcome_Struct,
};
use std::future::Future;

use crate::Server;
use crate::db::Db;
use crate::db::ok;
use crate::inventory::{chat_color, packet_type};
use crate::inventory_profile::invslot;
use crate::item_data::{player_class_bit, player_race_bit};
use crate::log;
use crate::trader::BAZAAR_TRADER_LIMIT;

/// BazaarTraderBarterActions
const BAZAAR_SEARCH: u32 = 7;
const WELCOME_MESSAGE: u32 = 9;
const BAZAAR_INSPECT: u32 = 18;
const FIRST_OPEN_SEARCH: u32 = 26;
const DELIVERY_COST_UPDATE: u32 = 29;
/// BazaarSearchDone
const BAZAAR_SEARCH_DONE: u32 = 12;
/// BazaarSearchScopes
const LOCAL_SCOPE: u32 = 0;
const NON_ROF_BAZAAR_SEARCH_SCOPE: u32 = 99;
/// `Zones::BAZAAR`
const BAZAAR_ZONE: u32 = crate::trader::BAZAAR_ZONE_ID;
/// `TraderRepository::TRADER_CONVERT_ID`: with Bazaar:UseAlternateBazaarSearch a trader id this large names a bazaar
/// shard (the id plus the shard's instance id), not a character
pub(crate) const TRADER_CONVERT_ID: u32 = 4_000_000_000;

/// The trader id of a search result: with Bazaar:UseAlternateBazaarSearch a trader of another shard (or any trader
/// seen from outside the bazaar, or a search by shard) is named by its shard's pseudo trader id.
pub(crate) fn result_trader_id(
    alt: bool,
    convert: bool,
    (zone_id, instance_id): (u32, u32),
    (char_id, trader_instance): (u32, u32),
) -> u32 {
    if alt && (convert || zone_id != BAZAAR_ZONE || trader_instance != instance_id) {
        TRADER_CONVERT_ID.wrapping_add(trader_instance)
    } else {
        char_id
    }
}

/// The pseudo traders `SendBulkBazaarTraders` adds for the shards the client is not in (every shard counts in the
/// numbering, "Bazaar Shard n").
pub(crate) fn shard_traders(
    zone_id: u32,
    instance: u32,
    shards: &[u32],
) -> Vec<eq_db_repos::ext::bazaar::DistinctTrader> {
    shards
        .iter()
        .enumerate()
        .filter(|&(_, &s)| zone_id != BAZAAR_ZONE || instance != s)
        .map(|(n, &s)| eq_db_repos::ext::bazaar::DistinctTrader {
            entity_id: 0,
            trader_id: TRADER_CONVERT_ID + s,
            trader_name: format!("Bazaar Shard {}", n + 1),
            zone_id: BAZAAR_ZONE,
            zone_instance_id: s,
        })
        .collect()
}

/// ItemType -> the `items` condition of the search type (item_search_types_new)
fn item_type_condition(t: u32) -> Option<&'static str> {
    Some(match t {
        31 => " AND (items.itemclass = 2 or items.itemclass = 31)",
        67 => " AND (items.itemclass = 1 or items.itemclass = 67)",
        46 => " AND (items.scrolleffect > 0 && items.scrolleffect < 65000)",
        47 => " AND items.worneffect = 998",
        48 => " AND (items.worneffect >= 1298 && items.worneffect <= 1307)",
        49 => " AND items.focuseffect > 0",
        10 => " AND items.itemtype = 10",
        3 => " AND items.itemtype = 3",
        2 => " AND items.itemtype = 2",
        0 => " AND items.itemtype = 0",
        4 => " AND items.itemtype = 4",
        1 => " AND items.itemtype = 1",
        5 => " AND items.itemtype = 5",
        8 => " AND items.itemtype = 8",
        11 => " AND items.itemtype = 11",
        14 => " AND items.itemtype = 14",
        15 => " AND items.itemtype = 15",
        16 => " AND items.itemtype = 16",
        17 => " AND items.itemtype = 17",
        18 => " AND items.itemtype = 18",
        19 => " AND (items.itemtype = 19 OR items.itemtype = 7)",
        20 => " AND items.itemtype = 20",
        21 => " AND items.itemtype = 21",
        25 => " AND items.itemtype = 25",
        23 => " AND items.itemtype = 23",
        24 => " AND items.itemtype = 24",
        26 => " AND items.itemtype = 26",
        27 => " AND items.itemtype = 27",
        29 => " AND items.itemtype = 29",
        32 => " AND items.itemtype = 32",
        33 => " AND items.itemtype = 33",
        35 => " AND items.itemtype = 35",
        38 => " AND items.itemtype = 38",
        45 => " AND items.itemtype = 45",
        54 => " AND items.itemtype = 54",
        57 => " AND items.itemtype = 57",
        65 => " AND items.itemtype = 65",
        66 => " AND items.itemtype = 66",
        _ => return None,
    })
}

/// STAT_* -> (the `items` column, the skill of `skillmodtype` or 0) (item_stat_searches_new)
fn item_stat_column(stat: u32) -> Option<(&'static str, u32)> {
    Some(match stat {
        14 => (" items.ac", 0),
        2 => (" items.aagi", 0),
        6 => (" items.acha", 0),
        3 => (" items.adex", 0),
        4 => (" items.aint", 0),
        1 => (" items.asta", 0),
        0 => (" items.astr", 0),
        5 => (" items.awis", 0),
        8 => (" items.cr", 0),
        11 => (" items.dr", 0),
        9 => (" items.fr", 0),
        7 => (" items.mr", 0),
        10 => (" items.pr", 0),
        13 => (" items.hp", 0),
        12 => (" items.mana", 0),
        15 => (" items.endur", 0),
        16 => (" items.attack", 0),
        17 => (" items.regen", 0),
        18 => (" items.manaregen", 0),
        19 => (" items.haste", 0),
        20 => (" items.damageshield", 0),
        22 => (" items.dsmitigation", 0),
        23 => (" items.healamt", 0),
        24 => (" items.spelldmg", 0),
        25 => (" items.clairvoyance", 0),
        26 => (" items.heroic_agi", 0),
        27 => (" items.heroic_cha", 0),
        28 => (" items.heroic_dex", 0),
        29 => (" items.heroic_int", 0),
        30 => (" items.heroic_sta", 0),
        31 => (" items.heroic_str", 0),
        32 => (" items.heroic_wis", 0),
        33 => (" items.skillmodvalue", 10),
        34 => (" items.backstabdmg", 8),
        35 => (" items.skillmodvalue", 21),
        36 => (" items.skillmodvalue", 23),
        37 => (" items.skillmodvalue", 26),
        38 => (" items.skillmodvalue", 30),
        39 => (" items.skillmodvalue", 38),
        40 => (" items.skillmodvalue", 52),
        41 => (" items.skillmodvalue", 74),
        _ => return None,
    })
}

/// GetPlayerRaceBit(GetRaceIDFromPlayerRaceValue(race)) (an unknown value is Race::Doug: no bit)
fn race_value_bit(race: u32) -> u32 {
    let id = match race {
        1..=12 => race as u16,
        13 => 128,
        14 => 130,
        15 => 330,
        16 => 522,
        _ => 0,
    };
    u32::from(player_race_bit(id))
}

impl Server {
    /// Bazaar::GetSearchResults
    fn bazaar_search_results(
        &self,
        s: &BazaarSearchCriteria_Struct,
        zone_id: u32,
        instance_id: u32,
    ) -> impl Future<Output = Vec<BazaarResult>> + Send + 'static {
        let (scope, trader_id, entity_id) = (s.search_scope, s.trader_id, s.trader_entity_id);
        let (item_stat, slot, kind, race, class) =
            (s.item_stat, s.slot, s.r#type, s.race, s._class);
        let (min_cost, max_cost, min_level, max_level) =
            (s.min_cost, s.max_cost, s.min_level, s.max_level);
        let (max_results, augment) = (s.max_results, s.augment);
        let item_name = {
            let n = s.item_name;
            String::from_utf8_lossy(&crate::pod::cstr(&n)).into_owned()
        };
        log!(
            Trading,
            "Searching for items with search criteria - item_name [{item_name}] min_cost [{min_cost}] max_cost [{max_cost}] min_level [{min_level}] max_level [{max_level}] max_results [{max_results}] augment [{augment}] trader_entity_id [{entity_id}] trader_id [{trader_id}] search_scope [{scope}]"
        );

        let alt = self.rules.b("Bazaar:UseAlternateBazaarSearch");
        let mut convert = false;
        let mut trader_criteria = String::from("TRUE");
        let mut field_criteria = String::from("FALSE");
        let mut where_criteria = String::from(" TRUE ");

        if scope == NON_ROF_BAZAAR_SEARCH_SCOPE {
            trader_criteria += &format!(
                " AND trader.char_entity_id = {entity_id} AND trader.char_zone_id = {BAZAAR_ZONE} AND trader.char_zone_instance_id = {instance_id}"
            );
        } else if scope == LOCAL_SCOPE {
            trader_criteria += &format!(
                " AND trader.char_zone_id = {zone_id} AND trader.char_zone_instance_id = {instance_id}"
            );
        } else if trader_id > 0 {
            if alt && trader_id >= TRADER_CONVERT_ID {
                convert = true;
                trader_criteria += &format!(
                    " AND trader.char_zone_id = {BAZAAR_ZONE} AND trader.char_zone_instance_id = {}",
                    trader_id - TRADER_CONVERT_ID
                );
            } else {
                trader_criteria += &format!(" AND trader.char_id = {trader_id}");
            }
        }
        if min_cost != 0 {
            trader_criteria += &format!(" AND trader.item_cost >= {}", min_cost.wrapping_mul(1000));
        }
        if max_cost != 0 {
            trader_criteria += &format!(" AND trader.item_cost <= {}", max_cost as u64 * 1000);
        }

        if slot != u32::MAX && slot <= 22 {
            let bit = 1u32 << slot;
            where_criteria += &format!(" AND items.slots & {bit} = {bit}");
        }
        if kind != u32::MAX
            && let Some(c) = item_type_condition(kind)
        {
            where_criteria += c;
        }
        if race != u32::MAX {
            let bit = race_value_bit(race);
            where_criteria += &format!(" AND items.races & {bit} = {bit}");
        }
        if class != u32::MAX {
            let bit = player_class_bit(class as u16);
            where_criteria += &format!(" AND items.classes & {bit} = {bit}");
        }
        if item_stat != u32::MAX
            && let Some((column, skill)) = item_stat_column(item_stat)
        {
            field_criteria = column.to_string();
            if skill != 0 {
                where_criteria += &format!(" AND items.skillmodtype = {skill} ");
            } else {
                where_criteria += &format!(" AND {column} > 0 ");
            }
        }
        if augment != 0 {
            where_criteria += &format!(
                " AND (items.augslot1type = {0} OR items.augslot2type = {0} OR items.augslot3type = {0} OR items.augslot4type = {0} OR items.augslot5type = {0} OR items.augslot6type = {0})",
                augment
            );
        }
        if min_level != 1 {
            where_criteria += &format!(" AND items.reclevel >= {min_level}");
        }
        if max_level != 100 {
            where_criteria += &format!(" AND items.reclevel <= {max_level}");
        }

        let db = self.db.clone();
        async move {
            bazaar_read(
                db,
                trader_criteria,
                item_name,
                field_criteria,
                where_criteria,
                max_results,
                (alt, convert, (zone_id, instance_id)),
            )
            .await
        }
    }

    /// Client::DoBazaarSearch
    async fn do_bazaar_search(&mut self, id: u16, criteria: &BazaarSearchCriteria_Struct) {
        let (zone_id, instance_id) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        // thousands of listings take 100 ms to read: off the loop
        let read = self.bazaar_search_results(criteria, zone_id, instance_id);
        // when the rows were asked for: a listing changed after this is out of date for the buyer
        let searched = crate::trader::unix_now();
        self.off_loop(id, read, move |s, results| {
            if results.is_empty() {
                s.send_bazaar_done(id, id as u32);
                return;
            }
            let mut b = BAZAAR_SEARCH.to_le_bytes().to_vec();
            b.extend(bazaar_results_write(&results));
            if let Some(c) = s.cl(id) {
                c.bazaar.transaction_date = searched;
                c.queue(OP_BazaarSearch, b);
            }
            s.send_bazaar_done(id, id as u32);
            s.send_bazaar_delivery_costs(id);
        })
        .await;
    }
}

/// The queries of Bazaar::GetSearchResults and the results built from their rows.
async fn bazaar_read(
    db: Db,
    trader_criteria: String,
    item_name: String,
    field_criteria: String,
    where_criteria: String,
    max_results: u32,
    (alt, convert, (zone_id, instance_id)): (bool, bool, (u32, u32)),
) -> Vec<BazaarResult> {
    let r = async {
        let mut c = db.conn().await?;
        let traders = db
            .repo::<Trader>()
            .get_bazaar_trader_details(&mut c, &trader_criteria, &db.t("character_data"))
            .await?;
        if traders.is_empty() {
            log!(Trading, "Bazaar - No traders found in bazaar search.");
            return Ok((traders, Default::default()));
        }
        let ids: Vec<String> = traders
            .iter()
            .map(|t| t.trader.item_id.to_string())
            .collect();
        let items = db
            .repo::<Items>()
            .get_items_for_bazaar_search(
                &mut c,
                &ids,
                &item_name,
                &field_criteria,
                &where_criteria,
                max_results,
            )
            .await?;
        Ok::<_, mysql_async::Error>((traders, items))
    }
    .await;
    let (traders, items) = ok(r, "Bazaar::GetSearchResults");
    let mut all = Vec::with_capacity(traders.len());
    for t in &traders {
        let Some(it) = items.get(&t.trader.item_id) else {
            continue;
        };
        let cut = |s: &str| -> Vec<u8> {
            let b = eq_db_repos::latin1_encode(s);
            b[..b.len().min(63)].to_vec()
        };
        all.push(BazaarResult {
            count: 1,
            trader_id: result_trader_id(
                alt,
                convert,
                (zone_id, instance_id),
                (t.trader.char_id, t.trader.char_zone_instance_id as u32),
            ),
            // r.item_id is never set upstream
            serial_number: t.trader.item_sn,
            cost: t.trader.item_cost,
            slot_id: t.trader.slot_id as u32,
            charges: t.trader.item_charges as u32,
            stackable: it.stackable,
            icon_id: it.icon,
            trader_zone_id: t.trader.char_zone_id,
            trader_zone_instance_id: t.trader.char_zone_instance_id,
            trader_entity_id: t.trader.char_entity_id,
            serial_number_rof: format!("{:016}", t.trader.item_sn).into_bytes(),
            item_name: cut(&it.name),
            trader_name: cut(&t.trader_name),
            item_stat: it.stats,
            ..Default::default()
        });
    }
    all.truncate(max_results as usize);
    log!(
        Trading,
        "Returning [{}] items from search results",
        all.len()
    );
    all
}

impl Server {
    /// Client::SendBazaarDone: BazaarReturnDone_Struct
    fn send_bazaar_done(&mut self, id: u16, trader_id: u32) {
        let mut b = Vec::with_capacity(20);
        b.extend(BAZAAR_SEARCH_DONE.to_le_bytes());
        b.extend(trader_id.to_le_bytes());
        for _ in 0..3 {
            b.extend(0xFFFF_FFFFu32.to_le_bytes());
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_BazaarSearch, b);
        }
    }

    /// Client::SendBazaarDeliveryCosts
    fn send_bazaar_delivery_costs(&mut self, id: u16) {
        let mut s: BazaarDeliveryCost_Struct = eq_rof2::pod::zeroed();
        s.action = DELIVERY_COST_UPDATE;
        s.voucher_delivery_cost = self.rules.i("Bazaar:VoucherDeliveryCost") as u16;
        s.parcel_deliver_cost = self.rules.r("Bazaar:ParcelDeliveryCostMod");
        if let Some(c) = self.cl(id) {
            c.queue(OP_BazaarSearch, eq_rof2::pod::to_vec(&s));
        }
    }

    /// Client::SendBazaarWelcome
    async fn send_bazaar_welcome(&mut self, id: u16) {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Trader>().get_welcome_data(&mut c).await
        }
        .await;
        let w = ok(r, "TraderRepository::GetWelcomeData");
        let mut s: BazaarWelcome_Struct = eq_rof2::pod::zeroed();
        s.action = WELCOME_MESSAGE;
        s.traders = w.count_of_traders;
        s.items = w.count_of_items;
        if let Some(c) = self.cl(id) {
            c.queue(OP_BazaarSearch, eq_rof2::pod::to_vec(&s));
        }
    }

    /// The instance ids of the bazaar shards: instance 0 and every `instance_list` row of the zone
    /// (`CharacterDataRepository::GetInstanceZonePlayerCounts`; its counts are not used).
    async fn bazaar_shards(&self) -> Vec<u32> {
        let rows = self
            .db
            .raw(&format!(
                "SELECT i.id FROM {} i WHERE i.zone IS NOT NULL AND i.zone = {BAZAAR_ZONE} ORDER BY i.id ASC",
                self.db.t("instance_list")
            ))
            .await;
        let mut shards = vec![0];
        shards.extend(rows.iter().filter_map(|r| {
            r.first()
                .and_then(|c| c.as_deref())
                .and_then(|c| String::from_utf8_lossy(c).trim().parse::<u32>().ok())
        }));
        shards
    }

    /// `TraderRepository::GetTraderByInstanceAndSerialnumber`: (character id, name) of the trader of a shard that
    /// has the item with that serial number. (The C++ puts the serial number in the SQL as text; here a number.)
    pub(crate) async fn trader_of_shard_item(
        &self,
        instance: u32,
        serial: u64,
    ) -> Option<(u32, String)> {
        let rows = self
            .db
            .raw(&format!(
                "SELECT t.id, t.char_id, c.name FROM {} AS t JOIN {} AS c ON c.id = t.char_id WHERE t.char_zone_id = {BAZAAR_ZONE} AND t.char_zone_instance_id = {instance} AND t.item_sn = {serial} LIMIT 1",
                self.db.t("trader"),
                self.db.t("character_data")
            ))
            .await;
        let r = rows.first()?;
        let cell = |i: usize| {
            r.get(i)
                .and_then(|c| c.as_deref())
                .map(|c| String::from_utf8_lossy(c).into_owned())
        };
        Some((cell(1)?.trim().parse().ok()?, cell(2).unwrap_or_default()))
    }

    /// Client::SendBulkBazaarTraders (the traders of this instance, up to the window's limit; with
    /// Bazaar:UseAlternateBazaarSearch the traders of the instance and a pseudo trader for every other shard)
    pub(crate) async fn send_bulk_bazaar_traders(&mut self, id: u16) {
        let (zone_id, instance) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let alt = self.rules.b("Bazaar:UseAlternateBazaarSearch");
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            let (inst, limit) = if alt {
                (Some(instance), None)
            } else {
                (None, Some(BAZAAR_TRADER_LIMIT))
            };
            if alt && zone_id != BAZAAR_ZONE {
                return Ok(Default::default());
            }
            db.repo::<Trader>()
                .get_distinct_traders(&mut c, inst, limit, &db.t("character_data"))
                .await
        }
        .await;
        let mut t = ok(r, "TraderRepository::GetDistinctTraders");
        if alt {
            for d in shard_traders(zone_id, instance, &self.bazaar_shards().await) {
                t.count += 1;
                t.name_length += d.trader_name.len() + 1;
                t.traders.push(d);
            }
        }
        let mut b = Vec::with_capacity(4 + 12 * t.count + t.name_length);
        b.extend((t.count as u32).to_le_bytes());
        for d in &t.traders {
            b.extend((d.zone_id as u16).to_le_bytes());
            b.extend((d.zone_instance_id as u16).to_le_bytes());
            b.extend(d.trader_id.to_le_bytes());
            b.extend(d.entity_id.to_le_bytes());
            b.extend(eq_db_repos::latin1_encode(&d.trader_name));
            b.push(0);
        }
        if let Some(c) = self.cl(id) {
            c.bazaar.trader_count = t.count as u32;
            c.queue(OP_TraderBulkSend, b);
        }
    }

    /// Client::DoBazaarInspect: the item as a link, with its augments
    async fn do_bazaar_inspect(&mut self, id: u16, i: &BazaarInspect_Struct) {
        let (mut trader_id, serial) = (i.trader_id, i.serial_number);
        // a shard's pseudo trader id: the character that has the item
        if self.rules.b("Bazaar:UseAlternateBazaarSearch") && trader_id >= TRADER_CONVERT_ID {
            let Some((cid, _)) = self
                .trader_of_shard_item(trader_id - TRADER_CONVERT_ID, u64::from(serial))
                .await
            else {
                log!(
                    Trading,
                    "Unable to convert trader id for {} and serial number {serial}.  Trader Buy aborted.",
                    trader_id - TRADER_CONVERT_ID
                );
                return;
            };
            trader_id = cid;
        }
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<Trader>()
                .get_where(
                    &mut c,
                    &format!("`char_id` = '{trader_id}' AND `item_sn` = '{serial}'"),
                )
                .await
        }
        .await;
        let rows = ok(r, "TraderRepository::GetWhere");
        let Some(row) = rows.first() else {
            log!(Info, "Failed to find item with serial number [{serial}]");
            return;
        };
        let inst = self.trader_row_instance(row).await;
        if let Some(inst) = inst {
            self.send_item_packet(id, invslot::slotCharm, &inst, packet_type::VIEW_LINK);
        }
    }

    /// Client::Handle_OP_BazaarSearch
    pub async fn handle_bazaar_search(&mut self, id: u16, d: &[u8]) {
        let Some(action) = d
            .get(..4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        else {
            return;
        };
        match action {
            BAZAAR_SEARCH => {
                if d.len() != size_of::<BazaarSearchCriteria_Struct>() {
                    return;
                }
                if let Ok(s) = eq_rof2::pod::read::<BazaarSearchCriteria_Struct>(d) {
                    self.do_bazaar_search(id, &s).await;
                }
            }
            BAZAAR_INSPECT => {
                if d.len() != size_of::<BazaarInspect_Struct>() {
                    return;
                }
                if let Ok(s) = eq_rof2::pod::read::<BazaarInspect_Struct>(d) {
                    self.do_bazaar_inspect(id, &s).await;
                }
            }
            WELCOME_MESSAGE => self.send_bazaar_welcome(id).await,
            FIRST_OPEN_SEARCH => self.send_bulk_bazaar_traders(id).await,
            _ => log!(
                Error,
                "Malformed BazaarSearch_Struct packet received, ignoring"
            ),
        }
    }

    /// Client::Handle_OP_BazaarInspect: an item looked at by id
    pub async fn handle_bazaar_inspect(&mut self, id: u16, d: &[u8]) {
        // BazaarInspect_Struct (the old one): serial number, item id
        if d.len() != size_of::<BazaarInspect_Struct>() {
            log!(
                Error,
                "Invalid size for BazaarInspect_Struct: Expected [{}], Got [{}]",
                size_of::<BazaarInspect_Struct>(),
                d.len()
            );
            return;
        }
        let Ok(s) = eq_rof2::pod::read::<BazaarInspect_Struct>(d) else {
            return;
        };
        let item_id = s.item_id;
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "Error: This item does not exist!");
            }
            return;
        };
        let inst =
            crate::item_instance::ItemInstance::create_base(item, 0, &mut self.items.serials);
        self.send_item_packet(id, invslot::slotCharm, &inst, packet_type::VIEW_LINK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState};
    use mysql_async::prelude::Queryable;

    /// The search runs off the loop: with the trader table locked the handler returns at once, and the answer reaches
    /// only the character that asked.
    #[tokio::test]
    async fn a_slow_bazaar_search_does_not_hold_the_zone() {
        crate::itest::with_scratch(&[("trader", ""), ("character_data", "")], |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            s.writer.set_sync(false);
            let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            c.character_id = 5;
            c.client_state = ClientState::Connected;
            let id = s.entity.add_client(c);
            let search: BazaarSearchCriteria_Struct = eq_rof2::pod::zeroed();
            let sent = |s: &mut Server| {
                let c = s.entity.clients.get_mut(&id).unwrap();
                std::mem::take(&mut c.outbox).len()
            };
            let mut lock = db.conn().await.unwrap();
            for gone in [false, true] {
                lock.query_drop(format!("LOCK TABLES {} WRITE", db.t("trader")))
                    .await
                    .unwrap();
                eq_clock::real::timeout(
                    std::time::Duration::from_secs(2),
                    s.do_bazaar_search(id, &search),
                )
                .await
                .expect("the loop does not wait for the query");
                assert_eq!(sent(&mut s), 0);
                if gone {
                    s.entity.clients.get_mut(&id).unwrap().character_id = 6;
                }
                lock.query_drop("UNLOCK TABLES").await.unwrap();
                s.finish_one().await;
                assert_eq!(sent(&mut s), usize::from(!gone));
            }
        })
        .await;
    }
}
