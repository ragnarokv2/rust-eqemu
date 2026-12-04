//! Bazaar pages over HTTP (Rust-only, no upstream counterpart): what the traders have listed, what the
//! buyers want, and what was sold, as JSON. Read-only: every route is a `SELECT` on tables the game
//! already keeps (`trader`, `buyer`, `buyer_buy_lines`, `buyer_trade_items`, `player_event_logs`), so the
//! game is the same with the pages on or off. Served with the event feed on `server.api.port`.
//!
//! Prices are in copper, as the tables hold them (1 platinum = 1000).
//!
//! | Route | Answer |
//! |---|---|
//! | `GET /bazaar/listings` | the `trader` rows: one per item a trader has up for sale |
//! | `GET /bazaar/items` | the same rows by item: how many listings, how many sellers, lowest and highest price |
//! | `GET /bazaar/items/{id}` | one item: its listings, its buy lines, what it sold for |
//! | `GET /bazaar/buylines` | the buy lines of the buyers, with what a buyer gives besides coin |
//! | `GET /bazaar/sales` | the sales the server logged (player events 38 Trader Purchase and 53 Barter Transaction) |

use crate::db::Db;
use eq_db_repos::{escape, latin1_decode};
use mysql_async::Row;
use serde::Serialize;

/// The most rows a page gives, whatever `limit=` asks for.
pub const MAX_ROWS: usize = 1000;
/// The rows a page gives without `limit=`.
pub const DEFAULT_ROWS: usize = 100;
/// The most rows of `player_event_logs` one request reads (newest first).
pub const SALES_SCAN: usize = 20_000;
/// The days of sales a request looks back without `days=`.
pub const DEFAULT_DAYS: u32 = 7;

/// PlayerEvent::TRADER_PURCHASE
const TRADER_PURCHASE: i64 = 38;
/// PlayerEvent::BARTER_TRANSACTION
const BARTER_TRANSACTION: i64 = 53;

/// What the pages read from.
#[derive(Clone)]
pub struct Api {
    pub db: Db,
    /// `player_event_logs`: world writes it without the table prefix of a test, so it is named here
    pub log_table: String,
}

impl Api {
    pub fn new(db: Db) -> Api {
        Api {
            db,
            log_table: "player_event_logs".into(),
        }
    }
}

/// The filters of a request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// part of the item's name
    pub item: Option<String>,
    pub item_id: Option<u32>,
    /// a trader's name
    pub seller: Option<String>,
    /// a buyer's name
    pub buyer: Option<String>,
    /// buyer or seller (sales)
    pub character: Option<String>,
    pub min_price: Option<u64>,
    pub max_price: Option<u64>,
    pub days: Option<u32>,
    pub limit: Option<usize>,
    pub offset: usize,
    pub sort: Option<String>,
}

impl Query {
    pub fn parse(query: &str) -> Query {
        let text =
            |name: &str| eq_events::query_value(query, name).filter(|v| !v.trim().is_empty());
        fn number<T: std::str::FromStr>(v: Option<String>) -> Option<T> {
            v.and_then(|v| v.trim().parse().ok())
        }
        Query {
            item: text("item").map(|v| v.trim().to_string()),
            item_id: number(text("item_id")),
            seller: text("seller").map(|v| v.trim().to_string()),
            buyer: text("buyer").map(|v| v.trim().to_string()),
            character: text("character").map(|v| v.trim().to_string()),
            min_price: number(text("min_price")),
            max_price: number(text("max_price")),
            days: number(text("days")),
            limit: number(text("limit")),
            offset: number(text("offset")).unwrap_or(0),
            sort: text("sort").map(|v| v.trim().to_lowercase()),
        }
    }

    fn rows(&self) -> usize {
        self.limit.unwrap_or(DEFAULT_ROWS).min(MAX_ROWS)
    }
}

/// `'%text%'` for LIKE: quotes and backslashes escaped, `%` and `_` taken as themselves.
fn like(text: &str) -> String {
    format!(
        "'%{}%'",
        escape(text).replace('%', "\\%").replace('_', "\\_")
    )
}

