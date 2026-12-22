# DIFF_ITEMS: inventory, tradeskills and doors, C++ against Rust

`tests/diff_items/` (in the `diff_cpp` test binary) runs scripted bots against the vanilla upstream C++ zone (1d9cb5c) and
against the Rust zone and compares what the zone sends and what it writes to the database, **one operation at a time**:
after each operation the bot listens for 0.4 to 3 s and keeps (a) the packets it received from the zone in that window
and (b) the character's `inventory`, `sharedbank`, `character_currency`, `keyring` and `char_recipe_list` rows and the
account's shared platinum. The two stacks' windows for each operation are compared with the masks of `diff_cpp.rs`
(`diff::compare`: per opcode, count and bytes) and the rows as text; a line `ITEMRESULT <kind> "<operation>" SAME|DIFF`
is printed for each, with the packets of a differing window as `ITEMDETAIL` and both stacks' rows as `ITEMROWS`
(`ITEMSTART` is the state before the first operation). The test fails on any difference that is not in `KNOWN`
(`diff_items/mod.rs`, each with its reason). An operation can also say which packet the C++ zone must send
(`Op::expecting`), so a script that does nothing (a door that does not exist, a slot with no bag) fails instead of
comparing two zones that both ignored it.

The scenarios do not compare zone-in or the rest of the run (the other `diff_cpp` scenarios do).

## How to run

```
EQEMU_SERVER_DIR=<server folder> EQBOT_CPP_BIN=<upstream build>/bin EQBOT_CPP_SRC=<upstream source> \
  cargo test -p eq-bot --test diff_cpp cpp_and_rust_agree_on_item_moves -- --nocapture --test-threads 1
```

(the variables, the database and the C++ build are those of the "differential, C++ vs Rust" job, see `DIFF.md`). One test
per scenario (`kind`); each runs the C++ stack, then the Rust stack, on the same scratch database, about 2 minutes:

