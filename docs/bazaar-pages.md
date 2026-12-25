# Bazaar pages

Not in the C++, and read-only: what the traders have listed, what the buyers want and what was sold, as JSON,
on the same port as the event feed (`server.api.port`, bound to 127.0.0.1 only). Every route is a `SELECT` on
tables the game already keeps; nothing is written and the game is the same with the pages on or off. Prices
are in copper, as the tables hold them (1 platinum = 1000).

| Route | Answer |
|---|---|
| `GET /bazaar/listings` | `{"total", "listings": [...]}`: one entry per item a trader has up for sale, cheapest first |
| `GET /bazaar/items` | `{"items": [...]}`: the listings by item (`listings`, `sellers`, `low`, `high`), by name |
| `GET /bazaar/items/{id}` | one item: its `listings`, its `buy_lines`, `sold` (what it sold for) and its last 20 `recent_sales` |
| `GET /bazaar/buylines` | `{"total", "buy_lines": [...]}`: the buy lines of the buyers, the best offer first, with what a buyer gives besides coin (`trade_items`) |
| `GET /bazaar/sales` | `{"days", "scanned", "sales": [...]}`: the sales the server logged, newest first |

Filters: `item=` (part of the name), `item_id=`, `seller=`, `buyer=`, `min_price=`, `max_price=`; on the
sales also `character=` (buyer or seller) and `days=` (7 without it). `limit=` (100 without it, 1,000 at
most) and `offset=` page through; `sort=` is `price`, `-price`, `newest` or `name` on the listings,
`price`, `-price` or `listings` on the items, `price` or `name` on the buy lines.

```sh
curl 'http://127.0.0.1:9200/bazaar/listings?item=dagger&max_price=5000'
```

```json
{"total":1,"listings":[{"id":1,"item_id":9001,"item_name":"Rusty Dagger","icon":592,"charges":1,
 "price":4000,"seller_id":12,"seller":"Soandso","zone_id":151,"instance_id":0,"augments":[],
 "listed":1796350489,"busy":false}]}
```

`sold` of `/bazaar/items/{id}` is `{"days", "sales", "quantity", "low", "high", "average", "last_price",
"last_time"}`; `average` is the coin paid by the number sold. A sale is `{"time", "kind", "item_id",
"item_name", "quantity", "price", "total", "buyer", "seller", "zone_id"}` with `kind` `trader` (bought from
a trader) or `barter` (sold to a buyer).

Three limits of the sales:

- They are read from `player_event_logs` (player events 38 `Trader Purchase` and 53 `Barter Transaction`,
  both on by default), so they go back as far as that table does: `retention_days` of the two types in
  `player_event_log_settings`, 7 days by default.
- A sale shows after world has written its batch of events (rule
  `Logging:BatchPlayerEventProcessIntervalSeconds`); for the moment it happens, read `/events`.
- One request reads the newest 20,000 rows of the two types in its span of days (`scanned` says how many it
  read).

The code is `crates/world/src/bazaar_api.rs`.
