//! buyer_repository.h, buyer_buy_lines_repository.h, buyer_trade_items_repository.h,
//! trader_repository.h

use mysql_async::prelude::Queryable;

use crate::repo::{R, query_affected, query_raw};
use crate::tables::buyer::Buyer;
use crate::tables::buyer_buy_lines::BuyerBuyLines;
use crate::tables::buyer_trade_items::BuyerTradeItems;
use crate::tables::trader::Trader;
use crate::{Cells, Repo, escape};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuyerLineTradeItem {
    pub item_id: i32,
    pub item_quantity: i32,
    pub item_icon: i32,
    pub item_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuyerLineItem {
    pub slot: i32,
    pub item_id: i32,
    pub item_cost: i32,
    pub item_quantity: i32,
    pub item_icon: u32,
    pub item_name: String,
    pub trade_items: Vec<BuyerLineTradeItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuyerWelcomeData {
    pub count_of_buyers: u32,
    pub count_of_items: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuyerLineItemSearch {
    pub slot: i32,
    pub item_id: i32,
    pub item_cost: i32,
    pub item_icon: u32,
    pub item_quantity: i32,
    pub buyer_id: u32,
    pub buyer_name: String,
    pub buyer_entity_id: u32,
    pub buyer_zone_id: u32,
    pub buyer_zone_instance_id: u32,
    pub item_name: String,
    pub trade_items: Vec<BuyerLineTradeItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuyerLineSearchResult {
    pub no_items: usize,
    pub buy_line: Vec<BuyerLineItemSearch>,
}

impl Repo<Buyer> {
    pub fn get_welcome_message_sql(&self, char_id: u32) -> String {
        format!(
            "SELECT `welcome_message` FROM `{}` WHERE `char_id` = '{char_id}' LIMIT 1",
            self.table_name()
        )
    }

    pub async fn get_welcome_message(&self, db: &mut impl Queryable, char_id: u32) -> R<String> {
        let rows = query_raw(db, &self.get_welcome_message_sql(char_id)).await?;
        Ok(rows.first().map_or_else(String::new, |r| super::cell(r, 0)))
    }

    pub async fn update_welcome_message(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        message: &str,
    ) -> R<bool> {
        let mut buyers = self
            .get_where(db, &format!("`char_id` = '{char_id}' LIMIT 1"))
            .await?;
        let Some(mut buyer) = buyers.pop() else {
            return Ok(false);
        };
        buyer.welcome_message = message.to_string();
        self.update_one(db, &buyer).await.map(|n| n > 0)
    }

    pub async fn update_transaction_date(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        transaction_date: i64,
    ) -> R<u64> {
        let mut buyers = self
            .get_where(db, &format!("`char_id` = '{char_id}' LIMIT 1"))
            .await?;
        let Some(mut buyer) = buyers.pop() else {
            return Ok(0);
        };
        buyer.transaction_date = transaction_date;
        self.update_one(db, &buyer).await
    }

    pub async fn get_transaction_date(&self, db: &mut impl Queryable, char_id: u32) -> R<i64> {
        let buyers = self
            .get_where(db, &format!("`char_id` = '{char_id}' LIMIT 1"))
            .await?;
        Ok(buyers.first().map_or(0, |b| b.transaction_date))
    }

    pub async fn delete_buyer(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        buy_lines_table: &str,
        trade_items_table: &str,
    ) -> R<bool> {
        if char_id == 0 {
            self.truncate(db).await?;
            query_affected(db, &format!("TRUNCATE TABLE `{buy_lines_table}`")).await?;
            query_affected(db, &format!("TRUNCATE TABLE `{trade_items_table}`")).await?;
            return Ok(true);
        }

        let buyers = self
            .get_where(db, &format!("`char_id` = '{char_id}' LIMIT 1"))
            .await?;
        let Some(buyer) = buyers.first() else {
            return Ok(false);
        };

        let bl_rows = query_raw(
            db,
            &format!(
                "SELECT `id` FROM `{buy_lines_table}` WHERE `buyer_id` = {}",
                buyer.id
            ),
        )
        .await?;
        let buy_line_ids: Vec<String> = bl_rows
            .iter()
            .map(|r| super::cell(r, 0))
            .filter(|s| !s.is_empty())
            .collect();

        self.delete_where(db, &format!("`char_id` = '{char_id}'"))
            .await?;
        if buy_line_ids.is_empty() {
            return Ok(true);
        }

        let in_clause = buy_line_ids.join(", ");
        query_affected(
            db,
            &format!("DELETE FROM `{buy_lines_table}` WHERE `id` IN ({in_clause})"),
        )
        .await?;
        query_affected(
            db,
            &format!(
                "DELETE FROM `{trade_items_table}` WHERE `buyer_buy_lines_id` IN ({in_clause})"
            ),
        )
        .await?;
        Ok(true)
    }

    pub async fn delete_buyers(
        &self,
        db: &mut impl Queryable,
        char_zone_id: u32,
        char_zone_instance_id: u32,
        buy_lines_table: &str,
        trade_items_table: &str,
    ) -> R<bool> {
        let buyers = self
            .get_where(
                db,
                &format!("`char_zone_id` = {char_zone_id} AND `char_zone_instance_id` = {char_zone_instance_id}"),
            )
            .await?;
        if buyers.is_empty() {
            return Ok(false);
        }

        let buyer_ids: Vec<String> = buyers.iter().map(|b| b.id.to_string()).collect();
        let in_buyers = buyer_ids.join(", ");

        let bl_rows = query_raw(
            db,
            &format!("SELECT `id` FROM `{buy_lines_table}` WHERE `buyer_id` IN ({in_buyers})"),
        )
        .await?;
        let buy_line_ids: Vec<String> = bl_rows
            .iter()
            .map(|r| super::cell(r, 0))
            .filter(|s| !s.is_empty())
            .collect();

        self.delete_where(db, &format!("`id` IN ({in_buyers})"))
            .await?;
        if buy_line_ids.is_empty() {
            return Ok(true);
        }

        let in_lines = buy_line_ids.join(", ");
        query_affected(
            db,
            &format!("DELETE FROM `{buy_lines_table}` WHERE `id` IN ({in_lines})"),
        )
        .await?;
        query_affected(
            db,
            &format!(
                "DELETE FROM `{trade_items_table}` WHERE `buyer_buy_lines_id` IN ({in_lines})"
            ),
        )
        .await?;
        Ok(true)
    }
}

impl Repo<BuyerTradeItems> {
    pub fn get_trade_items_sql(&self, char_id: u32, buy_lines_table: &str) -> String {
        format!(
            "SELECT bti.id, bti.buyer_buy_lines_id, bti.item_id, bti.item_qty, bti.item_icon, bti.item_name FROM `{}` AS bti INNER JOIN `{buy_lines_table}` AS bbl ON bti.buyer_buy_lines_id = bbl.id WHERE bbl.char_id = '{char_id}'",
            self.table_name()
        )
    }

    pub async fn get_trade_items(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        buy_lines_table: &str,
    ) -> R<Vec<BuyerTradeItems>> {
        let rows = query_raw(db, &self.get_trade_items_sql(char_id, buy_lines_table)).await?;
        Ok(rows
            .iter()
            .map(|r| {
                let c = Cells(r);
                BuyerTradeItems {
                    id: c.u64(0, 0),
                    buyer_buy_lines_id: c.u64(1, 0),
                    item_id: c.i32(2, 0),
                    item_qty: c.i32(3, 0),
                    item_icon: c.i32(4, 0),
                    item_name: c.string(5, "0"),
                }
            })
            .collect())
    }
}

impl Repo<BuyerBuyLines> {
    pub fn get_welcome_data_sql(&self, buyer_table: &str) -> String {
        format!("SELECT COUNT(DISTINCT char_id), COUNT(char_id) FROM `{buyer_table}`")
    }

    pub async fn get_welcome_data(
        &self,
        db: &mut impl Queryable,
        buyer_table: &str,
    ) -> R<BuyerWelcomeData> {
        let rows = query_raw(db, &self.get_welcome_data_sql(buyer_table)).await?;
        Ok(rows.first().map_or_default(|r| {
            let c = Cells(r);
            BuyerWelcomeData {
                count_of_buyers: c.u32(0, 0),
                count_of_items: c.u32(1, 0),
            }
        }))
    }

    pub async fn create_buy_line(
        &self,
        db: &mut impl Queryable,
        b: &BuyerLineItem,
        char_id: u32,
        buyer_table: &str,
        trade_items_table: &str,
    ) -> R<u64> {
        let buyers = query_raw(
            db,
            &format!("SELECT `id` FROM `{buyer_table}` WHERE `char_id` = '{char_id}' LIMIT 1"),
        )
        .await?;
        let Some(buyer_row) = buyers.first() else {
            return Ok(0);
        };
        let buyer_id = Cells(buyer_row).u64(0, 0);

        let buy_line = BuyerBuyLines {
            id: 0,
            buyer_id,
            char_id,
            buy_slot_id: b.slot,
            item_id: b.item_id,
            item_qty: b.item_quantity,
            item_price: b.item_cost,
            item_icon: b.item_icon,
            item_name: b.item_name.clone(),
        };
        let inserted = self.insert_one(db, buy_line).await?;

        let trade_items: Vec<BuyerTradeItems> = b
            .trade_items
            .iter()
            .filter(|t| t.item_id != 0)
            .map(|t| BuyerTradeItems {
                id: 0,
                buyer_buy_lines_id: inserted.id,
                item_id: t.item_id,
                item_qty: t.item_quantity,
                item_icon: t.item_icon,
                item_name: t.item_name.clone(),
            })
            .collect();

        if !trade_items.is_empty() {
            let trade_repo: Repo<BuyerTradeItems> = Repo::with_table(trade_items_table.to_string());
            trade_repo.insert_many(db, &trade_items).await?;
        }

        Ok(inserted.id)
    }

    pub async fn modify_buy_line(
        &self,
        db: &mut impl Queryable,
        b: &BuyerLineItem,
        char_id: u32,
        trade_items_table: &str,
    ) -> R<i32> {
        let mut b_lines = self
            .get_where(
                db,
                &format!("`char_id` = '{char_id}' AND `buy_slot_id` = '{}'", b.slot),
            )
            .await?;
        if b_lines.len() != 1 {
            return Ok(0);
        }

        let mut b_line = b_lines.remove(0);
        b_line.item_qty = b.item_quantity;
        b_line.item_price = b.item_cost;
        b_line.item_icon = b.item_icon;
        self.update_one(db, &b_line).await?;

        let trade_repo: Repo<BuyerTradeItems> = Repo::with_table(trade_items_table.to_string());
        trade_repo
            .delete_where(db, &format!("`buyer_buy_lines_id` = '{}'", b_line.id))
            .await?;

        let trade_items: Vec<BuyerTradeItems> = b
            .trade_items
            .iter()
            .filter(|t| t.item_id != 0)
            .map(|t| BuyerTradeItems {
                id: 0,
                buyer_buy_lines_id: b_line.id,
                item_id: t.item_id,
                item_qty: t.item_quantity,
                item_icon: t.item_icon,
                item_name: t.item_name.clone(),
            })
            .collect();

        if !trade_items.is_empty() {
            trade_repo.insert_many(db, &trade_items).await?;
        }

        Ok(1)
    }

    pub async fn delete_buy_line(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        slot_id: Option<i32>,
        trade_items_table: &str,
    ) -> R<bool> {
        let filter = match slot_id {
            Some(slot) if slot != -1 && slot as u32 != 0xffff_ffff => {
                format!("`char_id` = '{char_id}' AND `buy_slot_id` = '{slot}'")
            }
            _ => format!("`char_id` = '{char_id}'"),
        };

        let buylines = self.get_where(db, &filter).await?;
        if buylines.is_empty() {
            return Ok(false);
        }

        self.delete_where(db, &filter).await?;

        let buyline_ids: Vec<String> = buylines.iter().map(|bl| bl.id.to_string()).collect();
        let in_clause = buyline_ids.join(", ");
        query_affected(
            db,
            &format!(
                "DELETE FROM `{trade_items_table}` WHERE `buyer_buy_lines_id` IN ({in_clause})"
            ),
        )
        .await?;

        Ok(true)
    }

    pub async fn get_buy_lines(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        trade_items_table: &str,
    ) -> R<Vec<BuyerLineItem>> {
        let buy_lines = self
            .get_where(db, &format!("`char_id` = '{char_id}'"))
            .await?;
        if buy_lines.is_empty() {
            return Ok(Vec::new());
        }

        let trade_repo: Repo<BuyerTradeItems> = Repo::with_table(trade_items_table.to_string());
        let trade_items = trade_repo
            .get_where(
                db,
                &format!(
                    "`buyer_buy_lines_id` IN (SELECT b.id FROM `{}` AS b WHERE b.char_id = '{char_id}')",
                    self.table_name()
                ),
            )
            .await?;

        let mut all_entries = Vec::with_capacity(buy_lines.len());
        for l in buy_lines {
            let matched_trades = trade_items
                .iter()
                .filter(|t| t.buyer_buy_lines_id == l.id)
                .map(|t| BuyerLineTradeItem {
                    item_id: t.item_id,
                    item_quantity: t.item_qty,
                    item_icon: t.item_icon,
                    item_name: t.item_name.clone(),
                })
                .collect();

            all_entries.push(BuyerLineItem {
                slot: l.buy_slot_id,
                item_id: l.item_id,
                item_cost: l.item_price,
                item_quantity: l.item_qty,
                item_icon: l.item_icon,
                item_name: l.item_name,
                trade_items: matched_trades,
            });
        }

        Ok(all_entries)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn search_buy_lines(
        &self,
        db: &mut impl Queryable,
        search_string: &str,
        char_id: u32,
        zone_id: u32,
        zone_instance_id: u32,
        buyer_table: &str,
        trade_items_table: &str,
    ) -> R<BuyerLineSearchResult> {
        let mut where_clause = format!("`item_name` LIKE '%{}%'", escape(search_string));

        if char_id != 0 {
            where_clause.push_str(&format!(" AND `char_id` = '{char_id}'"));
        }

        if zone_id != 0 {
            let buyer_repo: Repo<Buyer> = Repo::with_table(buyer_table.to_string());
            let buyers = buyer_repo
                .get_where(
                    db,
                    &format!("`char_zone_id` = '{zone_id}' AND `char_zone_instance_id` = '{zone_instance_id}'"),
                )
                .await?;
            if buyers.is_empty() {
                return Ok(BuyerLineSearchResult::default());
            }
            let char_ids: Vec<String> = buyers.iter().map(|b| b.char_id.to_string()).collect();
            where_clause.push_str(&format!(" AND `char_id` IN ({})", char_ids.join(", ")));
        }

        let buy_line = self.get_where(db, &where_clause).await?;
        if buy_line.is_empty() {
            return Ok(BuyerLineSearchResult::default());
        }

        let mut ids: Vec<u64> = Vec::new();
        let mut char_ids: Vec<u32> = Vec::new();
        for bl in &buy_line {
            if !ids.contains(&bl.id) {
                ids.push(bl.id);
            }
            if !char_ids.contains(&bl.char_id) {
                char_ids.push(bl.char_id);
            }
        }

        let id_strs: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
        let char_id_strs: Vec<String> = char_ids.iter().map(|c| c.to_string()).collect();

        let trade_repo: Repo<BuyerTradeItems> = Repo::with_table(trade_items_table.to_string());
        let buy_line_trade_items = trade_repo
            .get_where(
                db,
                &format!("`buyer_buy_lines_id` IN ({})", id_strs.join(", ")),
            )
            .await?;

        let buyer_repo: Repo<Buyer> = Repo::with_table(buyer_table.to_string());
        let buyers = buyer_repo
            .get_where(db, &format!("`char_id` IN ({})", char_id_strs.join(", ")))
            .await?;

        let no_items = buy_line.len();
        let mut results = Vec::with_capacity(no_items);
        for l in buy_line {
            let buyer_info = buyers.iter().find(|b| b.char_id == l.char_id);
            let matched_trades = buy_line_trade_items
                .iter()
                .filter(|t| t.buyer_buy_lines_id == l.id)
                .map(|t| BuyerLineTradeItem {
                    item_id: t.item_id,
                    item_quantity: t.item_qty,
                    item_icon: t.item_icon,
                    item_name: t.item_name.clone(),
                })
                .collect();

            results.push(BuyerLineItemSearch {
                slot: l.buy_slot_id,
                item_id: l.item_id,
                item_cost: l.item_price,
                item_icon: l.item_icon,
                item_quantity: l.item_qty,
                buyer_id: l.char_id,
                buyer_name: buyer_info.map_or_else(String::new, |b| b.char_name.clone()),
                buyer_entity_id: buyer_info.map_or(0, |b| b.char_entity_id),
                buyer_zone_id: buyer_info.map_or(0, |b| b.char_zone_id),
                buyer_zone_instance_id: buyer_info.map_or(0, |b| b.char_zone_instance_id),
                item_name: l.item_name,
                trade_items: matched_trades,
            });
        }

        Ok(BuyerLineSearchResult {
            no_items,
            buy_line: results,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DistinctTrader {
    pub trader_id: u32,
    pub zone_id: u32,
    pub zone_instance_id: u32,
    pub entity_id: u32,
    pub trader_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BulkTraders {
    pub count: usize,
    pub name_length: usize,
    pub traders: Vec<DistinctTrader>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TraderWelcomeData {
    pub count_of_traders: u32,
    pub count_of_items: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TraderItem {
    pub char_id: u32,
    pub item_id: u32,
    pub item_sn: u32,
    pub item_charges: i32,
    pub item_cost: u32,
    pub slot_id: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BazaarTraderSearchResult {
    pub trader: Trader,
    pub trader_name: String,
}

impl Repo<Trader> {
    pub fn get_distinct_traders_sql(
        &self,
        char_zone_instance_id: Option<u32>,
        max_results: Option<u32>,
        character_data_table: &str,
    ) -> String {
        let where_clause = match char_zone_instance_id {
            Some(inst) => format!("WHERE t.char_zone_instance_id = {inst} "),
            None => String::new(),
        };
        let limit_clause = match max_results {
            Some(lim) => format!("LIMIT {lim}"),
            None => String::new(),
        };
        format!(
            "SELECT DISTINCT(t.char_id), t.char_zone_id, t.char_zone_instance_id, t.char_entity_id, c.name FROM `{}` AS t JOIN `{character_data_table}` AS c ON t.char_id = c.id {where_clause}ORDER BY t.char_zone_instance_id ASC {limit_clause}",
            self.table_name()
        )
        .trim_end()
        .to_string()
    }

    pub async fn get_distinct_traders(
        &self,
        db: &mut impl Queryable,
        char_zone_instance_id: Option<u32>,
        max_results: Option<u32>,
        character_data_table: &str,
    ) -> R<BulkTraders> {
        let rows = query_raw(
            db,
            &self.get_distinct_traders_sql(
                char_zone_instance_id,
                max_results,
                character_data_table,
            ),
        )
        .await?;
        let count = rows.len();
        let mut name_length = 0;
        let mut traders = Vec::with_capacity(count);

        for r in &rows {
            let c = Cells(r);
            let trader_name = c.string(4, "");
            name_length += trader_name.len() + 1;
            traders.push(DistinctTrader {
                trader_id: c.u32(0, 0),
                zone_id: c.u32(1, 0),
                zone_instance_id: c.u32(2, 0),
                entity_id: c.u32(3, 0),
                trader_name,
            });
        }

        Ok(BulkTraders {
            count,
            name_length,
            traders,
        })
    }

    pub fn get_welcome_data_sql(&self) -> String {
        format!(
            "SELECT COUNT(DISTINCT char_id), COUNT(char_id) FROM `{}`",
            self.table_name()
        )
    }

    pub async fn get_welcome_data(&self, db: &mut impl Queryable) -> R<TraderWelcomeData> {
        let rows = query_raw(db, &self.get_welcome_data_sql()).await?;
        Ok(rows.first().map_or_default(|r| {
            let c = Cells(r);
            TraderWelcomeData {
                count_of_traders: c.u32(0, 0),
                count_of_items: c.u32(1, 0),
            }
        }))
    }

    pub async fn update_item(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        new_price: u32,
        item_id: u32,
        item_charges: u32,
    ) -> R<u64> {
        let filter = if item_charges == 0 {
            format!("char_id = '{char_id}' AND item_id = '{item_id}'")
        } else {
            format!(
                "char_id = '{char_id}' AND item_id = '{item_id}' AND item_charges = '{item_charges}'"
            )
        };
        let mut items = self.get_where(db, &filter).await?;
        if items.is_empty() {
            return Ok(0);
        }
        let now_sec = crate::now();
        for i in &mut items {
            i.item_cost = new_price;
            i.listing_date = now_sec;
        }
        self.replace_many(db, &items).await
    }

    pub fn get_trader_item_sql(
        &self,
        trader_entity_id: u32,
        item_id: u32,
        item_cost: u32,
    ) -> String {
        format!(
            "SELECT t.char_id, t.item_id, t.item_sn, t.item_charges, t.item_cost, t.slot_id, t.char_entity_id FROM `{}` AS t WHERE t.char_entity_id = {trader_entity_id} AND t.item_id = {item_id} AND t.item_cost = {item_cost} LIMIT 1",
            self.table_name()
        )
    }

    pub async fn get_trader_item(
        &self,
        db: &mut impl Queryable,
        trader_entity_id: u32,
        item_id: u32,
        item_cost: u32,
    ) -> R<Option<TraderItem>> {
        let rows = query_raw(
            db,
            &self.get_trader_item_sql(trader_entity_id, item_id, item_cost),
        )
        .await?;
        Ok(rows.first().map(|r| {
            let c = Cells(r);
            TraderItem {
                char_id: c.u32(0, 0),
                item_id: c.u32(1, 0),
                item_sn: c.u32(2, 0),
                item_charges: c.i32(3, 0),
                item_cost: c.u32(4, 0),
                slot_id: c.u8(5, 0),
            }
        }))
    }

    pub async fn update_quantity(
        &self,
        db: &mut impl Queryable,
        char_id: u32,
        serial_number: u32,
        quantity: i16,
    ) -> R<u64> {
        let mut trader_items = self
            .get_where(
                db,
                &format!("char_id = '{char_id}' AND item_sn = '{serial_number}'"),
            )
            .await?;
        if trader_items.len() != 1 {
            return Ok(0);
        }
        let mut item = trader_items.remove(0);
        item.item_charges = i32::from(quantity);
        item.listing_date = crate::now();
        self.update_one(db, &item).await
    }

    pub async fn get_item_by_serial_number(
        &self,
        db: &mut impl Queryable,
        serial_number: u32,
        trader_id: u32,
    ) -> R<Option<Trader>> {
        let mut items = self
            .get_where(
                db,
                &format!("`char_id` = '{trader_id}' AND `item_sn` = '{serial_number}' LIMIT 1"),
            )
            .await?;
        Ok(items.pop())
    }

    pub async fn update_active_transaction(
        &self,
        db: &mut impl Queryable,
        id: u64,
        status: bool,
    ) -> R<u64> {
        let mut item = self.find_one(db, id).await?;
        if item.id == 0 {
            return Ok(0);
        }
        item.active_transaction = u8::from(status);
        item.listing_date = crate::now();
        self.update_one(db, &item).await
    }

    pub async fn delete_many_traders(&self, db: &mut impl Queryable, ids: &[u64]) -> R<u64> {
        if ids.is_empty() {
            return Ok(0);
        }
        let id_strs: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
        self.delete_where(db, &format!("`id` IN({})", id_strs.join(",")))
            .await
    }

    pub fn get_trader_by_instance_and_serial_number_sql(
        &self,
        instance_id: u32,
        serial_number: u32,
        character_data_table: &str,
    ) -> String {
        format!(
            "SELECT t.id, t.char_id, c.name FROM `{}` AS t JOIN `{character_data_table}` AS c ON c.id = t.char_id WHERE t.char_zone_id = 151 AND t.char_zone_instance_id = {instance_id} AND t.item_sn = {serial_number} LIMIT 1",
            self.table_name()
        )
    }

    pub async fn get_trader_by_instance_and_serial_number(
        &self,
        db: &mut impl Queryable,
        instance_id: u32,
        serial_number: u32,
        character_data_table: &str,
    ) -> R<Option<DistinctTrader>> {
        let rows = query_raw(
            db,
            &self.get_trader_by_instance_and_serial_number_sql(
                instance_id,
                serial_number,
                character_data_table,
            ),
        )
        .await?;
        Ok(rows.first().map(|r| {
            let c = Cells(r);
            DistinctTrader {
                trader_id: c.u32(1, 0),
                zone_id: 151,
                zone_instance_id: instance_id,
                entity_id: 0,
                trader_name: c.string(2, ""),
            }
        }))
    }

    pub fn get_bazaar_trader_details_sql(
        &self,
        search_criteria_trader: &str,
        character_data_table: &str,
    ) -> String {
        format!(
            "SELECT trader.id, trader.char_id, trader.item_id, trader.aug_slot_1, trader.aug_slot_2, trader.aug_slot_3, trader.aug_slot_4, trader.aug_slot_5, trader.aug_slot_6, trader.item_sn, trader.item_charges, trader.item_cost, trader.slot_id, trader.char_entity_id, trader.char_zone_id, trader.char_zone_instance_id, trader.active_transaction, trader.listing_date, c.`name` FROM `{}` AS trader INNER JOIN `{character_data_table}` AS c ON trader.char_id = c.id WHERE {search_criteria_trader} ORDER BY trader.char_id ASC",
            self.table_name()
        )
    }

    pub async fn get_bazaar_trader_details(
        &self,
        db: &mut impl Queryable,
        search_criteria_trader: &str,
        character_data_table: &str,
    ) -> R<Vec<BazaarTraderSearchResult>> {
        let rows = query_raw(
            db,
            &self.get_bazaar_trader_details_sql(search_criteria_trader, character_data_table),
        )
        .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let c = Cells(r);
                BazaarTraderSearchResult {
                    trader: Trader {
                        id: c.u64(0, 0),
                        char_id: c.u32(1, 0),
                        item_id: c.u32(2, 0),
                        aug_slot_1: c.u32(3, 0),
                        aug_slot_2: c.u32(4, 0),
                        aug_slot_3: c.u32(5, 0),
                        aug_slot_4: c.u32(6, 0),
                        aug_slot_5: c.u32(7, 0),
                        aug_slot_6: c.u32(8, 0),
                        item_sn: c.u32(9, 0),
                        item_charges: c.i32(10, 0),
                        item_cost: c.u32(11, 0),
                        slot_id: c.u8(12, 0),
                        char_entity_id: c.u32(13, 0),
                        char_zone_id: c.u32(14, 0),
                        char_zone_instance_id: c.i32(15, 0),
                        active_transaction: c.u8(16, 0),
                        listing_date: c.i64(17, 0),
                    },
                    trader_name: c.string(18, ""),
                }
            })
            .collect())
    }
}