| kind | test | what it does |
|---|---|---|
| `itgen` | `cpp_and_rust_agree_on_item_moves` | general slots, the cursor, worn slots (right and wrong slot, class restricted, ammo, charm, power source), item swaps, direct moves, empty and invalid slots; stack split, merge, overflow, counts too big, splits onto other items; `OP_DeleteItem` and the client's destroy (move to no slot) |
| `itbag` | `cpp_and_rust_agree_on_bags` | items into and out of bags, bag into bag, big item into a small bag, non arrows into a quiver, a stack into a bag slot, a bag with its contents to another slot and swapped, a bag held on the cursor takes items |
| `itbank` | `cpp_and_rust_agree_on_the_bank` | a banker stands next to the start; bank slots, bank bags with contents, stacks into the bank, class restricted and lore items, the shared bank and its bags |
| `itcoin` | `cpp_and_rust_agree_on_coin` | `OP_MoveCoin` between purse, cursor, bank, shared bank, destroy and the parcel slot; conversions between coin types (remainders), more than there is, negative amounts, bad coin types |
| `augment` | `cpp_and_rust_agree_on_augments` | `OP_AugmentItem`: insert, insert into a full socket, swap, remove with no / the wrong / the right distiller, destroy, a wrong type stone, a solvent as an augment, bad sockets and slots, worn items |
| `tskill` | `cpp_and_rust_agree_on_tradeskill_combines` | recipes of the scenario's own (ids 99990001 and up) in a Fletching Kit and in a world container (a forge next to the start): first time (learn message, `char_recipe_list`), again, no recipe, wrong container, must learn, skill needed, alchemy / tinkering / poison gates, a lore result, a quest recipe, three results, replace container; the forge's click, put, take, combine, close (what is left comes back) |
| `tsauto` | `cpp_and_rust_agree_on_auto_combines` | `OP_RecipeAutoCombine` (the recipe window's combine: the components are taken from the inventory wherever they are): in the kit and in the forge, again, two results, must learn, skill needed, the alchemy gate, a missing component, a lore result, an unknown recipe, the wrong container |
| `tsrate`, `tslow`, `tsup` | `cpp_and_rust_agree_on_tradeskill_rates` | `EQBOT_TSRATE=<n>` combines per stack (default off): the success rate at skill 300 against trivial 400 (51.5 %) and trivial 470 (the 5 % floor), and at skill 60 against trivial 140 with the skill-up rate; two-proportion z-test at p < 0.001 (the DIFF_COMBAT.md method), ingredients from stacks in the bank, the rows after the run compared |
| `doors` | `cpp_and_rust_agree_on_doors` | eleven doors of the scenario's own next to the start: plain (open, close, the close timer), a door that does not exist, key locked (key in the bag, a no key ring door), lockpick locked (skill enough, not enough, the pick timer, key and lockpick), guild, inverted, the always open type, a short close timer, no timer, out of reach |
| `doorsc` | `cpp_and_rust_agree_on_doors_with_the_key_on_the_cursor` | the same with `Doors:RequireKeyOnCursor` true (the classic rule) |
| `objs` | `cpp_and_rust_agree_on_object_pickups` | four ground spawns of the scenario's own: pick up, pick up with the cursor busy (the cursor queue and its next item), a lore duplicate, a missing object, the 20 s respawn |

`EQBOT_ITEMS_LOG=1` turns on the C++ zone's Inventory, Tradeskills, Doors, Error and MySQL Error log categories (the file is
in the scenario's temp folder, `eqbot-cpp-<pid>-<kind>0/logs/zone/`): that is how the first "bag" finding below was
understood (`Invalid slot_id specified`).

## Slot numbers

The C++ numbers the contents of a bag with `invbag::SLOT_COUNT` = **200** slots a bag, not 10: general slot S, index i is
4010 + (S - 23) * 200 + i, the cursor's bag 6010 + i, bank slot 2000 + k 6210 + k * 200 + i, shared bank slot 2500 + k
11010 + k * 200 + i (`common/emu_constants.h`, `patches/rof2_limits.h`). A first version of the scenarios assumed 10 and
so moved items into slots the C++ read as the bag of another slot; both stacks refused them, which looked like
agreement. The operations `Op::expecting` and a look at the rows of each window (`ITEMROWS`) are there to catch that.

## Result

SAME and DIFF are counts of operations (the packets and the rows of both stacks equal after the masks), last full run:

| scenario | operations | SAME | DIFF |
|---|---|---|---|
| itgen | 49 | 49 | 0 |
| itbag | 28 | 26 | 2 (the two bag guards below) |
| itbank | 33 | 33 | 0 |
| itcoin | 20 | 19 | 1 (the parcel guard below) |
| augment | 38 | 38 | 0 |
| tskill | 77 | 77 | 0 |
| tsauto | 15 | 15 | 0 |
| doors | 27 | 27 | 0 |
| doorsc | 27 | 27 | 0 |
| objs | 12 | 10 | 2 (the two ground spawn guards below) |

(the first window of each, `start`, is only the rows before the first operation). The ten scenarios take about 20 minutes
on the CI machine's arm64 stack (a minute and a half to two and a half minutes each: both stacks start from the scratch
database). The statistical ones are off unless `EQBOT_TSRATE` is set.

### Rust bugs found and fixed (each with a test in `crates/zone`)

1. **`OP_MoneyUpdate` after a coin move.** `Client::OPMoveCoin` ends with `SaveCurrency()` (client_process.cpp:1609); the
   client moved the coin itself and is told nothing. The Rust zone sent `OP_MoneyUpdate` after every move (the same
   finding as the merchant purchase of `DIFF.md`). Test: `trade::tests::coin_dropped_from_the_cursor_reaches_the_npc` (the move
   of coin to the cursor asserts there is no `OP_MoneyUpdate`). Fixed in `trade.rs` `handle_move_coin`.
2. **`OP_DeleteItem` told the client.** `Handle_OP_DeleteItem` ends with `DeleteItemInInventory(from_slot, 1)`
   (client_packet.cpp:5725), `client_update` defaults to false; the Rust zone sent the client an `OP_DeleteItem` back.
   Fixed in `inventory.rs` `handle_delete_item`. Test: `item_use::tests::drinking_alcohol_adds_intoxication_up_to_200`
   (asserts the client gets no `OP_DeleteItem`).
3. **`Mob::SendWearChange` keeps a cache of the looks a client was sent** (mob_appearance.cpp:399-438: a hash of the
   material, the elite material, the hero's forge model, the race and the colour; a client that was last sent the same
   look of the slot is not sent it again). The Rust zone had the field (`Client::last_seen_wearchange`, cleared every
   10 minutes) and never used it, so every equip move sent a wear change, also onto the ammo slot (SlotConvert2 gives the
   head). Fixed in `appearance_ops.rs` `send_wear_change`. Test: `appearance_ops::tests::the_look_of_a_slot_is_sent_once`
   (two fixtures got a race: the key holds it, and no real mob has race 0).