fn quoted(text: &str) -> String {
    format!("'{}'", escape(text))
}

fn cell(r: &Row, i: usize) -> Option<Vec<u8>> {
    match r.as_ref(i) {
        Some(mysql_async::Value::Bytes(b)) => Some(b.clone()),
        Some(mysql_async::Value::NULL) | None => None,
        Some(v) => Some(v.as_sql(true).into_bytes()),
    }
}

fn num(r: &Row, i: usize) -> i64 {
    cell(r, i)
        .and_then(|b| {
            let t = String::from_utf8_lossy(&b);
            let t = t.trim();
            // a decimal (AVG, UNIX_TIMESTAMP of a datetime with a fraction) counts by its whole part
            t.parse()
                .ok()
                .or_else(|| t.parse::<f64>().ok().map(|f| f as i64))
        })
        .unwrap_or(0)
}

fn text(r: &Row, i: usize) -> String {
    cell(r, i).map(|b| latin1_decode(&b)).unwrap_or_default()
}

/// One item a trader has up for sale.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Listing {
    /// `trader.id`
    pub id: i64,
    pub item_id: u32,
    pub item_name: String,
    pub icon: u32,
    pub charges: i32,
    /// copper, for one
    pub price: u64,
    pub seller_id: u32,
    pub seller: String,
    pub zone_id: u32,
    pub instance_id: u32,
    /// the ids of the augments in the item
    pub augments: Vec<u32>,
    /// Unix time the trader listed or last changed it
    pub listed: i64,
    /// a buyer is in the middle of buying it
    pub busy: bool,
}

/// The listings of one item together.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ItemSummary {
    pub item_id: u32,
    pub item_name: String,
    pub icon: u32,
    pub listings: u32,
    pub sellers: u32,
    pub low: u64,
    pub high: u64,
}

/// What a buyer gives for one besides coin.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TradeItem {
    pub item_id: u32,
    pub item_name: String,
    pub icon: u32,
    pub quantity: u32,
}

/// One line of a buyer: an item, how many, the price for one.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BuyLine {
    /// `buyer_buy_lines.id`
    pub id: i64,
    pub item_id: u32,
    pub item_name: String,
    pub icon: u32,
    pub quantity: u32,
    /// copper, for one
    pub price: u64,
    pub buyer_id: u32,
    pub buyer: String,
    pub zone_id: u32,
    pub instance_id: u32,
    pub trade_items: Vec<TradeItem>,
}

/// One sale the server logged.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sale {
    /// Unix time
    pub time: i64,
    /// `trader` (bought from a trader) or `barter` (sold to a buyer)
    pub kind: &'static str,
    pub item_id: u32,
    pub item_name: String,
    pub quantity: u32,
    /// copper, for one
    pub price: u64,
    pub total: u64,
    pub buyer: String,
    pub seller: String,
    pub zone_id: u32,
}

/// The sales of an item in a span of days.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SaleStats {
    pub days: u32,
    pub sales: u32,
    pub quantity: u64,
    pub low: u64,
    pub high: u64,
    /// the total paid by the quantity sold
    pub average: u64,
    pub last_price: u64,
    pub last_time: i64,
}

/// The stats of `sales` (newest first).
pub fn stats(days: u32, sales: &[Sale]) -> SaleStats {
    let quantity: u64 = sales.iter().map(|s| u64::from(s.quantity)).sum();
    let total: u64 = sales.iter().map(|s| s.total).sum();
    SaleStats {
        days,
        sales: sales.len() as u32,
        quantity,
        low: sales.iter().map(|s| s.price).min().unwrap_or(0),
        high: sales.iter().map(|s| s.price).max().unwrap_or(0),
        average: total.checked_div(quantity).unwrap_or(0),
        last_price: sales.first().map_or(0, |s| s.price),
        last_time: sales.first().map_or(0, |s| s.time),
    }
}

