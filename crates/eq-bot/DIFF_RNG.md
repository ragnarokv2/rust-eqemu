# Seeded random numbers in the differential harness

Both stacks draw from the same sequence, so what a roll decides (spawn picks and chances, NPC levels, loot, hit and
damage rolls, critical hits, avoidance, resists, fizzles, skill-ups) is compared byte for byte instead of masked.

## How

- **C++**: `diff/eqbot-rng-seed.patch` (applied with the UDP port patch by `diff/build-linux.sh`; the ccache key hashes
  `diff/eqbot-*.patch`). `EQBOT_RNG_SEED=<n>` seeds every `EQ::Random` with `mt19937::seed(n)`; unset it is
  `std::random_device` as before. `EQBOT_RNG_TRACE` prints every draw to stderr (`RNG <generator> i|r <low> <high> <result>`),
  `EQBOT_RNG_CALLERS=1` adds the callers (resolve with `addr2line -i -f -e zone <offset>`).
- **Rust**: `crates/zone/src/random.rs` is `std::mt19937` plus libstdc++'s `uniform_int_distribution` (Lemire, one
  32 bit draw, also for a range of one) and `uniform_real_distribution<double>` (`generate_canonical`: two draws). The unit
  test replays numbers printed by g++ 13, including a 200000 round hash. Seeded by `EQBOT_RNG_SEED`, or by
  `random::set_seed` (the harness); unset it takes the OS's entropy, so a production zone is unchanged.
  `EQBOT_RNG_TRACE=<file>` writes the draws, `EQBOT_RNG_CALLERS=1` the callers.
