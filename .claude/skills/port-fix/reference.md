# Port fix reference

## Test fixtures (crates/zone)

- Server without a database: `crate::itest::server(0, crate::itest::dead_db(), vec![crate::itest::test_zone_row()])`.
- A zone on it: `crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0)`.
- Clients and NPCs: `s.entity.add_client(Client::new(..))`, `s.add_npc(Npc::new(Arc::new(NpcType { .. }), 0, pos, None))`.
- Per area: `world()` / `client()` / `npc()` in `spell_targets.rs`, `world(n)` / `group_of` / `purse` in `titles.rs`, `bard_fixture` in `bard.rs`, `setup` / `hand` in `trade.rs`, `fixture()` in `pets.rs` and `rule_read_tests.rs`, `zone_fixture` in `spell_invis.rs`.
- Spells: `SpellData::from_row(SpellsNew::default(), id)`, then set `formula.*`; register with `s.spells.insert_for_test`.
- Buffs: `s.buffs_mut(id)` with `Buff { row: CharacterBuffs { .. }, caster: 0 }`.
- Worn item effects of a client: `c.vitals.worn_fx = vec![Fx { id, value, ..Default::default() }]`.
- Time: `crate::timer::set_for_test(ms)`. Random: `crate::random::Scripted`.
- Quests: `Quests::start(vec![dir], vec![], "qeynos2", 0, s.spells.valid(), HashMap::new(), (2, 0, "North Qeynos".into()), None)` over a temp dir with `global/global_npc.lua`.

## Files with non-UTF-8 bytes

`doors.rs`, `misc_ops.rs`, `zone.rs`, `buffs.rs`, `task_manager.rs`, `client.rs`, `quest_api.rs` (zone) and `lib.rs` of eq-quest-lua. Edit with Python (`open(p, encoding='utf-8', errors='surrogateescape')`), search with `grep -a`.

## Upstream values looked up before

- Item types (`item_data.h`): 1HSlash 0, 2HSlash 1, 1HPiercing 2, 1HBlunt 3, 2HBlunt 4, Shield 8, Armor 10, Misc 11, Jewelry 29, Martial 45.
- Body types (`bodytypes.h`): Humanoid 1, Undead 3, Giant 4, SummonedUndead 8, RaidGiant 9, Vampire 12, Animal 21, Summoned 24, Plant 25, Dragon 26, Summoned2 27, Summoned3 28, VeliousDragon 30.
- Strings: SPELL_NEED_TAR 214, CANNOT_AFFECT_NPC 251. Chat: Red 13, PetResponse 337.
- Count an enum from its header with `awk` when a value is missing here, and add it.

## Known flaky tests

- `itest_groups::player_groups_invite_accept_chat_split_xp_and_disband` (database): its 30 s wait can run out when the whole suite runs in parallel; passes alone.
- `oracle_tests::movement_manager_matches_the_cpp`: differs in the last float digits in a cloud container, passes on GitHub.

## Pitfalls seen

- An incremental-compilation ICE: `cargo clean -p rust-zone`.
- A database test that cannot log in prints "skipping database test" (hidden by `-q`) and passes: a stale `my.sock` with no `mariadbd`, or MariaDB's anonymous `''@localhost` user shadowing `eq@%`. `db-up.sh` proves the tests' own login before it prints the folder; a database run much faster than about 200 s is a sign of skips.
- `git cherry-pick` of a commit made from `main` onto the branch: conflicts in notes already corrected on the branch keep the branch's side.