/// A row of `player_event_logs` as a sale: `character` is the name of the character the event is of.
/// A trader purchase is logged for the buyer (38) and for the trader (39): 38 is the one read. A barter
/// sale is logged for both sides with the same body: the buyer's is the one read.
pub fn sale_of(kind: i64, time: i64, zone_id: u32, character: &str, data: &[u8]) -> Option<Sale> {
    let v: serde_json::Value = serde_json::from_slice(data).ok()?;
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let item_id = u32::try_from(n("item_id")).ok().filter(|i| *i != 0)?;
    if kind == TRADER_PURCHASE {
        let quantity = n("quantity").max(1);
        Some(Sale {
            time,
            kind: "trader",
            item_id,
            item_name: s("item_name"),
            quantity: quantity as u32,
            price: n("price"),
            total: n("total_cost"),
            buyer: character.to_string(),
            seller: s("trader_name"),
            zone_id,
        })
    } else if kind == BARTER_TRANSACTION {
        let buyer = s("buyer_name");
        if !v["status"].as_str()?.starts_with("Successful")
            || !buyer.eq_ignore_ascii_case(character)
        {
            return None;
        }
        let quantity = n("item_quantity").max(1);
        Some(Sale {
            time,
            kind: "barter",
            item_id,
            item_name: s("item_name"),
            quantity: quantity as u32,
            price: n("total_cost") / quantity,
            total: n("total_cost"),
            buyer,
            seller: s("seller_name"),
            zone_id,
        })
    } else {
        None
    }
}

impl Api {
    fn listing_from(&self) -> String {
        format!(
            "FROM `{}` t LEFT JOIN `{}` i ON i.id = t.item_id LEFT JOIN `{}` c ON c.id = t.char_id",
            self.db.t("trader"),
            self.db.t("items"),
            self.db.t("character_data")
        )
    }

    fn listing_where(q: &Query) -> String {
        let mut w = String::from("WHERE 1");
        if let Some(v) = &q.item {
            w += &format!(" AND i.Name LIKE {}", like(v));
        }
        if let Some(v) = q.item_id {
            w += &format!(" AND t.item_id = {v}");
        }
        if let Some(v) = &q.seller {
            w += &format!(" AND c.name = {}", quoted(v));
        }
        if let Some(v) = q.min_price {
            w += &format!(" AND t.item_cost >= {v}");
        }
        if let Some(v) = q.max_price {
            w += &format!(" AND t.item_cost <= {v}");
        }
        w
    }

    /// The SQL of [`Api::listings`]: (the count, the rows).
    pub fn listings_sql(&self, q: &Query) -> (String, String) {
        let (from, filter) = (self.listing_from(), Self::listing_where(q));
        let order = match q.sort.as_deref() {
            Some("-price") => "t.item_cost DESC, t.id",
            Some("newest") => "t.listing_date DESC, t.id DESC",
            Some("name") => "i.Name, t.item_cost, t.id",
            _ => "t.item_cost, t.id",
        };
        (
            format!("SELECT COUNT(*) {from} {filter}"),
            format!(
                "SELECT t.id, t.item_id, i.Name, i.icon, t.item_charges, t.item_cost, t.char_id, c.name, \
                 t.char_zone_id, t.char_zone_instance_id, t.aug_slot_1, t.aug_slot_2, t.aug_slot_3, \
                 t.aug_slot_4, t.aug_slot_5, t.aug_slot_6, UNIX_TIMESTAMP(t.listing_date), t.active_transaction \
                 {from} {filter} ORDER BY {order} LIMIT {}, {}",
                q.offset,
                q.rows()
            ),
        )
    }

    /// The listings that pass the filters: (how many there are, the rows of this page).
    pub async fn listings(&self, q: &Query) -> (u64, Vec<Listing>) {
        let (count, rows) = self.listings_sql(q);
        let total = self.db.rows(&count).await.first().map_or(0, |r| num(r, 0)) as u64;
        let list = self
            .db
            .rows(&rows)
            .await
            .iter()
            .map(|r| Listing {
                id: num(r, 0),
                item_id: num(r, 1) as u32,
                item_name: text(r, 2),
                icon: num(r, 3) as u32,
                charges: num(r, 4) as i32,
                price: num(r, 5) as u64,
                seller_id: num(r, 6) as u32,
                seller: text(r, 7),
                zone_id: num(r, 8) as u32,
                instance_id: num(r, 9) as u32,
                augments: (10..16)
                    .map(|i| num(r, i) as u32)
                    .filter(|a| *a != 0)
                    .collect(),
                listed: num(r, 16),
                busy: num(r, 17) != 0,
            })
            .collect();
        (total, list)
    }