- **Harness** (`diff_cpp.rs`): `RNG_SEED` 20261215 for a scenario that compares packets (`agree_class`); the statistics
  scenarios (`diff_world`, `combatstats`, ...) stay unseeded (a seeded C++ zone makes every reboot of a zone draw the same
  numbers). A scenario is tried with up to 3 seeds (2 for the activated AAs; `EQBOT_RNG_ONCE=1`: one): a stack's frame
  is 32 ms with its own phase, so two events less than a frame apart (a swing and an NPC's autocast timer) can swap
  and move every later draw by one. A real difference shows with every seed; a seed that agreed after others differed is
  printed (`agreed with seed ...`). Both Rust and C++ copies now hold the loot tables, `global_loot`, `npc_spells*` and
  (for `basic`) all of `spells_new`: the C++ zone rolls every NPC's loot at spawn.
- **Finding the first difference**: `EQBOT_RNG_ONCE=1 EQBOT_RNG_TRACE=/tmp/x.trace EQBOT_RNG_CALLERS=1 cargo test -p eq-bot
  --test diff_cpp <scenario> -- --nocapture`, then `scripts/rngdiff.py /tmp/x.trace /tmp/x.trace.cpp` (first draw that
  differs, with both callers) and `scripts/rngseq.py` (both sequences side by side). The harness copies the C++ zone's
  log to `<trace>.cpp` (`.cpp2`: the second zone).

## Result (local runs, x86-64 Linux, PEQ dump of the day)

| area | masks removed | runs |
|---|---|---|
| spawn picks, chance, NPC level, ground spawn position | `rng_pick` / `only_cpp` / `only_rust` of the spawn report, the player entity id in the profile (17421), the ground spawn position blanking | `basic`: 159 spawns same, 0 pick, 0 only one side (before: 145 / 14 / 1); the first 558 draws (zone boot) identical |
| melee hit, damage, crits, avoidance | `OP_Damage` folding, the dice messages dropped from the traces, the NPC's "cannot avoid" ability (51: it dodges, parries, blocks, ripostes now) | 26 `m_*` scenarios plus the new `m_rounds` (40 swings, the engaged-timer draws turned off with min = max rules): 91 `OP_Damage` of 27 scenarios identical, 0 unexplained; every scenario agreed with the first seed except `m_double_attack` on a run before the frame-order fix |
| spell resists, fizzles, skill-ups | `OP_InterruptCast` message mask, `character_skills[*].value` exception, the pet's name and skill byte masks, the retry-on-fizzle loops | `c_nuke_dot` (never / always / 150 resist), `c_buff_fade`, `c_buff_zoning`, `c_pet`, `spells`: first seed; `skillup` (30 uses, 10x chance): first seed |
| loot | the dummy's guaranteed single item: now coin 50-5000 (two sided avgcoin), a 12 item pool rolled twice at 70 %, a droplimit 2 / mindrop 1 pick | `kill`: loot window, `OP_MoneyOnCorpse`, `OP_LootItem` equal; 1193 of 1194 draws identical |

Masks left (each with its reason): `OP_ExpUpdate` of a kill and `OP_WearChange` of loot-equipped NPCs are not RNG (open below);
spawns of the second zone of `c_buff_zoning` (12 only the C++ has) follow the world clock (`min_time` / `max_time` of spawn
entries); the one draw the C++ makes when a client goes linkdead (`Client::AI_Start` calls `CastToNPC()->GetNPCAggro()` on
a client, undefined behaviour) is not ported, so a trace ends there; `KNOWN_DB_DIFFS` `cur_hp` / `exp` stay for `basic`
(its bot walks across a zone of wandering NPCs: the interleaving of their draws is wall-clock timing).

## Rust differences found by the draws

| where | C++ followed | what differed |
|---|---|---|
| `ai.rs` `ai_event_engaged`, `npc_spells.rs` `process_npc_spells` | `Mob::AI_Event_Engaged` (mob_ai.cpp:1758), `AI_EngagedCastCheck` / `AI_PursueCastCheck` / `AI_IdleCastCheck` | an NPC without a spell list has `AIautocastspell_timer` too: after its first fight it fires every 0.5-1 s (and every 6-60 s idle) and re-arms with `RandomTimer`. The Rust zone had no timer: every fight and every idle NPC drew fewer numbers. Also `recast` drew `Int(min, max)` where `RandomTimer` draws nothing for `min >= max` or a zero bound |
| `npc_spells.rs` `npc_ai_cast` | `NPC::AICastSpell` (mob_ai.cpp:128) | the `Int(0, 4) * 500` delay is the last term of an `&&` chain (range, mana); Rust drew it for spells out of reach too |
| `death.rs` `npc_death` | `NPC::Death` -> `WipeHateList` (attack.cpp:2969) -> `AI_Event_NoLongerEngaged` | an engaged NPC's death makes two draws (walking timer, last fighting delay); Rust made none |
| `spells.rs` `spell_components` | `CastedSpellFinished` (spells.cpp:1583) | `zone->random.Roll(reg_focus)` is drawn for every non-instant cast; Rust skipped it without a reagent focus. Seen as a skill-up the Rust cast got and the C++ did not (`character_skills`) |
| `pets.rs` `handle_pet_commands` | `Client::Handle_OP_PetCommands` (client_packet.cpp:11705) | only PET_FEIGN draws; Rust drew `Int(0, 99)` for every command |
| `corpse.rs` `handle_loot_request` | `Corpse::MakeLootRequestPackets` (corpse.cpp:1298) | `AddMoneyToPP(c, s, g, p)` has `update_client = false`: looting coin sent an extra `OP_MoneyUpdate` (player visible: a duplicate money packet) |
| `npc_spells.rs` `npc_close_beneficial` | `NPC::AICheckCloseBeneficialSpells` (npc.cpp:3400) | the close mob list holds the caster, which so gets a second try on itself; once narrowed to heals (`NPC:BuffFriends` false) the list stays so |
| `zone_npcs.rs` `add_npc_as` | `Mob::AI_Init` | every new mob takes no buff for 400 ms, not only an NPC with a spell list from its first spell pass |
| `npc.rs` `equipment_color` | `Mob::GetEquipmentColor` (mob_appearance.cpp:255) | an NPC without a tint wears its items' colours (spawn and `OP_WearChange`) |
| `lib.rs` frame order | `EntityList::MobProcess` walks `mob_list`, newest mob first | the NPC spell / autocast pass ran before the clients; it now follows them |

## Open

- **NPC order** (`basic`): the C++ `EntityList::MobProcess` walks `mob_list`, an `unordered_map` that yields roughly the newest
  mob first; the Rust NPC spell pass goes by ascending entity id, so two NPCs due in the same frame draw in another order. And an
  NPC's first idle cast check compares `time_cancast + Int(0,4) * 500` with the milliseconds since the zone process started, which
  is later in the C++ (it boots slower). Neither changes what a player sees; not ported. With both taken out by hand (order
  reversed, the Rust clock started 10 s early) the draws agree up to 727 (before the fixes below: 558), where a swing and an
  autocast timer of the same frame swap.
- `OP_ExpUpdate` after a kill (C++ `0xfffffbae`, Rust 0 in the melee scenarios; not a watched op): the C++ casts a negative float
  to `uint32` for experience below the level's floor, which x86 wraps and arm64 (the server's platform) makes 0, as Rust does.
- A looted item in no visible slot: the C++ corpse sends `OP_WearChange` of slot 255 (`Corpse::RemoveItem`, a `uint8` against
  `materialInvalid` -1), Rust sends none (`kill`: 19 packets to 18). It shows nothing; not ported.
- NPC melee against the player is not compared (the dummies still have special ability 39).
- `Client::AI_Start` on linkdead: one C++ draw from undefined behaviour, deliberately not ported.
- Not run here: the AA, death, casting, quest, world, economy, stats and items scenarios (their masks were not touched
  beyond the shared ones) and the arm64 CI jobs.