4. **Augmenting.** `Handle_OP_AugmentItem` (a) answers a slot it does not allow (the bank) with the message **and** the
   cursor item and the item of that slot again, as `ItemPacketCharInventory` 0x69 (client_packet.cpp:3170-3174); (b)
   compares a `uint8` material (255 for a slot that shows nothing) with the `int8` `materialInvalid` (-1), which is always
   unequal, so an augment in a general slot sends `SendWearChange(255)` once (the look cache) (client_packet.cpp:3348).
   Both are in `augments.rs`; `wear_change_packet` takes slot 255 (it shows nothing). Test:
   `augments::tests::an_augment_refuses_the_bank_with_the_cursor_again_and_wears_slot_255`.
5. **`Object::Close` (closing a world container).** The `OP_ClearObject` is `sizeof(ClearObject_Struct)` = 8 bytes (the Rust
   `world_containers.rs` sent 4) and the items left in the container go back with `MoveItemToInventory(inst, true)`:
   `UpdateClient` makes the client get an `OP_ItemPacket` (`ItemPacketTrade`) for every slot that took something or a
   stack that grew (object.cpp:437-460, inventory.cpp:3246). The Rust `move_item_to_inventory` had no such flag and never
   told the client (the bandolier, its other caller, passes false as upstream). Fixed in `bandolier.rs` /
   `world_containers.rs`. Test: `world_containers_tests::items_go_in_and_out_and_close_returns_what_is_left`.

(The learn-recipe message that the Rust zone seemed to leave out of every first combine was the harness: the Rust copy of
`char_recipe_list` was taken after the C++ run had filled it. `char_recipe_list` and `keyring` are now empty copies.)

### Known differences, left in place (`KNOWN` in `diff_items/mod.rs`; each is a guard that stays even where the C++ lacks it)

