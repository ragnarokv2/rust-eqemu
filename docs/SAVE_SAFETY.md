# Save safety

Which saves of items, coins, points and experience can lose or double something when the database drops a
connection, answers late, or the server is killed in between.

States:

- **fixed**: a test cuts the connection (or refuses the write) at that point and fails without the fix.
- **safe**: one statement or one transaction, or a write that gives the same result when run twice.
- **listed**: a known window that is still open.

The **safe** and **listed** rows come from reading the code. They were not reproduced.

## The retry rule

The write queue (`crates/zone/src/writer.rs`, `run_with_retry`) runs a whole job again when one of its queries
failed, also when only the reply to a `COMMIT` was lost. So every queued job must be safe to run twice: replace,
delete and insert in one transaction, set, or a relative change guarded by an id. The queued jobs that were checked
keep that rule, so the rule itself needed no change.

Three limits of the queue matter below:

- The queue is in memory. A killed server loses what it had not written.
- A statement sent directly (not through the queue) is not sent again. A lost reply only makes the caller think
  that it failed.
- Two jobs are two writes. Most windows below are a pair that was split over two jobs.

## Fixed

| Site | Lost reply | Crash between two writes | State |
|---|---|---|---|
| Guild bank deposit and withdrawal (`guild_bank.rs`) | A lost `COMMIT` reply doubled or lost the item. The cursor is now read back; if that fails, the player is kicked and their items are not saved. | One transaction. | fixed |
| Veteran reward claim (`ops_items.rs`, `try_reward`) | Gave the item and kept the claim. | Same. The claim now goes in the item's transaction, guarded by the amount read. | fixed |
| Summon of a buried corpse (`player_corpse.rs`) | A lootable corpse beside a row still buried, so the items came again. The row is written first and read back. | Same. | fixed |
| AA purchase (`aa.rs`, `save_aa`) | Run twice, same result. | Kept the rank and gave the points back. Now one transaction. | fixed |
| Coin looted from another player's corpse (`corpse.rs`) | Run twice, same result. | The coin was on neither. The looter's save now goes first. | fixed |
| Tribute rows (`zonedb.rs`, `save_character_tribute`) | Run twice, same result. | No tributes left between the delete and the inserts. Now one transaction. | fixed |
| Crystals to items and back (`augments.rs`) | Run twice, same result. | Kept both or neither. Now one transaction. | fixed |
| Augment insert, remove, destroy (`augments.rs`, `handle_augment_item`) | Run twice, same result. | The item or augment was gone. Now one transaction. | fixed |
| Barter sale in the same zone (`barter.rs`, `barter_sale`) | Run twice, same result. | The seller's items left and no coin was saved. Each side's coin now goes with what left it. | fixed |
| Bazaar buy (`trader.rs`, `buy_trader_item`) | Run twice, same result. | Buyer paid without the item, or trader lost the item without pay. | fixed |
| Bazaar parcel purchase (`trader.rs`, `bazaar_purchase_request`) | Run twice, same result. | Trader lost the item without pay. | fixed |
| Shared bank of a character with no `inventory` rows (`inventory_db.rs`, `build_inventory`) | Not a lost reply. | Not a crash: the shared bank was not loaded, so a put into one of its slots replaced the item there (the C++ does the same). It is now loaded and sent. | fixed |

## Listed: across zones, held in memory

| Site | Lost reply | Crash between two writes | State |
|---|---|---|---|
| Bazaar buy from another zone (`trader.rs`, `buy_trader_item_outside_bazaar`) | The claim is sent once; a lost reply reads as failed. | The pending sale is in memory: coin lost, trader row left claimed. | listed |
| Answer and refund of that buy (`trader.rs`, `bazaar_purchase_answer`) | Not checked. | The refund is in memory only and is lost on restart. | listed |
| Barter from another zone (`barter.rs`, `begin_remote_sale`, `remote_sale_commit`, `remote_sale_complete`, `return_escrow`) | Not checked. | The goods wait in memory: the seller can lose the items, or the coin for them. | listed |
| Barter goods sent as a parcel (`barter.rs`, `barter_parcel_try`) | A direct insert. A lost reply reads as failed and the parcel is sent again: two parcels. | The list of parcels still owed is in memory: the item is lost. | listed |

## Listed: other

