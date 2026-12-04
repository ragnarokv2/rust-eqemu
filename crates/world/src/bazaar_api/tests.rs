use super::*;

fn api() -> Api {
    Api::new(Db::offline())
}

#[test]
fn the_query_string_becomes_the_filters() {
    let q = Query::parse(
        "item=Rusty%20Dagger&item_id=1001&seller=Soandso&buyer=Other&character=Third&min_price=5&max_price=9000&days=30&limit=5&offset=10&sort=-PRICE",
    );
    assert_eq!(
        q,
        Query {
            item: Some("Rusty Dagger".into()),
            item_id: Some(1001),
            seller: Some("Soandso".into()),
            buyer: Some("Other".into()),
            character: Some("Third".into()),
            min_price: Some(5),
            max_price: Some(9000),
            days: Some(30),
            limit: Some(5),
            offset: 10,
            sort: Some("-price".into()),
        }
    );
    // nothing asked, or asked badly: no filter, and the page sizes hold
    assert_eq!(Query::parse(""), Query::default());
    assert_eq!(
        Query::parse("item=&item_id=x&min_price=-1&limit=many"),
        Query::default()
    );
    assert_eq!(Query::default().rows(), DEFAULT_ROWS);
    assert_eq!(Query::parse("limit=999999").rows(), MAX_ROWS);
    assert_eq!(Query::parse("limit=0").rows(), 0);
}

#[test]
fn text_from_the_address_cannot_leave_its_quotes() {
    assert_eq!(like("dagger"), "'%dagger%'");
    assert_eq!(like("50%_off"), "'%50\\%\\_off%'");
    assert_eq!(like("a' OR '1'='1"), "'%a\\' OR \\'1\\'=\\'1%'");
    assert_eq!(quoted("x\\' --"), "'x\\\\\\' --'");
    let q = Query::parse("item=a'%20OR%201=1%20--%20&seller=x'%3BDROP%20TABLE%20trader%3B--");
    let (count, rows) = api().listings_sql(&q);
    for sql in [count, rows] {
        assert!(sql.contains("i.Name LIKE '%a\\' OR 1=1 --%'"), "{sql}");
        assert!(
            sql.contains("c.name = 'x\\';DROP TABLE trader;--'"),
            "{sql}"
        );
    }
}

#[test]
fn the_statements_only_select() {
    let a = api();
    let q = Query::parse("item_id=7&min_price=10&max_price=20&sort=newest&limit=3&offset=6");
    let (count, rows) = a.listings_sql(&q);
    assert_eq!(
        count,
        "SELECT COUNT(*) FROM `trader` t LEFT JOIN `items` i ON i.id = t.item_id LEFT JOIN `character_data` c ON c.id = t.char_id WHERE 1 AND t.item_id = 7 AND t.item_cost >= 10 AND t.item_cost <= 20"
    );
    assert!(
        rows.ends_with(" ORDER BY t.listing_date DESC, t.id DESC LIMIT 6, 3"),
        "{rows}"
    );
    // cheapest first without `sort=`, the best offer first for the buy lines
    assert!(
        a.listings_sql(&Query::default())
            .1
            .ends_with(" ORDER BY t.item_cost, t.id LIMIT 0, 100")
    );
    let (_, lines) = a.buy_lines_sql(&Query::parse("buyer=Bb&item=bread"));
    assert!(
        lines.ends_with(
            "FROM `buyer_buy_lines` l JOIN `buyer` b ON b.id = l.buyer_id WHERE 1 AND l.item_name LIKE '%bread%' AND b.char_name = 'Bb' ORDER BY l.item_price DESC, l.id LIMIT 0, 100"
        ),
        "{lines}"
    );
    let items = a.items_sql(&Query::parse("sort=listings"));
    assert!(
        items.contains(
            "GROUP BY t.item_id, i.Name, i.icon ORDER BY COUNT(*) DESC, i.Name LIMIT 0, 100"
        ),
        "{items}"
    );
    let sales = a.sales_sql(&Query::parse("days=2"), 1_000_000);
    assert!(
        sales.contains("FROM `player_event_logs` e LEFT JOIN `character_data` c"),
        "{sales}"
    );
    assert!(
        sales.ends_with("WHERE e.event_type_id IN (38, 53) AND e.created_at >= FROM_UNIXTIME(827200) ORDER BY e.id DESC LIMIT 20000"),
        "{sales}"
    );
    for sql in [count, rows, lines, items, sales] {
        assert!(sql.starts_with("SELECT "), "{sql}");
    }
}