- **A bag moved into one of its own slots** (itbag "a bag into its own slot", "the cursor bag into the cursor bag's slot").
  The C++ `InventoryProfile::SwapItem` puts the bag inside itself; the bag and everything in it are then gone from the
  database (the scenario saw `inventory` rows vanish). `InventoryProfile::swap_item` refuses ("fixed: a container and one
  of its own slots would alias one item").
- **Coin into the parcel window with none open** (itcoin "coin: into the trade window (no trader: a parcel)"). The C++
  takes the coin from the purse into `m_parcel_platinum`, which nothing saves; the Rust zone moves it only while a parcel
  window is open (`parcels.rs` `parcel_move_coin`).
- **A stale click on a ground spawn already picked up** (objs). The C++ ground spawn entity stays until its respawn timer
  runs; a second click gets the item again (the click is `HandleClick` on the same `Object`, `m_inst` is not deleted for
  a ground spawn): an item duplication. The Rust zone refuses it while the respawn timer runs (`doors.rs`).
- **A lore duplicate picked up with the cursor busy** (objs). The C++ pushes the item on the cursor queue and then
  `DeleteItemInInventory(slotCursor, 1)`, which deletes a charge of the item **in front** (the player's own item), and the
  duplicate stays; the Rust zone drops the duplicate and keeps the player's item. The case with an empty cursor (the
  usual one) is the same on both.

### Not compared

- **Nodrop items into the shared bank or a trade window** (`SwapItem` "No Drop Hacks": the C++ deletes the item and
  `WorldKick()`s the client; a bot that is kicked cannot go on). Kicks of bank moves without a banker likewise.
- **A teleport door inside the zone** (`HandleClick` -> `MovePC` of the same zone): the C++ sends the client through
  `OP_RequestClientZoneChange` and a full zone-in; that is the zoning scenario's.
- **Skill-up packets** (`OP_SkillUpdate`) of the combines are random and left out of the windows; `tsup` counts them.
- Alcohol (`OP_DeleteItem` of a drink), trade window item moves, `OP_MoveMultipleItems`, bandolier and potion belt moves.

### Rates

`EQBOT_TSRATE=<combines> [EQBOT_TSKINDS=tsrate,tslow,tsup] cargo test -p eq-bot --test diff_cpp cpp_and_rust_agree_on_tradeskill_rates -- --nocapture --test-threads 1`
(`TSRATE` lines: the table below, and each stack's wins and skill-ups per 100 combines). Each stack does its combines in
a row against the scenario's recipe (ingredients no stock recipe uses, so only the scenario's recipe can match), the bot
splits one charge of each component into a Fletching Kit, combines, destroys the result and starts again (about 0.15 s a
combine). Last runs, 2026-12-14:

| scenario | recipe and skill | combines | C++ | Rust | p |
|---|---|---|---|---|---|
| tsrate | trivial 400, skill 300 (no skill-up is possible): 51.5 % | 800 | 419 won (52.4 %) | 416 won (52.0 %) | 0.88 |
| tslow | trivial 470, skill 300: the 5 % floor | 1200 | 53 won (4.4 %) | 67 won (5.6 %) | 0.19 |
| tslow | the same | 800 | 44 won (5.5 %) | 27 won (3.4 %) | 0.039 (one run in three of this size had Rust low; the two together are 97 and 94 of 2000) |
| tsup | trivial 140, skill 60: the chance rises with each skill-up | 800 | 394 won, 80 skill-ups | 368 won, 74 skill-ups | 0.19 wins, 0.61 skill-ups |

The test fails below p = 0.001 on a row. What a row can resolve (the difference of two rates that the test finds 4 times
in 5): about 10 points for a rate near 50 % at 800 combines, 3.7 points at 5 % and 1200, 6 points for a skill-up rate near 10 %.
Nothing smaller is excluded. The recipe's chance and a skill-up's two stages are code ported line by line (`tradeskills.rs`
`success_chance`, `roll_skillup`), unit tested; this only says that the two zones roll alike.

What a combine consumes is compared exactly: the rows after the run (the stacks left in the bank) are equal.

### Open (from the parity review of the branch; not scenario failures)

- The wear change cache is kept by the receiver, keyed by the sender's entity id (`Client::last_seen_wearchange`); the C++ keeps
  it in the sending mob. An id the pool hands out again inherits the old mob's entries until the 10 minute clear (rare, mild).
- Only the player path of `send_wear_change` uses the cache. NPC and bot sends (`quest_mob_more.rs`, `bot/commands/dye.rs`) and
  `send_illusion_wear_changes` (C++: `SendWearChange(slot, client)`, cached) send directly and repeat what the C++ drops.
- The key holds only the low byte of `color * 17` (upstream's, mob_appearance.cpp:408-411): a dye that changes only red or
  green of a slot already seen is not sent again. A race 0 mob (key 0) is never sent. Both are upstream's behaviour.
- `handle_augment_item` skips the second item packet of a refused slot whose number does not fit an `i16` (the C++ truncates);
  no test covers the packet of an occupied refused slot (the bank item). `move_item_to_inventory(update_client = true)` is
  tested for a free slot and a grown stack, not for a bag slot or the cursor push.
- `close_object_of_body` saves the emptied container before the items reach the inventory (an old "fixed vs C++" deviation,
  REVIEW.md wants the receiver's write first); `move_item_to_inventory` returns early for a client that is gone.

## Method notes

- Seeds are rows written between character creation and zone-in (`seed_sql`): `inventory`, `sharedbank`, coin, skills.
  The scenarios use stock PEQ items by id (a Cloth Cap 1001, Shade Silk 2790 ..., a Backpack 17005, a Quiver 17008, arrows
  8005, Minor Stone of Power 32940 and its distiller 47005, Lockpicks 13010) and rows of their own where the dump has none:
  the recipes (their components are stackables no stock recipe uses: a stock recipe with the same components matched first
  in the first version of the rate scenarios, and the rates were those of that recipe), the doors (a copy of a stock door with the columns that matter set) and the ground spawns.
- The harness's "Rust copy" of the database gets `tradeskill_recipe`, `tradeskill_recipe_entries`, `char_recipe_list`
  and `keyring` (the last two empty).
- Doors need a copy of a stock door to be loaded by both zones (the `name` is a model name); the copy is rebuilt from the
  defaults for each door, an earlier door's guild or invert state leaked into the next ones at first.

## Tradeskills, read against the C++ (2026-12-22)

Fixed, each with a test in `crates/zone`: an open container was not closed on leaving, zoning or dying (its items
were deleted by the next opening); a worn modifier did not count for a recipe's needed skill and the search;
enabling or disabling a recipe waited for a zone restart.

Left open (read, not run):

- `tradeskills.made` (the made count held in memory) is never dropped: a character who combines in another zone and
  comes back to this zone process gets the old count plus one written.
- Saving, for the branches that change it: the close also saves the emptied world container (the C++ leaves the
  rows), there is no `Object::Save()` after a put, and `object_contents`, `char_recipe_list` and inventory writes are
  queued where the C++ writes at once. A queued write is dropped while the character is locked in the writer, and an
  inventory write while the inventory was never loaded.
