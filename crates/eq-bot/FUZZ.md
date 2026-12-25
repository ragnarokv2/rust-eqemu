# The differential fuzzer

Finds behaviour differences between the upstream C++ servers (1d9cb5c) and the Rust servers by itself. Code:
`crates/eq-bot/tests/diff_fuzz/` (a module of the `diff_cpp` test binary, kind `fuzz`); CI: `.github/workflows/fuzz.yml`
(nightly, or by hand with a time budget and a base seed). It builds on `diff_cpp.rs` (stacks, bots, masks) and `diff.rs`.

## What it does

1. **Generator** (`episode.rs`): `generate(seed, &Catalog) -> Episode`, a pure function. An episode is a class, a level
   (1 to 60), gear (items the class can use at the level, from `items`), an NPC type within 3 levels (from `npc_types`) and a
   weighted list of actions: melee for N seconds, a spell of the class at the level (usable target types only: not the ones
   that move the character), a self buff, a class skill attack (`OP_CombatAbility`), a pet spell and pet commands, sit /
   stand / meditate, and a zone-in (camp, then enter the world again). `Episode::to_text` / `parse` is the replay format.
2. **Runner** (`mod.rs`): a batch (24 episodes) is one `diff_cpp` scenario run: both stacks boot once, each episode is
   a character of its own (own account, name, NPC copy standing still at its own spot), eight at a time, the same list on
   the C++ and the Rust stack. Every action is a window: the zone packets the bot got while it happened.
3. **Comparison** (`analyze.rs`):
   - *deterministic*: a window whose outcome tokens (opcodes, message ids, kinds of swing) are the same on both stacks is
     compared packet by packet with `diff::compare` and the masks of `diff_cpp` (`masks()`) and `diff_melee` (damage folded);
     the rows the character leaves (book, gems, buffs, inventory, coin, level and experience, pet, pet buffs and pet
     items) and its mates' inventory and coin are compared too. Little is folded: a bystander's id (one no actor list names)
     is paired one C++ id to one Rust id per window; the hits of one caster's spell on several targets are put in the order
     of the targets (each server walks its lists its own way), everything else stays in the order sent; a tick of a
     damage-over-time spell that ticks on one stack only is left out, that packet and no other. An episode that failed at
     an action is compared up to it, without rows and rates;
   - *random outcomes*: per cell (the action and its spell or skill, and the action kind as a whole) the rate of each token,
     the swing outcomes and the mean of the damage are tested between the stacks over the whole run: two-proportion z or
     Welch z, `|z| > 4`, at least 8 samples (30 for a mean) per side, a gap of 10 % (5 % for a mean).
4. **Triage**: clusters by signature `det <action> <op> @<offset>` / `det <action> <op> count` / `det rows <table>` /
   `stat <action> <metric>`; ranked by count; the smallest seed kept. Deterministic clusters are shrunk by re-running
   the episode with actions dropped (halves, then one at a time, three rounds) while the signature persists.
5. **Known differences**: `tests/diff_fuzz/known.tsv`, a pattern (`*` allowed), a TAB, the reason. They are listed in the
   report with their counts, not as findings.
6. **Report**: `report.md`, `report.json` and `episodes.txt` (every episode as replayable text) in `EQBOT_FUZZ_OUT`,
   rewritten after every batch.

## Running it