    /// The SQL of [`Api::items`].
    pub fn items_sql(&self, q: &Query) -> String {
        let order = match q.sort.as_deref() {
            Some("price") => "MIN(t.item_cost), i.Name",
            Some("-price") => "MIN(t.item_cost) DESC, i.Name",
            Some("listings") => "COUNT(*) DESC, i.Name",
            _ => "i.Name, t.item_id",
        };
        format!(
            "SELECT t.item_id, i.Name, i.icon, COUNT(*), COUNT(DISTINCT t.char_id), MIN(t.item_cost), \
             MAX(t.item_cost) {} {} GROUP BY t.item_id, i.Name, i.icon ORDER BY {order} LIMIT {}, {}",
            self.listing_from(),
            Self::listing_where(q),
            q.offset,
            q.rows()
        )
    }

    /// The listings by item.
    pub async fn items(&self, q: &Query) -> Vec<ItemSummary> {
        self.db
            .rows(&self.items_sql(q))
            .await
            .iter()
            .map(|r| ItemSummary {
                item_id: num(r, 0) as u32,
                item_name: text(r, 1),
                icon: num(r, 2) as u32,
                listings: num(r, 3) as u32,
                sellers: num(r, 4) as u32,
                low: num(r, 5) as u64,
                high: num(r, 6) as u64,
            })
            .collect()
    }

    /// The SQL of [`Api::buy_lines`]: (the count, the rows).
    pub fn buy_lines_sql(&self, q: &Query) -> (String, String) {
        let from = format!(
            "FROM `{}` l JOIN `{}` b ON b.id = l.buyer_id",
            self.db.t("buyer_buy_lines"),
            self.db.t("buyer")
        );
        let mut w = String::from("WHERE 1");
        if let Some(v) = &q.item {
            w += &format!(" AND l.item_name LIKE {}", like(v));
        }
        if let Some(v) = q.item_id {
            w += &format!(" AND l.item_id = {v}");
        }
        if let Some(v) = &q.buyer {
            w += &format!(" AND b.char_name = {}", quoted(v));
        }
        if let Some(v) = q.min_price {
            w += &format!(" AND l.item_price >= {v}");
        }
        if let Some(v) = q.max_price {
            w += &format!(" AND l.item_price <= {v}");
        }
        let order = match q.sort.as_deref() {
            Some("price") => "l.item_price, l.id",
            Some("name") => "l.item_name, l.item_price DESC, l.id",
            _ => "l.item_price DESC, l.id",
        };
        (
            format!("SELECT COUNT(*) {from} {w}"),
            format!(
                "SELECT l.id, l.item_id, l.item_name, l.item_icon, l.item_qty, l.item_price, l.char_id, \
                 b.char_name, b.char_zone_id, b.char_zone_instance_id {from} {w} ORDER BY {order} LIMIT {}, {}",
                q.offset,
                q.rows()
            ),
        )
    }