const PURCHASE: &[u8] = br#"{"item_id":1425,"item_name":"Tundrabear Sandwich","trader_id":1,"trader_name":"Bazseller","price":500,"quantity":2,"charges":5,"total_cost":1000,"player_money_balance":49500}"#;
const BARTER: &[u8] = br#"{"status":"Successful Barter Transaction","item_id":1425,"item_quantity":2,"item_name":"Tundrabear Sandwich","trade_items":[],"buyer_name":"Barterbuyer","seller_name":"Bartersell","total_cost":900}"#;

#[test]
fn a_logged_event_becomes_one_sale() {
    let s = sale_of(38, 1_700_000_000, 151, "Bazbuyer", PURCHASE).unwrap();
    assert_eq!(
        s,
        Sale {
            time: 1_700_000_000,
            kind: "trader",
            item_id: 1425,
            item_name: "Tundrabear Sandwich".into(),
            quantity: 2,
            price: 500,
            total: 1000,
            buyer: "Bazbuyer".into(),
            seller: "Bazseller".into(),
            zone_id: 151,
        }
    );
    // a barter sale is logged for both sides: the buyer's row counts, the seller's is the same sale
    let b = sale_of(53, 5, 151, "Barterbuyer", BARTER).unwrap();
    assert_eq!(
        (b.kind, b.quantity, b.price, b.total),
        ("barter", 2, 450, 900)
    );
    assert_eq!(
        (b.buyer.as_str(), b.seller.as_str()),
        ("Barterbuyer", "Bartersell")
    );
    assert_eq!(sale_of(53, 5, 151, "Bartersell", BARTER), None);
    let failed = String::from_utf8_lossy(BARTER).replace("Successful", "Failed");
    assert_eq!(sale_of(53, 5, 151, "Barterbuyer", failed.as_bytes()), None);
    // another event type, a body that is not JSON, a body without an item
    assert_eq!(sale_of(39, 5, 151, "Bazseller", PURCHASE), None);
    assert_eq!(sale_of(38, 5, 151, "Bazbuyer", b"{}"), None);
    assert_eq!(sale_of(38, 5, 151, "Bazbuyer", b"junk"), None);
}

#[test]
fn the_stats_of_sales() {
    assert_eq!(
        stats(7, &[]),
        SaleStats {
            days: 7,
            ..Default::default()
        }
    );
    let sale = |time, quantity: u32, price: u64| Sale {
        time,
        quantity,
        price,
        total: price * u64::from(quantity),
        ..sale_of(38, 0, 0, "x", PURCHASE).unwrap()
    };
    // newest first: 1 at 700, 3 at 400, 1 at 900
    let s = stats(30, &[sale(30, 1, 700), sale(20, 3, 400), sale(10, 1, 900)]);
    assert_eq!(
        s,
        SaleStats {
            days: 30,
            sales: 3,
            quantity: 5,
            low: 400,
            high: 900,
            average: 560,
            last_price: 700,
            last_time: 30,
        }
    );
}