| Site | Lost reply | Crash between two writes | State |
|---|---|---|---|
| Parcel send, item or money (`parcels.rs`, `do_parcel_send`) | The parcel row is read back. A row that cannot be read counts as not sent: two copies. | The parcel is written, then the sender's delete is queued: two copies. | listed |
| Parcel retrieve (`parcels.rs`, `do_parcel_retrieve`) | Narrow double for a partly filled stack. | Two copies when killed before the commit. | listed |
| Guild bank slots (table `guild_bank`) | See above. | No unique key on (`guild_id`, `area`, `slot`). | listed |
| Player trade (`trade_pc.rs`, `finish_trade`) | Queued, run twice, same result. | Two jobs, receiver first: two copies at worst. Coin in the trade window is in memory only and is lost. | listed |
| NPC hand-in (`trade.rs`, `handle_trade_accept_click`) | Not checked. | Items and coin are in memory until the quest answers: lost. | listed |
| Shared bank row of an item that is not in `items` (`inventory_db.rs`, `build_inventory`) | Not a lost reply. | Not shown, so a put into its slot replaces the row. | listed |
| World containers (`world_containers.rs`, `save_world_container`, `swap_world_container_body`) | A late retry can put back items that another player took. | Delete then insert, no transaction: items lost, or a narrow double. | listed |
| Bandolier, evolving item xp (`bandolier.rs`, `evolving_items.rs`) | Not checked. | Separate writes. | listed |
| Scroll memorize and scribe (`spell_book.rs`, `item_scroll.rs`) | Not checked. | Separate writes, minor. | listed |
| Dropping an item on the ground (`doors.rs`, `drop_item`) | Not checked. | The ground object is in memory: item lost. | listed |
| Merchant temporary stock (`merchant.rs`, buy) | Not checked. | The stock count is lowered after the buy: an item can be bought twice. | listed |
| Guild tribute item and platinum donation (`guild_tribute.rs`) | Errors are ignored: a failed delete doubles the item. World also writes the guild's favor. | Platinum or item gone without favor. | listed |
| Personal tribute (`tribute.rs`, `tribute_item`, `tribute_money`) | Not checked. | The points are in memory: lost. | listed |
| Adventure merchant and rewards (`adventure.rs`) | Not checked. | Crystals or a sold item lost, points lost; an LDoN or PvP point purchase can be free. | listed |
| Task reward (`task_manager.rs`, `reward_task`) | Not checked. | The completion is safe; a reward can be granted again (intended). | listed |
| Corpse saved outside a death (`player_corpse.rs`, `save_player_corpse`) | A second corpse. | A corpse without items: no transaction. | listed |
| Coin split across zones (`titles.rs`, `handle_split`) | Not checked. | Not verified. | listed |
| Character creation (`world/src/charcreate.rs`, `dbchar.rs` `reserve_name`) | Not checked. | No transaction: a half-made character. | listed |
| Zone change (`zoning.rs`, `zone_entry.rs`) | A job that is given up or refused lets the next zone load old rows. | Loading waits 10 s for the old zone's writes, then reads anyway. Shutdown flushes with time limits. | listed |
| Held saves with the shared bank (`verify_shared`) | Run twice, same result. | Sends the held writes early, so one action can be two transactions. | listed |
| Delete then insert without a transaction (`world/src/adventure.rs`, `world/src/shared_tasks.rs`; zone appearance, aura, potion belt, dye, disciplines, instances, quest cooldowns, task timers, trader area, zone NPCs, GM `invsnapshot restore`) | Not checked. | The rows are gone until the next save. | listed |

Also seen while reading, and not a save window: `world/src/dbchar.rs`, `eq-db-repos/src/copy_character.rs` and
`schema_tables.rs` list `character_corpses` by `id` where the character column is `charid`.

## Safe

- Inventory move, swap, stack and split, with bank, shared bank and bags: one held transaction.
- Item delete and destroy, the multi-item move, adding an item to a trade, returning a trade item.
- Merchant buy and sell, alternate currency, tradeskill combines, bot trades: one transaction each.
- Coin moves (absolute values) and the shared platinum (guarded by an id).
- Listing items for trader or barter, closing a world container, picking up from the ground.
- A new corpse at death: one guarded transaction. Looting an item: receiver first.
- AA refund and reset, task state, buffs, pet info, persistent timers, merc buffs, raids, zone state.
- The character save's currency, bind points and character data: absolute writes.

## Not looked at

The end of `trader.rs`, other bot item commands and bot inventory saves, GM item and point commands other than the
two money ones, the parcels of evolved augments, item paths of the quest API, ground object storage, pet
equipment, mercenaries, the world side of dynamic zones and adventures, guild tribute spending, `ucs`,
`loginserver`, `raid_save_aas`, and the primary keys of the currency, shared bank and corpse item tables.

The upstream C++ was not read again for this inventory.