    /// The buy lines that pass the filters, the best offer first: (how many there are, this page).
    pub async fn buy_lines(&self, q: &Query) -> (u64, Vec<BuyLine>) {
        let (count, rows) = self.buy_lines_sql(q);
        let total = self.db.rows(&count).await.first().map_or(0, |r| num(r, 0)) as u64;
        let mut lines: Vec<BuyLine> = self
            .db
            .rows(&rows)
            .await
            .iter()
            .map(|r| BuyLine {
                id: num(r, 0),
                item_id: num(r, 1) as u32,
                item_name: text(r, 2),
                icon: num(r, 3) as u32,
                quantity: num(r, 4) as u32,
                price: num(r, 5) as u64,
                buyer_id: num(r, 6) as u32,
                buyer: text(r, 7),
                zone_id: num(r, 8) as u32,
                instance_id: num(r, 9) as u32,
                trade_items: vec![],
            })
            .collect();
        if !lines.is_empty() {
            let ids: Vec<String> = lines.iter().map(|l| l.id.to_string()).collect();
            let sql = format!(
                "SELECT buyer_buy_lines_id, item_id, item_name, item_icon, item_qty FROM `{}` \
                 WHERE buyer_buy_lines_id IN ({}) ORDER BY id",
                self.db.t("buyer_trade_items"),
                ids.join(",")
            );
            for r in self.db.rows(&sql).await {
                let line = num(&r, 0);
                if let Some(l) = lines.iter_mut().find(|l| l.id == line) {
                    l.trade_items.push(TradeItem {
                        item_id: num(&r, 1) as u32,
                        item_name: text(&r, 2),
                        icon: num(&r, 3) as u32,
                        quantity: num(&r, 4) as u32,
                    });
                }
            }
        }
        (total, lines)
    }

    /// The SQL of [`Api::sales`]: the newest rows of the two event types in the span of days.
    pub fn sales_sql(&self, q: &Query, now: i64) -> String {
        let days = q.days.unwrap_or(DEFAULT_DAYS);
        format!(
            "SELECT e.event_type_id, UNIX_TIMESTAMP(e.created_at), e.zone_id, c.name, e.event_data \
             FROM `{}` e LEFT JOIN `{}` c ON c.id = e.character_id \
             WHERE e.event_type_id IN ({TRADER_PURCHASE}, {BARTER_TRANSACTION}) \
             AND e.created_at >= FROM_UNIXTIME({}) ORDER BY e.id DESC LIMIT {SALES_SCAN}",
            self.log_table,
            self.db.t("character_data"),
            (now - i64::from(days) * 86_400).max(1)
        )
    }

    /// The logged sales that pass the filters, newest first: (rows of the log read, the sales).
    pub async fn sales(&self, q: &Query) -> (usize, Vec<Sale>) {
        let rows = self.db.rows(&self.sales_sql(q, eq_db_repos::now())).await;
        let item = q.item.as_ref().map(|i| i.to_lowercase());
        let sales = rows
            .iter()
            .filter_map(|r| {
                sale_of(
                    num(r, 0),
                    num(r, 1),
                    num(r, 2) as u32,
                    &text(r, 3),
                    &cell(r, 4).unwrap_or_default(),
                )
            })
            .filter(|s| {
                q.item_id.is_none_or(|i| i == s.item_id)
                    && item
                        .as_ref()
                        .is_none_or(|i| s.item_name.to_lowercase().contains(i))
                    && q.character.as_ref().is_none_or(|c| {
                        c.eq_ignore_ascii_case(&s.buyer) || c.eq_ignore_ascii_case(&s.seller)
                    })
                    && q.buyer
                        .as_ref()
                        .is_none_or(|c| c.eq_ignore_ascii_case(&s.buyer))
                    && q.seller
                        .as_ref()
                        .is_none_or(|c| c.eq_ignore_ascii_case(&s.seller))
                    && q.min_price.is_none_or(|p| s.price >= p)
                    && q.max_price.is_none_or(|p| s.price <= p)
            })
            .skip(q.offset)
            .take(q.rows())
            .collect();
        (rows.len(), sales)
    }

    /// `GET /bazaar/listings`
    pub async fn listings_page(&self, q: &Query) -> String {
        #[derive(Serialize)]
        struct Page {
            total: u64,
            listings: Vec<Listing>,
        }
        let (total, listings) = self.listings(q).await;
        page(&Page { total, listings })
    }

    /// `GET /bazaar/items`
    pub async fn items_page(&self, q: &Query) -> String {
        #[derive(Serialize)]
        struct Page {
            items: Vec<ItemSummary>,
        }
        page(&Page {
            items: self.items(q).await,
        })
    }

