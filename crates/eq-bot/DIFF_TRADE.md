# DIFF_TRADE: merchants and tradeskill recipes, C++ against Rust

`tests/diff_trade/` (in the `diff_cpp` test binary) plays scripted sessions of a bot on the vanilla C++ zone (upstream
1d9cb5c, Lua on, Perl off) and then on the Rust zone, in the same scratch copy of the PEQ database, and compares what the
bot receives in **windows** (the machinery of `diff_economy`, see `DIFF_ECONOMY.md`): the packets one action brought, plus
the database rows read when the window closed (`notes`). A window is SAME when every kind of packet agrees in count and,
after the masks, in body. The player trade, bazaar, buyer and parcels are `DIFF_ECONOMY.md`; combines in a kit and in a
forge, auto-combine and the success and skill-up rates are `DIFF_ITEMS.md`; this area is what neither covers.

## How to run

```
EQBOT_TRADE=1 cargo test -p eq-bot --test diff_cpp diff_trade_ -- --nocapture --test-threads 1
```

with the variables of the other `diff_cpp` scenarios (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`). Without
`EQBOT_TRADE=1` the tests return at once; the acceptance workflow runs them in their own step of the differential job
(`scenarios` shard). The output has `WINRESULT` (one per window, both sides), `WINHEX` (the bodies of a DIFF window),
`WINNOTES` (the database rows a window closed with), `WINSUM` and `STEPFAIL` lines. A DIFF window that is not in `KNOWN`
(`diff_trade/mod.rs`, empty) fails the test, so does a step that did not finish.

The scenarios use rows of their own in the scratch database (so the result does not depend on the dump): merchants
(NPC rows of class 41 and 70 next to the start point, `merchantlist` rows with every filter column, two factions the
character has a standing with), recipes with ids 99991001 and up (the stock recipes are deleted so a search lists only
them), a forge next to the start point, stock items picked by id (a cloth cap, a stack of shuriken, a charged cutlass, a
lore item, a bag, a sword the purse cannot pay).

## Scenarios

| kind | test | what it plays | windows | SAME / DIFF |
|---|---|---|---|---|
| `tmerch` | `diff_trade_merchant_window` | open a merchant (the price list), sell (a plain item, a no-drop item, part and the rest of a stack the merchant lists, more than a stack holds, a bag with an item in it, an item worth nothing, an item on the merchant's own list, a charged item, an empty slot, an NPC that is no merchant, a merchant that keeps nothing), another player opens the merchant and the first one opens it again (the sold items on the temp list), buy (one item, 5 of a stack, more than a stack holds, 3 of a plain item, a charged item, more than the purse holds, a lore item the character holds, the slots a level / faction / probability 0 / class / status filter hid, a slot that is not on the list, an NPC that is no merchant, quantity 0, then a sold item, a sold stack in part, a sold charged item), close, a merchant whose faction the character dislikes, one it has doubts about, a buy from the one that refused, a merchant with no list, an NPC that is no merchant, a close with no window | 42 | 42 / 0 |
| `tmerchc` | `diff_trade_merchant_classic_prices` | the same with `Merchant:UseClassicPriceMod` true, a greedy merchant and a charisma of 60 | 42 | 42 / 0 |
| `tmerchm` | `diff_trade_merchant_price_rules` | the same with `Merchant:UsePriceMod` false, `SellCostMod` 1.2 and `BuyCostMod` 0.8 | 42 | 42 / 0 |
| `tmerchx` | `diff_trade_alternate_currency_merchant` | an alternate currency merchant (class 70): the list request, a purchase (an item, one that costs more than the character has, one that is not on the list, one the level hides, a lore item that is held, a stackable one that is worn), what an item would bring, a sale (an item, a stack, one the merchant does not list), reclaiming currency as items (3, more than there is) and back | 14 | 14 / 0 |
| `trecipe` | `diff_trade_recipes_and_world_container` | `OP_RecipesSearch` (every recipe of the forge, by name, by trivial range, a container nobody uses, the kit by type and item, a wrong regular expression, a name nobody has), `OP_RecipesFavorite` (a list with disabled, unlisted, hidden, learned and kit recipes; an empty list), `OP_RecipeDetails` (two components, one taken three times, eleven components, a recipe that is switched off, one that does not exist), clicking the forge, a combine that is certain (`nofail`, trivial 0, the learn message), the search again, a recipe that must be learned and is not, one with `must_learn` 2 (combines unlearned), a learned one, the forge's close, a combine in the kit, a combine that fails and what the recipe gives back | 33 | 33 / 0 |

(Counts are of the last full run, after the fixes below; the first runs are in the table of findings.)

Not played:

- **Skill-up messages**: upstream sends none for a tradeskill (`CheckIncreaseTradeskill` only sets the skill and sends
  `OP_SkillUpdate`, which the windows leave out as noise); the rates are `tsrate` of `DIFF_ITEMS.md`.
- **Trivial-0 recipes are not certain** (upstream rolls `95 > Real(0,99)` for a recipe at or above trivial unless it is
  `nofail`), so the certain combine is a `nofail` recipe. A failing combine is a 5 % roll the other way: the scenario
  tries up to three times, keeps the first failure as the window and only compares what the failure gave back (the
  other rows depend on how many tries each stack needed). It is the last thing the scenario does for that reason.
- A merchant that is busy (hates the customer), closed (`merchant_open` false), refuses a feigning or invisible
  customer, a customer out of range (`USE_NPC_RANGE2` 200), a full inventory (the Rust zone refuses before it takes the
  coin, a deliberate fix of upstream's order, `merchant.rs`), probabilities between 1 and 99, data buckets in the list.
- LDoN and point merchants (`OP_AltCurrencyMerchantRequest` is the shared path and is played), parcel merchants
  (`DIFF_ECONOMY.md`), the mercenary and trader windows.
- Recipe favorites are not stored by the server (the client sends its whole list each time), so there is nothing to compare
  but the answer to the search.
- Auto-combine and combines in a kit or forge at length: `DIFF_ITEMS.md`.

## Masks

In `diff_economy/mod.rs` (the economy's, reused), plus: the merchant's **greeting** (`OP_FormattedMessage` with string id
554: whether it comes and what it says is a draw of the zone's random numbers: `Client::BulkSendMerchantInventory`'s
`handy_chance`) is taken out of both traces by `diff_trade::without_greeting`; item serial numbers (the economy mask).
`OP_SkillUpdate` is in the economy's noise list.

## Divergences found and fixed

Each fix cites the C++ in a comment and has a unit test in `crates/zone`.

| divergence | player-visible effect | fix | test |
|---|---|---|---|
| `BulkSendMerchantInventory` (client_process.cpp:839-1007) skips a row whose `probability` roll fails, one whose `faction_required` is above the character's standing with the merchant's primary faction (0 when the merchant has none or the character sneaks) and one whose data bucket does not hold; the Rust zone listed every row that passed the level, class and status tests | a window showed items the merchant would not sell (a row with probability 0, or a faction row on a merchant with no faction) | `merchant.rs` `bulk_send_merchant_inventory` (~973-1100); the bucket check reads the character's own bucket scope, which is a client's whole `GetScopedBucketKeys` | `the_window_lists_only_the_rows_that_pass_and_the_merchant_greets` |
| the merchant greets (`MERCHANT_GREETING` .. `MERCHANT_HANDY_ITEM4`, `GENERIC_STRINGID_SAY`) after the list, naming a random item of it; the Rust zone said nothing | a merchant that spoke no line | `merchant.rs` end of `bulk_send_merchant_inventory` (~1164), with the same draws of the random numbers as upstream | same |
| a merchant whose list is still empty after the reload sends nothing, temp items included (client_process.cpp:844-850); the Rust zone went on and sent the temp rows | a merchant with only sold-back items showed them | `merchant.rs` start of `bulk_send_merchant_inventory` | none (no scenario merchant has temp rows and no list) |
| the purchase's player event logged the item's charges; upstream logs the quantity bought (client_packet.cpp:14345) | the `merchant_purchase` event body of queryserv | `merchant.rs` `handle_shop_player_buy` | none (a database row of a disabled log) |
| a row whose item is missing from `items` did not advance the merchant slot counter (upstream: the counter is outside `if (item)`) | later temp items took the wrong slot | `merchant.rs` | none (no scenario row has a missing item) |
| `Handle_OP_ShopPlayerBuy` creates the item with `charges = (Stackable \|\| tmpmer_used) ? qty : (MaxCharges >= 1 ? MaxCharges : 0)` (client_packet.cpp:14222); Rust used 1 for a plain item | `inventory.charges` 1 instead of 0 for every bought plain item | `merchant.rs` ~1343 | `a_bought_plain_item_has_no_charges` |
| a buy of a slot that holds no item (hidden by the level, or sold by someone else): `SendMerchantInventory(tmp, slot, true)` sends `OP_ShopDelItem` to every client that has the merchant open, between the message and `OP_ShopEndConfirm` | the other customers' windows kept the slot | `merchant.rs` ~1279 | `buying_a_slot_with_no_item_deletes_it_from_the_open_windows` |
| `CalcClassicPriceMod` computes some branches in double (the literals are doubles) and rounds to float once; Rust did each step in float | the window's `rate` was one float step off for a charisma under 61 (apprehensive) and the greedy curves | `merchant.rs` `calc_classic_price_mod` (~318-368) | `test_calc_classic_price_mod_cases` (rate bits 0x3fb67556) |
| `Handle_OP_AltCurrencySell` deletes the sold stack with `DeleteItemInInventory(slot, charges)`, `client_update` false; Rust sent an `OP_DeleteItem` per charge | ten packets for a stack of ten | `alt_currency.rs` ~657 | `selling_a_stack_does_not_send_a_delete_item_for_every_charge` |
| `AutoPutLootInInventory` tests `worn_slot_material != materialInvalid` with a `uint8` against an `int8` (-1): always true, so an item worn into a slot that shows nothing (the range slot) sends `SendWearChange(255)` once | one more `OP_WearChange` (slot 255, shows nothing) when such an item is looted, bought with a currency or taken from a parcel | `corpse.rs` ~1165 | `an_item_worn_in_a_slot_that_shows_nothing_sends_a_wear_change` |
| `Handle_OP_ShopRequest` closes the window for a feigned customer ("You cannot use a merchant right now.") and for a charmed merchant, and only a merchant class opens one (client_packet.cpp:14610-14660); its `IsInvisible()` has no mob and is always false | a feigned player could shop, and a charmed merchant sold | `merchant.rs` `handle_shop_request` | `a_feigned_customer_and_a_charmed_merchant_get_no_window` |

Checked and equal (no fix needed): the whole of selling (price, the no-drop refusal, the stack arithmetic, a bag sold with its
contents, an item worth nothing, an item the merchant lists is not kept, the temp list slots and what a second customer
sees), buying by slot (every row the window hides is still sold by its slot number, as upstream), the quantity rules (a plain item
bought three times is paid three times and given once; a stack above its size), a charged item, the lore refusal, the
faction refusal and its speech, the faction price modifier of the new formula and the plain multipliers, the alternate
currency list, purchase, selling, reclaim, and the recipe search, favorites and details (including that a switched-off recipe
still answers a details request, and that a recipe with 11 components answers nothing).

## Open

- **The same uint8-against-int8 quirk elsewhere** (found by the review): `Corpse::LootItem` (corpse.cpp:916) compares a `uint8` material with `materialInvalid` the same way, so a corpse's loot into a slot that shows nothing also sends `SendWearChange(255)`; the Rust `corpse_slot_wear_change` (`player_corpse.rs:562`) returns for a material above 8, and `trade.rs:414` mirrors `loot.cpp:766` with `material != 255`. Confirmed by the differential scenario `kill` (`DIFF_RNG.md`); the packet shows nothing, not changed.

- The scenarios do not play: a customer with another charisma than 60 (every branch of both formulas is in the unit tests
  of `merchant.rs`, the scenarios hold two charisma values), a data bucket row, probabilities between 1 and 99.
- **Skill-diff exemption of the recipe search** (`SendTradeskillSearchResults`): upstream hides a recipe more than 50 above
  the skill unless it was *made* (`madecount != 0`), not merely learned; both stacks agree (recipe 6, 7 and 12 of the scenario).