/// One GET on a new connection: the body as JSON.
async fn get(addr: std::net::SocketAddr, path: &str) -> serde_json::Value {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut buf = vec![];
    s.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    assert!(text.starts_with("HTTP/1.1 200"), "{path}: {text}");
    assert!(
        text.to_lowercase()
            .contains("content-type: application/json"),
        "{text}"
    );
    let body = text.split_once("\r\n\r\n").unwrap().1;
    // the members come in the order the pages document, not by name
    if path == "/bazaar/listings" {
        assert!(
            body.starts_with(r#"{"total":4,"listings":[{"id":2,"item_id":9002,"item_name":"#),
            "{body}"
        );
    }
    serde_json::from_str(body).unwrap_or_else(|e| panic!("{path}: {e}: {text}"))
}

/// The pages over real tables (scratch copies): two traders, a buyer with a line that also gives an item,
/// two logged trader purchases, a barter sale logged for both sides, one row too old.
#[test]
fn the_pages_read_the_tables() {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set, skipping the bazaar pages test");
        return;
    };
    crate::run_big_stack(async move {
        use mysql_async::prelude::Queryable;
        let Ok(opts) =
            eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
        else {
            return;
        };
        let pool = mysql_async::Pool::new(opts);
        let Ok(mut c) = pool.get_conn().await else {
            eprintln!("database not reachable, skipping the bazaar pages test");
            return;
        };
        const TABLES: [&str; 7] = [
            "trader",
            "items",
            "character_data",
            "buyer",
            "buyer_buy_lines",
            "buyer_trade_items",
            "player_event_logs",
        ];
        let p = format!("zz_rustworld_baz{}_", std::process::id());
        c.query_drop("SET SESSION sql_mode = ''").await.unwrap();
        for t in TABLES {
            c.query_drop(format!("DROP TABLE IF EXISTS {p}{t}"))
                .await
                .unwrap();
            c.query_drop(format!("CREATE TABLE {p}{t} LIKE {t}"))
                .await
                .unwrap();
        }
        for sql in [
            "INSERT INTO {p}items (id, Name, icon) VALUES (9001, 'Rusty Dagger', 592), (9002, 'Bread_100% rye', 537), (9003, 'Cloth Cap', 640)",
            "INSERT INTO {p}character_data (id, account_id, name) VALUES (11, 1, 'Sella'), (12, 2, 'Sellb'), (13, 3, 'Buya')",
            // Sella: a dagger at 5000 with an augment, bread at 20; Sellb: a dagger at 4000 (being bought), a cap
            "INSERT INTO {p}trader (id, char_id, item_id, aug_slot_1, aug_slot_3, item_sn, item_charges, item_cost, slot_id, char_entity_id, char_zone_id, char_zone_instance_id, active_transaction, listing_date) VALUES \
             (1, 11, 9001, 9003, 0, 101, 1, 5000, 0, 5, 151, 0, 0, FROM_UNIXTIME(1700000100)), \
             (2, 11, 9002, 0, 0, 102, 20, 20, 1, 5, 151, 0, 0, FROM_UNIXTIME(1700000200)), \
             (3, 12, 9001, 0, 0, 103, 1, 4000, 0, 6, 151, 2, 1, FROM_UNIXTIME(1700000300)), \
             (4, 12, 9003, 0, 0, 104, 1, 750, 1, 6, 151, 2, 0, FROM_UNIXTIME(1700000400))",
            "INSERT INTO {p}buyer (id, char_id, char_entity_id, char_name, char_zone_id, char_zone_instance_id, transaction_date, welcome_message) VALUES (7, 13, 9, 'Buya', 151, 0, NOW(), 'hi')",
            "INSERT INTO {p}buyer_buy_lines (id, buyer_id, char_id, buy_slot_id, item_id, item_qty, item_price, item_icon, item_name) VALUES \
             (21, 7, 13, 0, 9001, 2, 3500, 592, 'Rusty Dagger'), (22, 7, 13, 1, 9003, 5, 600, 640, 'Cloth Cap')",
            "INSERT INTO {p}buyer_trade_items (id, buyer_buy_lines_id, item_id, item_qty, item_icon, item_name) VALUES (31, 21, 9002, 4, 537, 'Bread_100% rye')",
        ] {
            let sql = sql.replace("{p}", &p);
            c.query_drop(&sql)
                .await
                .unwrap_or_else(|e| panic!("{sql}: {e}"));
        }
        let now = eq_db_repos::now();
        let dagger = |price: u32, quantity: u32, trader: &str| {
            format!(
                r#"{{"item_id":9001,"item_name":"Rusty Dagger","trader_id":11,"trader_name":"{trader}","price":{price},"quantity":{quantity},"charges":1,"total_cost":{},"player_money_balance":1}}"#,
                price * quantity
            )
        };
        let barter = r#"{"status":"Successful Barter Transaction","item_id":9003,"item_quantity":2,"item_name":"Cloth Cap","trade_items":[],"buyer_name":"Buya","seller_name":"Sellb","total_cost":1200}"#;
        for (id, character, kind, age, data) in [
            (1, 13, 38, 40 * 86_400, dagger(9999, 1, "Sella")),
            (2, 13, 38, 3 * 86_400, dagger(4500, 1, "Sella")),
            (3, 12, 38, 3600, dagger(4200, 2, "Sella")),
            (4, 13, 53, 600, barter.to_string()),
            (5, 12, 53, 600, barter.to_string()),
            // the trader's own row of sale 3, and an event of another type
            (6, 11, 39, 3600, dagger(4200, 2, "Sella")),
            (7, 13, 14, 60, r#"{"item_id":9001}"#.to_string()),
        ] {
            c.exec_drop(
                format!(
                    "INSERT INTO {p}player_event_logs (id, account_id, character_id, zone_id, instance_id, x, y, z, heading, event_type_id, event_type_name, event_data, etl_table_id, created_at) \
                     VALUES ({id}, 1, {character}, 151, 0, 0, 0, 0, 0, {kind}, 'x', ?, 0, FROM_UNIXTIME({}))",
                    now - age
                ),
                (data,),
            )
            .await
            .unwrap();
        }

        let mut api = Api::new(Db::with_scratch_prefix(pool.clone(), &p));
        api.log_table = format!("{p}player_event_logs");
        let (addr, _task) = eq_events::serve_router(0, router(api)).await.unwrap();
        let ids = |v: &serde_json::Value, list: &str| -> Vec<i64> {
            v[list]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["id"].as_i64().unwrap())
                .collect()
        };

        // ---- listings: cheapest first
        let v = get(addr, "/bazaar/listings").await;
        assert_eq!(
            (v["total"].as_u64(), ids(&v, "listings")),
            (Some(4), vec![2, 4, 3, 1])
        );
        assert_eq!(
            v["listings"][3],
            serde_json::json!({
                "id": 1, "item_id": 9001, "item_name": "Rusty Dagger", "icon": 592, "charges": 1,
                "price": 5000, "seller_id": 11, "seller": "Sella", "zone_id": 151, "instance_id": 0,
                "augments": [9003], "listed": 1_700_000_100, "busy": false
            })
        );
        assert_eq!(v["listings"][2]["busy"], true);
        assert_eq!(v["listings"][2]["instance_id"], 2);
        let v = get(addr, "/bazaar/listings?item=dagger&sort=-price").await;
        assert_eq!(
            (v["total"].as_u64(), ids(&v, "listings")),
            (Some(2), vec![1, 3])
        );
        let v = get(addr, "/bazaar/listings?seller=sellb&sort=newest").await;
        assert_eq!(ids(&v, "listings"), [4, 3]);
        let v = get(addr, "/bazaar/listings?min_price=700&max_price=4000").await;
        assert_eq!(ids(&v, "listings"), [4, 3]);
        let v = get(addr, "/bazaar/listings?item_id=9001&limit=1&offset=1").await;
        assert_eq!(
            (v["total"].as_u64(), ids(&v, "listings")),
            (Some(2), vec![1])
        );
        // `%` and `_` in the search are the characters themselves
        let v = get(addr, "/bazaar/listings?item=100%25").await;
        assert_eq!(ids(&v, "listings"), [2]);
        let v = get(addr, "/bazaar/listings?item=%25").await;
        assert_eq!(ids(&v, "listings"), [2]);
        let v = get(addr, "/bazaar/listings?item=d_gger").await;
        assert_eq!(v["total"], 0);
        let v = get(addr, "/bazaar/listings?item=x'%20OR%20'1'='1").await;
        assert_eq!(v["total"], 0);

        // ---- by item
        let v = get(addr, "/bazaar/items").await;
        assert_eq!(
            v["items"],
            serde_json::json!([
                {"item_id": 9002, "item_name": "Bread_100% rye", "icon": 537, "listings": 1, "sellers": 1, "low": 20, "high": 20},
                {"item_id": 9003, "item_name": "Cloth Cap", "icon": 640, "listings": 1, "sellers": 1, "low": 750, "high": 750},
                {"item_id": 9001, "item_name": "Rusty Dagger", "icon": 592, "listings": 2, "sellers": 2, "low": 4000, "high": 5000},
            ])
        );
        let v = get(addr, "/bazaar/items?sort=listings&limit=1").await;
        assert_eq!(v["items"][0]["item_id"], 9001);

        // ---- buy lines: the best offer first, with what the buyer gives besides coin
        let v = get(addr, "/bazaar/buylines").await;
        assert_eq!(
            (v["total"].as_u64(), ids(&v, "buy_lines")),
            (Some(2), vec![21, 22])
        );
        assert_eq!(
            v["buy_lines"][0],
            serde_json::json!({
                "id": 21, "item_id": 9001, "item_name": "Rusty Dagger", "icon": 592, "quantity": 2,
                "price": 3500, "buyer_id": 13, "buyer": "Buya", "zone_id": 151, "instance_id": 0,
                "trade_items": [{"item_id": 9002, "item_name": "Bread_100% rye", "icon": 537, "quantity": 4}]
            })
        );
        assert_eq!(v["buy_lines"][1]["trade_items"], serde_json::json!([]));
        let v = get(addr, "/bazaar/buylines?item=cap&buyer=buya&min_price=600").await;
        assert_eq!(ids(&v, "buy_lines"), [22]);
        let v = get(addr, "/bazaar/buylines?buyer=nobody").await;
        assert_eq!(v["total"], 0);

        // ---- sales of the last 7 days, newest first: the barter sale once, the 40 day old one not
        let v = get(addr, "/bazaar/sales").await;
        let sales = v["sales"].as_array().unwrap();
        let brief: Vec<(&str, u64, u64, &str, &str)> = sales
            .iter()
            .map(|s| {
                (
                    s["kind"].as_str().unwrap(),
                    s["price"].as_u64().unwrap(),
                    s["quantity"].as_u64().unwrap(),
                    s["buyer"].as_str().unwrap(),
                    s["seller"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            brief,
            [
                ("barter", 600, 2, "Buya", "Sellb"),
                ("trader", 4200, 2, "Sellb", "Sella"),
                ("trader", 4500, 1, "Buya", "Sella"),
            ]
        );
        assert_eq!(
            (v["days"].as_u64(), v["scanned"].as_u64()),
            (Some(7), Some(4))
        );
        assert_eq!(sales[1]["total"], 8400);
        assert!(
            (sales[1]["time"].as_i64().unwrap() - (now - 3600)).abs() <= 1,
            "{}",
            sales[1]
        );
        let v = get(addr, "/bazaar/sales?days=60&item=dagger").await;
        assert_eq!(v["sales"].as_array().unwrap().len(), 3);
        let v = get(addr, "/bazaar/sales?character=sellb").await;
        assert_eq!(v["sales"].as_array().unwrap().len(), 2);
        let v = get(addr, "/bazaar/sales?buyer=sellb").await;
        assert_eq!(v["sales"].as_array().unwrap().len(), 1);
        let v = get(addr, "/bazaar/sales?seller=sella&min_price=4400").await;
        assert_eq!(v["sales"].as_array().unwrap().len(), 1);

        // ---- one item
        let v = get(addr, "/bazaar/items/9001").await;
        assert_eq!(
            (v["item_name"].as_str(), v["icon"].as_u64()),
            (Some("Rusty Dagger"), Some(592))
        );
        assert_eq!(
            (ids(&v, "listings"), ids(&v, "buy_lines")),
            (vec![3, 1], vec![21])
        );
        assert_eq!(
            v["sold"],
            serde_json::json!({
                "days": 7, "sales": 2, "quantity": 3, "low": 4200, "high": 4500, "average": 4300,
                "last_price": 4200, "last_time": v["recent_sales"][0]["time"]
            })
        );
        assert_eq!(v["recent_sales"].as_array().unwrap().len(), 2);
        let v = get(addr, "/bazaar/items/9001?days=60").await;
        assert_eq!(
            (v["sold"]["sales"].as_u64(), v["sold"]["high"].as_u64()),
            (Some(3), Some(9999))
        );
        // an item nobody lists is named from the item table; an unknown one has no name
        let v = get(addr, "/bazaar/items/9002").await;
        assert_eq!(
            (v["item_name"].as_str(), ids(&v, "buy_lines")),
            (Some("Bread_100% rye"), vec![])
        );
        let v = get(addr, "/bazaar/items/424242").await;
        assert_eq!(
            (v["item_name"].as_str(), v["sold"]["sales"].as_u64()),
            (Some(""), Some(0))
        );

        for t in TABLES {
            c.query_drop(format!("DROP TABLE IF EXISTS {p}{t}"))
                .await
                .unwrap();
        }
    });
}