    /// `GET /bazaar/buylines`
    pub async fn buy_lines_page(&self, q: &Query) -> String {
        #[derive(Serialize)]
        struct Page {
            total: u64,
            buy_lines: Vec<BuyLine>,
        }
        let (total, buy_lines) = self.buy_lines(q).await;
        page(&Page { total, buy_lines })
    }

    /// `GET /bazaar/sales`
    pub async fn sales_page(&self, q: &Query) -> String {
        #[derive(Serialize)]
        struct Page {
            days: u32,
            scanned: usize,
            sales: Vec<Sale>,
        }
        let (scanned, sales) = self.sales(q).await;
        page(&Page {
            days: q.days.unwrap_or(DEFAULT_DAYS),
            scanned,
            sales,
        })
    }

    /// `GET /bazaar/items/{id}`: the item's listings (cheapest first), its buy lines (best offer first),
    /// what it sold for in the span of days and its last 20 sales.
    pub async fn item_page(&self, item_id: u32, q: &Query) -> String {
        #[derive(Serialize)]
        struct Page<'a> {
            item_id: u32,
            item_name: String,
            icon: u32,
            listings: Vec<Listing>,
            buy_lines: Vec<BuyLine>,
            sold: SaleStats,
            recent_sales: &'a [Sale],
        }
        let q = Query {
            item_id: Some(item_id),
            days: q.days,
            limit: Some(MAX_ROWS),
            ..Default::default()
        };
        let (_, listings) = self.listings(&q).await;
        let (_, buy_lines) = self.buy_lines(&q).await;
        let (_, sales) = self.sales(&q).await;
        let name = listings
            .first()
            .map(|l| (l.item_name.clone(), l.icon))
            .or_else(|| buy_lines.first().map(|l| (l.item_name.clone(), l.icon)));
        let (item_name, icon) = match name {
            Some(n) => n,
            None => {
                let sql = format!(
                    "SELECT Name, icon FROM `{}` WHERE id = {item_id}",
                    self.db.t("items")
                );
                self.db
                    .rows(&sql)
                    .await
                    .first()
                    .map(|r| (text(r, 0), num(r, 1) as u32))
                    .unwrap_or_default()
            }
        };
        page(&Page {
            item_id,
            item_name,
            icon,
            listings,
            buy_lines,
            sold: stats(q.days.unwrap_or(DEFAULT_DAYS), &sales),
            recent_sales: &sales[..sales.len().min(20)],
        })
    }
}

/// A page as JSON, its members in the order they are declared.
fn page<T: Serialize>(p: &T) -> String {
    serde_json::to_string(p).unwrap_or_else(|_| "{}".into())
}

/// The routes over the database.
pub fn router(api: Api) -> axum::Router {
    use axum::extract::{Path, RawQuery, State};
    use axum::http::header;
    use axum::routing::get;

    type Out = ([(header::HeaderName, &'static str); 1], String);
    fn json(body: String) -> Out {
        (
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            body,
        )
    }
    let q = |q: Option<String>| Query::parse(q.as_deref().unwrap_or(""));
    axum::Router::new()
        .route(
            "/bazaar/listings",
            get(
                move |State(a): State<Api>, RawQuery(r): RawQuery| async move {
                    json(a.listings_page(&q(r)).await)
                },
            ),
        )
        .route(
            "/bazaar/items",
            get(
                move |State(a): State<Api>, RawQuery(r): RawQuery| async move {
                    json(a.items_page(&q(r)).await)
                },
            ),
        )
        .route(
            "/bazaar/items/{id}",
            get(
                move |State(a): State<Api>, Path(id): Path<u32>, RawQuery(r): RawQuery| async move {
                    json(a.item_page(id, &q(r)).await)
                },
            ),
        )
        .route(
            "/bazaar/buylines",
            get(
                move |State(a): State<Api>, RawQuery(r): RawQuery| async move {
                    json(a.buy_lines_page(&q(r)).await)
                },
            ),
        )
        .route(
            "/bazaar/sales",
            get(
                move |State(a): State<Api>, RawQuery(r): RawQuery| async move {
                    json(a.sales_page(&q(r)).await)
                },
            ),
        )
        .with_state(api)
}

#[cfg(test)]
mod tests;
