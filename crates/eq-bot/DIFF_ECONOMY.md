# DIFF_ECONOMY: player economy, expeditions and `/who`, C++ against Rust

`tests/diff_economy/` (in the `diff_cpp` test binary) plays scripted sessions of two bots on the vanilla C++ zone
(upstream 1d9cb5c, Lua on, Perl off) and then on the Rust zone, in the same scratch copy of the PEQ database, and compares
what the bots receive in **windows**: the packets one action brought, plus the database rows read when the window closed
(`notes`). A window is SAME when every kind of packet agrees in count and, after the masks, in body.

## How to run

```
EQBOT_ECONOMY=1 cargo test -p eq-bot --test diff_cpp diff_economy_ -- --nocapture --test-threads 1
```

with the variables of the other `diff_cpp` scenarios (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`). Without
`EQBOT_ECONOMY=1` the tests return at once; the acceptance workflow runs them in their own step of the differential job.
The output has `WINRESULT` (one per window, both sides), `WINHEX` (the bodies of a DIFF window), `WINSUM`, `DBDIFF`
and `STEPFAIL` lines. A DIFF window that is not in `KNOWN` (`diff_economy/mod.rs`) fails the test; so does a step that did not finish.
`EQBOT_ECON_LOG=1` turns on the C++ zone's Trading log (with `EQBOT_KEEP=1` the logs stay in the temp folder).

The scenarios use real PEQ items (a Trader's Satchel, stacks, no-drop items) picked by query, a level 1 dummy NPC, and for
`eparcel` an NPC row with `is_parcel_merchant`. Both stacks start from the same rows.

## Scenarios

| kind | test | what it plays | windows | SAME / DIFF |
|---|---|---|---|---|
| `etrade` | `diff_economy_player_trade_window` | request and answer, item and coin in the window, a split stack, an accept that is reset by an add, both accept (items and coin cross both ways), a bag with an item in it offered and cancelled, the bag changes hands, a no-drop item put in the window (the player is kicked) | 13 | 13 / 0 |
| `ebazaar` | `diff_economy_bazaar_trader_mode` | a trader prices the items of a Trader's Satchel and goes trader; the customer opens the window, searches (any name, a minimum price, a name nobody sells), clicks the trader, buys 5 of a stack of 20, tries an item not for sale, the trader raises a price under the customer, the customer buys the other 15 and then the last item (the trader goes off), the trader stops | 11 | 11 / 0 |
| `ebuyer` | `diff_economy_buyer_mode` | barter: a buyer (a stall door of the scenario) sets a buy line for 10 of an item; a seller searches the buy lines, sells 4, then 6; a sale of an item the seller does not hold; the buyer stops | 7 | 6 / 1 (known) |
| `eparcel` | `diff_economy_parcels` | a parcel merchant: open, send an item, a second parcel at once (the delivery delay), part of a stack, a no-drop item, an unknown name, money (`OP_MoveCoin` then the send), the recipient opens the merchant and retrieves each, retrieves one that is not there | 14 | 14 / 0 |
| `edz` | `diff_economy_expedition_and_instance` | a Lua `#` command makes an expedition (instance, dynamic zone, window), `/dzadd`, accept and decline, `/dzplayerlist`, `/dzlist` timers, an event lockout and a replay lockout set by scripts, a lockout given to the killer of an NPC (`event_death_complete`), `/dzquit`, lock, an invite to nobody, a non-leader's remove, make leader, remove, `/kickplayers exp` | 19 | 18 / 1 (known) |
| `ewho` | `diff_economy_who` | `/who all` and the zone-only `/who` with every filter: name, start of a name, class, race, level range, guild, GM, a name nobody has | 12 | 11 / 1 (known) |

Not played:

- **Mail and chat channels** (`/mail`, `/join`, UCS tells): the harness starts no UCS on either stack.
- **Entering the instance** of an expedition (`OP_ZoneChange` with an instance id): it needs a second zone process for
  an instance of the zone on both stacks, as the zoning scenario has for its second zone; the expedition scenario creates the
  instance and its rows but nobody walks in.
- Whole-stack bazaar buys by **parcel** (`method 1`) and buying across zones, a buyer's sale with compensation items
  (`buyer_trade_items`), method 2 (outside the bazaar) of a barter sale.
- Expedition invites from a character in **another zone** (world relays), the expedition's expiry and the 15/5/1 minute warnings, `OP_DzChooseZone`.

## Masks

In `diff_economy/mod.rs` (with the harness's own list of `diff_cpp.rs`), each with its reason in the source:

- `OP_ClientUpdate`, `OP_SpawnAppearance`, `OP_TimeOfDay`, weather, aggro meter, mana and endurance reports, `OP_ManaChange`
  (a cast-stopped report whose timing follows the zone's tick), `OP_HPUpdate`, `OP_TargetHoTT`; the swings of a kill
  (`OP_Damage`, `OP_PlayerStateAdd/Remove`, `OP_RestState`, `OP_SkillUpdate`): movement, regeneration, rolls and timing.
- A run of 16 digits in `OP_BazaarSearch`, `OP_TraderShop`, `OP_Trader`, `OP_TraderDelItem`, `OP_ShopSendParcel`, `OP_ItemPacket`: item serial numbers
  come from a counter of the process (a few apart between the stacks); in a merchant window item (slot type 9) the slot is the serial too.
- The time of a parcel in its item packet (`blank_parcel_time`).
- What follows the last printable byte of an `OP_FormattedMessage`: the C++ packet sometimes carries four bytes of heap garbage after the arguments (seen once in the "invite accepted" line).
- The last window of `edz` (`/kickplayers`) keeps no database notes: world deletes the emptied expedition and shortens its instance on its own tick, so the tables are a race.
- The seconds of every entry of `OP_DzExpeditionLockoutTimers`, `OP_Death` bytes 20..28 (bind zone and the damage roll).
- Notes are rows without ids, times or serials; an instance's duration is compared in hundreds of seconds (world shortens an empty expedition's instance; the exact second is a timing).

## Divergences found and fixed

Each fix cites the C++ in a comment and has a unit test in `crates/zone`.

| divergence | fix | test |
|---|---|---|
| a player who disconnects, zones or dies in a trade has both sides returned (`Client::OnDisconnect`, client_process.cpp:715-726) but the partner is **not** sent `OP_CancelTrade`; only the client's own cancel is forwarded | `trade_pc.rs` `trade_cancel_clients(.., tell)` | `trade_pc_tests::disconnect_zone_and_death_return_both_sides` |
| `Trade::SendItemData` (trading.cpp:176-184) reads the bag's contents from the trade bag slots, still empty, so the partner gets one item packet for a bag, not one per content item | `trade_pc.rs` `trade_send_item_data` | `trade_pc_tests::a_bag_put_in_the_window_is_shown_to_the_partner_in_one_item_packet` |
| `BuyerAddBuyertoBarterWindow_Struct` is 80 bytes (trading.cpp:3449, worldserver.cpp:3833), Rust sent 84 | `barter.rs` | `barter::tests::the_barter_window_entry_of_a_buyer_in_another_zone_is_80_bytes` |
| `CreateStartingBuyLines` answers each line with the `enabled` and `item_toggle` bytes the client sent (trading.cpp:3256-3265), Rust always sent 1 | `barter.rs` `create_starting_buy_lines` | `barter::tests::a_new_buy_line_is_answered_with_the_flags_the_client_sent` |
| a barter sale puts the item with `PutItemInInventoryWithStacking`: `FindFirstFreeSlotThatFitsItem` takes the first general slot in order and a bag with room counts as its slot (inventory.cpp:4675); Rust used `FindFreeSlot` (empty general slots first) | `barter.rs` `barter_give` | `barter::tests::a_sold_item_goes_into_the_first_bag_with_room_before_a_later_empty_slot` |
| a local barter sale calls `AddMoneyToPP(.., false)` and `TakeMoneyFromPP(.., false)` (trading.cpp:1995): no `OP_MoneyUpdate` to either | `barter.rs` | `barter::tests::a_local_sale_sends_no_money_update` |
| `BuyTraderItem` pays the trader first (`Trader->AddMoneyToPP(.., true)`, the first packet of a sale), then answers the buyer, then `SendTraderItem`, then `FindAndNukeTraderItem` (trading.cpp:1463-1506); Rust nuked first and paid last (the save order that cannot lose an item is kept) | `trader.rs` `buy_trader_item` | order seen by the differential scenario (`ebazaar`); the itests `itest_trader` still pass |
| `BulkSendTraderInventory` sets the merchant slot only of a stackable (trading.cpp:1024); Rust set it for every item | `trader.rs` `bulk_item_slot` | `trader::tests::the_bulk_list_gives_a_merchant_slot_to_stackables_only` |
| expedition window updates: the compass first (`SendUpdatesToZoneMembers`), and on a member change `ProcessMemberAddRemove` (dynamic_zone.cpp:1255): the affected client gets compass, info (cleared when removed) and `DZ_ADDED` / `DZ_REMOVED`; members get the member list when one is added, the name to take out when one is removed; Rust sent the whole window to everybody, several times, on every change (also for a lockout, a leader change, a lock) | `dz.rs` `dz_reload` / `dz_member_changes` | dz unit tests and `itest_dz` pass; the scenario `edz` |
| `DzInviteResponse` sends the new member no lockout timers (they are read at its next zone-in) | `dz.rs` | `edz` |
| a locked expedition's refusal is the plain `DZADD_NOT_ALLOWING` (a simple message) and `DZADD_INVITE_FAIL` names the player as `FormatName` (dynamic_zone.cpp:441-478) | `dz.rs` `handle_dz_add_player` | `dz::tests::an_invite_to_a_locked_expedition_is_refused_with_two_messages`, `a_name_is_formatted_with_a_capital_and_lower_case` |
| a successful `/makeleader` tells the old leader `DZ_LEADER_NAME`; a name that is online but no member is `DZ_NOT_MEMBER` (dynamic_zone.cpp:704) | `dz.rs` `handle_dz_make_leader` | `edz` |
| an expedition made by a script starts with `m_add_replay` true (dynamic_zone_base.h:242): its replay timer goes to members that join | `dz_db.rs` `Dz::new_expedition` | `dz_db::tests::a_new_expedition_gives_the_replay_timer_to_members_that_join` |
| a replay timer in `OP_DzExpeditionLockoutTimers` has event type -1 (`DynamicZone::ReplayTimerID`), Rust sent 0 | `dz.rs` `dz_lockout_timers_packet` | `dz::tests::lockout_timers_skip_expired_and_add_the_rounding_minute` (pinned 0 before) |
| the parcel delivery delay is the rule's value when the client was made (`parcel_timer`, client.cpp:177): 0 is no delay, and a rule changed later does not reach a client already in the zone; Rust kept 30 s for 0 and took the rule at each send | `parcels.rs` `ParcelState::new` | `parcels::integrity_tests::the_parcel_timer_runs_from_the_clients_creation`, `itest_parcels` (delay 0) |

Checked and equal (no fix needed): the trade window packets of items and coin both ways, the accept reset, the kick on a no-drop item,
the parcel send, throttle, no-drop and unknown-name refusals, money, list and retrieve (including a retrieve of something that is not
there), the bazaar's trader on/off, search filters, click, partial and whole-stack buys and the price change under a customer, the barter
stall, line, search and sell, the expedition's invite, accept, decline, quit, lock, kick and the `/dzlist` replies, and `/who all` with every filter.

## Open

- **A second parcel right after the first** (seen once: the C++ let it through 1.7 s after the first with a 6 s delay, the Rust
  zone refused it): explained, not a difference. Both time the delay from the client's creation and `Timer::Enable` does not
  restart it, so after a first send within the delay of creation the second one passes as soon as the client is 6 s old;
  whether it is that old 1.7 s later depends on how long the client took to get there.
- **Barter sale of an item the line is not for** (`ebuyer`, "B sells an item it does not have", in `KNOWN`): the C++ trusts the item id
  of the sell packet and answers an unheld item with error 6 and then the failure; the Rust zone checks the buyer's line first and refuses
  at once. A guard (a seller could sell any item into any line); kept.
- **Order of the lockout list** (`edz`, "A kills the NPC...", in `KNOWN`): C++ keeps the client's lockouts in the order they arrived; Rust reads
  them from the database in event-name order. The entries agree.
- **`/who` zone list order** (`ewho`, in `KNOWN`): the list is in entity id order on both stacks; the ids differ (see the mask note).
- **Cancel of a trade**: the Rust zone returns both sides when one cancels, the C++ returns the canceller's side and waits for the partner
  client's own cancel (documented in `trade_pc.rs`; a client that never answers would keep the coin). The scenario has the partner answer
  as a real client does, so the windows agree; kept as a guard.
- **UCS** (mail, channels, tells through the chat server) and **entering an instance** are not played (see above).
