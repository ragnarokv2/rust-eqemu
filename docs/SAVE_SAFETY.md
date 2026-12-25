# Save safety

What is guaranteed about saves of items, coins and points when the database drops a connection, answers late, or
the server is killed in between. A save that is not named here has no guarantee.

States:

- **fixed**: a test cuts the connection (or refuses the write) at that point and fails without the fix.
- **safe**: one statement or one transaction, or a write that gives the same result when run twice.

The **safe** rows come from reading the code. They were not reproduced. The upstream C++ was not read again for them.

## The retry rule

The write queue (`crates/zone/src/writer.rs`, `run_with_retry`) runs a whole job again when one of its queries
failed, also when only the reply to a `COMMIT` was lost. So every queued job must be safe to run twice: replace,
delete and insert in one transaction, set, or a relative change guarded by an id.

Three limits of the queue:

- The queue is in memory. A killed server loses what it had not written.
- A statement sent directly (not through the queue) is not sent again.
- Two jobs are two writes. What must hold together goes in one job.

## Fixed

| Site | Lost reply | Server killed between writes | State |
|---|---|---|---|
| Player trade: both sides' items and coin (`trade_pc.rs`, `trade_swap`) | Run twice, same result. | One transaction for both characters. Coin offered in an open window stays saved as its owner's. | fixed |
| NPC hand-in: the items handed in, and the items and coin the script gives for them (`trade.rs`) | Run twice, same result. | One transaction. | fixed |
| Sending a parcel: an item or coin (`parcels.rs`, `do_parcel_send`) | The parcel is read back; if that fails, the sender is kicked and what was sent is not saved back to them. | The parcel and what leaves the sender are one transaction. Nothing is sent while the sender's saves are behind. | fixed |
| Retrieving a parcel: an item or coin (`parcels.rs`, `do_parcel_retrieve`) | Run twice, same result. | The parcel's delete and the save of what it pays are one transaction. | fixed |
| Guild bank deposit and withdrawal (`guild_bank.rs`) | The cursor is read back; if that fails, the player is kicked and their items are not saved. | One transaction. | fixed |
| Veteran reward claim (`ops_items.rs`, `try_reward`) | One claim is used for one item. | The claim is taken first, in the item's transaction; without it nothing is given. | fixed |
| Summon of a buried corpse (`player_corpse.rs`) | The corpse row is read back before the corpse appears. | The row is written before the corpse appears. | fixed |
| AA purchase (`aa.rs`, `save_aa`) | Run twice, same result. | Rank and points are one transaction, written through the save queue. | fixed |
| Coin looted from a player's corpse (`corpse.rs`) | Run twice, same result. | The looter's purse and the corpse row change in one transaction, also when the looter has zoned meanwhile. | fixed |
| Items looted from a player's corpse (`corpse.rs`) | Run twice, same result. | The looter's item and the corpse row change in one transaction: the item is saved in one of the two places. | fixed |
| Tribute rows (`zonedb.rs`, `save_character_tribute`) | Run twice, same result. | One transaction. | fixed |
| Crystals to items and back (`augments.rs`) | Run twice, same result. | One transaction. | fixed |
| Augment insert, remove, destroy (`augments.rs`, `handle_augment_item`) | Run twice, same result. | One transaction. | fixed |
| Barter sale in the same zone (`barter.rs`, `barter_sale`) | Run twice, same result. | Both sides' items and coin are one transaction; refused, neither side changes. | fixed |
| Bazaar buy in the same zone (`trader.rs`, `buy_trader_item`) | Run twice, same result. | The buyer's coin and item and the trader's item and pay are one transaction. | fixed |
| Bazaar parcel purchase (`trader.rs`, `bazaar_purchase_request`) | Run twice, same result. | The buyer's parcel, the item off the trader, the pay and the trader's row are one transaction. | fixed |
| Shared bank of a character with no `inventory` rows (`inventory_db.rs`, `build_inventory`) | Not a lost reply. | Not a crash: the shared bank is loaded and sent. | fixed |

## Safe

- Inventory move, swap, stack and split, with bank, shared bank and bags: one held transaction.
- Item delete and destroy, the multi-item move, adding an item to a trade, returning a trade item.
- Merchant buy and sell, alternate currency, tradeskill combines, bot trades: one transaction each.
- Coin moves (absolute values) and the shared platinum (guarded by an id).
- Listing items for trader or barter, closing a world container, picking up from the ground.
- A new corpse at death: one guarded transaction.
- AA refund and reset, task state, buffs, pet info, persistent timers, merc buffs, raids, zone state.
- The character save's currency, bind points and character data: absolute writes.
- Zone change: a zone-in that cannot read the character, inventory, tasks or disciplines is refused.