Needs what `diff_cpp` needs (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`, see `DIFF.md`):

```
EQBOT_FUZZ=1 EQBOT_FUZZ_MINUTES=90 EQBOT_FUZZ_SEED=1 EQBOT_FUZZ_OUT=target/fuzz \
  cargo test -p eq-bot --test diff_cpp diff_fuzz_run -- --nocapture --test-threads 1
```

`EQBOT_FUZZ_BATCH` (24 episodes per batch), `EQBOT_FUZZ_PAR` (8 bots at a time per stack), `EQBOT_FUZZ_SHRINK` (5
clusters shrunk), `EQBOT_FUZZ_DEBUG=1` (every window's tokens in the log). Replay: `EQBOT_FUZZ_REPLAY=<episodes.txt or
a file with one episode>`. The test fails only when no batch could run or no window was compared; differences are the
report's, not a failure.

## Play sessions

`EQBOT_FUZZ_SESSION=<n>` plays one character for `n` or more acts in place of a short episode (150 is about a quarter
of an hour). The setup is the episode of the seed. Every session begins with a walk, a consider, a fight, its loot, a
hand-in and a camp; then come the acts of that episode and of further ones of its class and level
(melee, casts, skills, pet, group, raid, trade, merchant, camp), with a walk, a consider, a loot, a death and the way
back, foraging, fishing, doors, a combine in a tradeskill kit and a walk through a zone line into the second zone and
back through another between them (`act cross`; the two lines of each character are added to `zone_points`, both zones
stay loaded and the second one has no spawns). The NPC comes back after 30 s. A death does not end it: the character
is bound where it starts, and the doors it clicks are those that do not teleport.

The NPC of a session is 5 to 8 levels under the character (an episode's is within 3), so that random deaths are rare.
When only one stack's character died, the other stack has already run and cannot be told, so the windows that follow are
not compared until both are alike again: a `die` act both took, or `act reset`, which every session has after at most 10
acts. A reset is a camp, the character's rows seeded again as at the start (level, experience, hit points, mana,
position, inventory, coin, skills, spells; buffs and pet deleted), a zone-in and the walk to the NPC, on both stacks.
The report gives the share of the windows compared, and a run fails under half.

`act rez` is a death, the Resurrection of a level 70 cleric who stands by, the offer accepted and the corpse looted;
when both stacks ran it, what follows is compared although both characters died. `act talk n` says a few lines to a
stock quest NPC beside the character (0 `Baxok_Curhunter`, 1 `Kimble_Nogflop`, the scripts of `diff_death/quests/`)
and destroys what it summons.

`act mail n` speaks to the chat server world named at the zone-in (`diff_fuzz/mail.rs`): 0 mails the character itself,
reads the mail and marks it read, 1 mails a name nobody has, 2 mails itself and deletes. Both stacks run their chat
server (`ucs`, `rust-ucs`); the replies and the mail rows are compared. Chat channels and buddies are not spoken to.

Every character of every fuzz run carries one task (`global_player.lua` assigns it at a zone-in) whose five activities
count a kill, a combine, loot, fishing and forage; the task rows are compared after the camp. Loot, fishing and forage
are rolls, so their counts are compared only when no roll differed, and kills only when both stacks killed as often.

A rolled window does not hide everything: the items a character started with must be in the same places unless it died,
the experience must match when both sides killed as often, and a buff's duration must match at the moment it lands.
Where drops are rolls, the Rust side still may not end with more of an item than the C++ side and than it started with
plus one for each window that can hand one out. A damage-over-time spell that ticked twice or more on one stack and never
on the other over a target's life is reported however few episodes there are, unless a cast on that target failed or only
one stack killed it.
`EQBOT_FUZZ_PROGRESS=1` prints each act as it begins.

Acceptance runs `diff_fuzz_sessions_run` (`EQBOT_FUZZ=1`): one short session, seeded with the run number
(`EQBOT_FUZZ_SEED`, printed in the first line of the log), without the reducer (`EQBOT_FUZZ_SHRINK=0`: a cut-down
session may take longer than the whole batch). One session takes at most the run's minutes on each stack. It fails when
the batch cannot run, no window was compared or fewer than half were; the differences are in its `report.md`, as are
the sessions that did not finish.

```
EQBOT_FUZZ=1 EQBOT_FUZZ_SESSION=150 EQBOT_FUZZ_MINUTES=120 EQBOT_FUZZ_BATCH=8 EQBOT_FUZZ_SEED=1 \
  EQBOT_FUZZ_OUT=target/sessions cargo test -p eq-bot --test diff_cpp diff_fuzz_run -- --nocapture --test-threads 1
```

The reducer drops halves, quarters and down to sixteenths of a session before single acts, and replays each candidate
on both stacks until no smaller one shows the difference or the time is up.

The acts of one session share its history, so after a roll went differently (a kill on one side only) the later
windows can differ for that reason alone: a difference counts when a cut-down session shows it again.

## Limits (phase 1)

- Groups: a quarter of the episodes have one or two mates (other characters, any class, the episode's level, no gear or spells)
  that walk to the NPC with the leader. `act group` invites and accepts them, `act disband` has the leader send OP_GroupDisband
  (name1 and name2 are itself; its target is still the NPC it fought). The C++ dissolves the whole group when it has two
  members or the leader has no target, and has the leader leave (the others stay) with three or more and a target that is not a
  member (`Handle_OP_GroupDisband`). What a mate sees in a window (a group buff or heal reaching it, its share of the
  experience, the group packets) is kept as `mate_tokens` of the window and judged as rates (`window has mate:<token>`), never
  by bytes and never part of what decides whether the leader's window is compared by bytes. The mates do nothing else.
- Raids and leaders: `act raid` has the leader invite every mate to a raid and each accept (a member of the leader's own group
  cannot be invited: the generator puts it before the group more often than after), `act lead <n>` is one act of a leader:
  1 move the first mate to raid group 2, 2 delegate the main assist to it, 3 raid-mark the NPC, 4 make it the group tank, 5
  group-mark the NPC, 6 group chat, 7 raid chat. No roll makes a group or raid packet, so for the windows of `group`,
  `disband`, `raid`, `lead`, `shop` and `cut` the number of those ops (`SOCIAL_OPS` in `analyze.rs`) is compared even when the
  window's token sets differ (`det <kind> <op> count`; the report shows both stacks' packets in order, a raid's action word
  after the colon: 8 create, 14 leader abilities, 0 add, 1 remove, 30 make leader).
- Merchants: every episode has a merchant (the first class-41 NPC type with a list of 8 to 40 things) 8 units from its NPC and
  the character has some coin (`seed % 7 * 120` platinum). `act shop <n>` opens the window, buys the n-th thing on the list,
  sells what landed in the first bag slot back (and, from n 5, the first worn piece), closes.
- Gear with effects: the catalog adds, up to 20 a slot, worn items with a proc, a click, a focus or a worn effect to the
  plain ones (a third of the candidates), so those effects are in play whenever the episode wears them. `act click <slot>`
  clicks a worn item that has a click effect (OP_ItemVerifyRequest at the NPC, or at the character when the spell can only
  target the caster); the catalog keeps only click effects the character can use (`clicklevel2 <= reqlevel`) and none that
  moves it. Augments are not done yet.
- `zone` is a camp and a zone-in at the saved spot; only `cross` (sessions) goes through zone lines.
- A tenth of the episodes (all with `EQBOT_FUZZ_CUT=1`) end with `cut:<what><how>`: a cast (1), a trade window with a
  carried item in it (2) or a merchant window after a buy (3), cut short by the character's own death (1: the client reports
  a fall, OP_EnvDamage), a camp (2) or Feign Death (3, the classes that have it); then what a client still sends for the
  window (accept the trade, buy again, close). The rows show where the items and the coin ended up, the corpse's among
  them; a death asked for this way is not dice, and a stack on which it does not happen is a difference (`cut death`). No
  loot window: the drops are rolls, so the two stacks never hold the same corpse. A `rows inventory` line with an item on our cursor and no row at all on
  the C++ side, after a trade window a merchant did not acknowledge, is upstream losing a lore item: it summons a second one,
  which lore refuses, then deletes the cursor one (inventory.cpp:2012-2013). Ours keeps it (`swap_item`).
- The NPC has no spells, does not move and does not aggro (it hits back when hit) unless the run is live: `EQBOT_FUZZ_LIVE=1`
  with `EQBOT_FUZZ_MAPS=<EQEmu/maps layout, base/<zone>.map>` lets the NPCs of the episodes move and cast with their own
  spells, speed and abilities, and aggro: they get faction 265 (Heretics) as primary, which every character is seeded to
  scowl at (`aggro.cpp:491-527`; faction 0 is indifferent), and an aggro radius of 25 units, so only their own character,
  which stands 10 units from them, is reached (the NPCs stand 50 apart, the first row 40 from the start point; a still run puts them 150 apart, so that an area spell or song of one episode reaches nobody of the characters next to it). Both zones
  load the map (`copy_maps` asserts that the Rust loader takes it, `assert_cpp_map_loaded` that the C++ log says so; the C++
  zone dies without one when an NPC flees or is blinded). `fuzz.yml` fetches the map of the zone at a pinned commit of
  EQEmu/maps; shard 1 stays still, the other shards and the pushed smoke run are live; the merge keeps the two apart.
  What a live NPC does of its own accord is dice: its casts are `npccast:<spell>` tokens, and the episode's rows are not
  compared when the stacks differ in whether it cast or swung. `episodes.txt` and the report say which mode ran. A character that dies stops there (`died` is a token like any other).
- Dice-driven outcomes (a death, a level-up, a kill, a fizzle, a resist, a cast cut short) are compared as rates, per episode
  (`stat episode window has died`, also per class); when the two stacks differ in one in an episode, the state it leaves
  (gems, buffs, pet and corpse rows) is not compared in that episode, coin only after a death, experience after a death or a
  kill, and inventory also when a spell of the episode uses a reagent or makes an item. A spell that hits (a `spelldmg:` token)
  on one stack only leaves out only `character_buffs` and `character_pet_buffs`. A corpse row counts as a death the
  bot did not see. A death in a window is an OP_Death naming the character; a zone-in on one stack only, with nothing dead, is
  a difference. A death with no OP_ZonePlayerToBind in its window is reported (`stranded`); the zone at the bind point is not
  booted here, so the character does not arrive there. No gem holds a discipline (no mana, an endurance cost or upkeep): no spell book does (they are the `disc` action).
- The experience is seeded with the level (`exp_for_level`, `Client::GetEXPForLevel` without the race and class penalties).
- Skills are set to `5 * level + 5` or the class's cap at the level, whichever is less, and only the skills the class has a cap for (`Client::HasSkill`, client.cpp:3171-3187, wants a cap, so no real character has more). The character walks 200 units away from the NPC before it camps, so a death in the 30 s of the camp is rarer. Item procs and focus effects are whatever the picked items have.
- Both stacks draw random numbers unseeded here: a single window can differ by dice, only rates and the windows that
  took the same branch are judged. A rate needs a few hundred samples of a cell; the first batches of a night mostly
  fill the kind-level cells (`cast:*`, `melee`).

## Shards and merging

`fuzz.yml` runs 3 shards at the same time (a pushed smoke run: 1), seed ranges 20000 apart; each writes `tallies.json` next
to its report. The `merge` job sums them (`EQBOT_FUZZ_MERGE=<folder with the shards' artifacts>`, test `diff_fuzz_merge`)
and tests the rates on the sums into `merged.md` (artifact `fuzz-rates`): a cell with too few samples in one shard may have
enough in three. Clusters of the packet compare are per shard. `EQBOT_FUZZ_SHARDS` (a list, "[1, 2, 3]") names the
shards that ran: a shard of it with no episode in a `tallies.json` is named at the top of `merged.md` and fails the step.

- `act trade <slot>` hands the carried item of that general slot to the first mate, or to the merchant when there is no mate
  (the fuzz NPC would not do: C++ answers a trade request of an engaged NPC with nothing, `Handle_OP_TradeRequest`
  `!tradee->IsEngaged()`, and whether it is engaged is a roll).
- `EQBOT_FUZZ_TIMELINE=<seed>` (with `EQBOT_FUZZ_DEBUG=1` and a replay) prints when each action of that episode began and when
  its group, raid and trade packets came, per stack, to tell a late packet from a different one.
- Items: the worn gear is one item a slot from the class's candidates; what the character carries (general slots 23-30), what is in
  a bag of those (4010 + 10 * (slot - 23) + k) and in its bank (2000 +) comes from `1 in 101` of the items table (the residue
  moves with the base seed, `id % 101 = base / 1000 % 101`) and from bags with 2 to 10 slots. The first zone-in is a window of
  its own (`enter`: the whole inventory is serialized in it) and the saved inventory and coin are compared after the camp.
