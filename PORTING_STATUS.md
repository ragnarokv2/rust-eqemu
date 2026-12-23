# Porting status: EQEmu to Rust

What is ported, what is not, and the limits of what is. Updated as each piece lands.
The crates here are vanilla upstream EQEmu 1d9cb5c ports with no fork behaviour; a fork keeps its own
behaviour in its own crates behind hooks (see "Extension model for forks" in the README).

Live-tested with a real RoF2 client: loginserver, world, ucs, queryserv, eqlaunch and shared_memory
(2026-11-29), and the zone: core, NPCs, inventory and character delete (2026-11-29), then combat, loot,
merchant selling, the AA window, GM commands, a Lua quest hail, zoning, and camp and relog persistence
(2026-11-30). Those runs found failures (merchant buying, spell scribing, `#castspell`, guild promotion and
instance details), which are fixed. A boot sweep starts every zone of the test database (490 of 490).
On 2026-12-03 live tests 7 to 14 added trades (also cancelling), duels, charm, healer NPCs, the key ring, auras, bind and gate arrivals, the no-floor arrival, mail, tasks, a raid, an instance, NPC emotes, the hunger decay, the tribute window, a world forge opening, a non-GM death with the corpse in the zone, blocked spells and the LDoN recruiter window.
Everything else marked "not live-tested" below was tested with fake clients (eq-bot) and C++ oracles only.
Ported from upstream 1d9cb5c (EQEmu main, 2026-11-17). The C++ spec is that commit; the oracles and the
live tests compare against a C++ build of it.

Landed since the first status refresh (each has its own section below): spell effects (criticals, procs,
damage shields, runes, focus effects), NPC spellcasting and pet spell casting, the pet kinds and pet AAs,
the third combat slice (feign death, disarm, mend, evade, lay on hands), AA activation and the leadership
AAs, raids, PvP and duels, traps, the key ring, evolving items, player to player trades, barter, the player
skills, the spell and look client opcodes, augments and alternate currency, titles and surnames, tribute
and guild tribute, shared tasks (world and zone, with their dynamic zones), the bazaar trader mode and
search, parcels (with the bazaar money hardening), LDoN chests, rescue adventures and adventures (zone and
world), GM commands (spawn, waypoint, NPC editing, `#set`, `#show`, `#find`), the GM client opcodes and
petitions, cross-zone and world-wide packets, fishing, foraging, mounts, global loot and guildmaster
training. The Lua bindings grew to about 99% of the calls of a large server quest set (weighted by use).

Landed 2026-12-02 evening to 2026-12-03 morning (the gap audit of 2026-12-03 measures what is still missing): hunger and thirst, controllable boats, the caster requirement checks, the rest of the spell effect and focus
waves (revive and corpse spells, Call of the Hero, Eye of Zomm, pushes, kill and death procs, trigger requirements, focus timers, client fear, resists,
divine save, AA bonuses), auras and traps, find path and pet rename, the cheat manager, item discovery, the server event scheduler, player event logs
(zone and world), Discord webhooks (UCS), the world telnet console, zone sharding, the NPC scale manager, the augmentation sealer, the
remaining GM commands (all but `#gearup`, the model download of `#door`/`#object`), the client opcodes (every upstream one except the eight mercenary opcodes), the zone
scripts, and hundreds more Lua names (Mob, Client, Corpse, Inventory, Zone, StatBonuses, EntityList). Live-test fixes: trade cancel, bind arrival
packets, parcel and evolve integrity. Soak: 50 bots for 30 minutes with no panic, no disconnect and no conservation violation.

Landed 2026-12-03 morning to evening (the afternoon audit, `gap_audit_20261203b.md`, measures what is still missing): world tradeskill containers (forge, oven, kiln, loom: contents load and save, click, combine), blocked spells and the zone cast restrictions, NPC emotes, the AA and spell bonus consumers (pet critical, AC, avoidance and shield, headshot, assassinate, frontal and triple backstab, double ranged attack, double riposte, bash and kick stun resists, sanctuary, tradeskill AAs, run speed, item caps), a real bug fix (a shield in the secondary slot added nothing to AC), hunger and thirst, controllable boats, `Client::SendMobPositions` (the no-floor zone-in now keeps the client where the row put it, live 12), the last GM sub commands (`#door`, `#object` without the model download, `#set zone`, `#goto` and `#summon` across zones, `#reload` types and the rest), most of the Lua actions (Mob, Client, Group, Raid, ItemInst write-back, the Database class, zone timers, packets, the NPC AI effect lists) and the events they raise, the world CLI, LSPX, the profanity filter, drunk garbling, raid notes, automatic database updates, the client message filters, zone state saving (spawn timers and NPC state survive a zone restart), the replacement ledger (`docs/ledger`), and eight developer tools (`eq-devtools`). Fixes from live tests 13 and 14: a dead player's corpse no longer vanishes from the zone when its owner leaves (a stale client id removed it), and `#castspell` takes a corpse target. Soak: 50 bots for 30 minutes with 100% zone-ins, no panic, no conservation violation and no parcel left behind (`soak_20261203c.md`).

Packet-level coverage of the systems no real client has driven (WP-R15, `crates/eq-bot/tests/coverage.rs` group 6, each against a real database with scratch tables): door clicks (an open door, a door locked with an item the character holds and one it does not, the key ring, a teleport door to another zone), a death with items and coin on the corpse, a resurrection offered by a GM's spell and answered with OP_RezzAnswer, and the loot back from the resurrected corpse (the corpse row marked resurrected), tribute master donations (item and platinum, points saved, a tier chosen and switched on, the tribute item summoned), a PvP-server kill (ServerType 1, PvPreward 1: the killer's one item, the second refused), and a zone that goes to sleep and keeps its state (zone state saving: the killed NPC is still dead for the next player). Parcels, the bazaar and barter, shared tasks, expeditions, the LDoN request and a duel already had scenarios. Found by them: a corpse could not be targeted with OP_TargetMouse (upstream's `GetMob` finds corpses; fixed, `itest_player_corpse`). Kept from upstream and seen by the scenarios: a same-zone rez marks `is_rezzed` through the rez answer only; an NPC corpse older than its decay time is not restored from the zone state; a door of opentype 5 sends no close (the client closes it). Not covered yet: a flagged player's spell killing another player (the zone applies the spell's damage to a PvP-flagged player, cut to 67% as upstream, and the scratch nuke does 1 point a cast, which regeneration outpaces; a real nuke row copied into the scenario never began casting, so the scenario needs another spell row; ignored test `group6_pvp_spell_kill_and_the_one_item_loot_rule`), a vanilla C++ comparison of these scenarios (`diff_cpp`), and the two-bot LDoN adventure database rows.

Landed 2026-12-03 evening to 2026-12-04 (the night audit, `gap_audit_20261204.md`, measures what is still missing; main `f2855e30`): the spell effect work is complete by the ledger (WP-13, WP-16: 462 effect ids present, 0 missing; the class and AA consumers, the effect dispatch audit, movement speed buffs that add up, worn item effects that follow every equipment change, the last rare effects), rule-backed features (WP-14 and 52: area spell target caps, NPC hit point regeneration, berserk frenzy, AFK and idle, sneak pull, mounts at zone-in, experience messages, spell damage formulas, lifetap heals, the blind bonus, the worn focus rules, the door line of sight cheat check, spell cast checks, charm stats, buff level restrictions, spell scroll and tome clicks, spell projectiles, dynamic zone rules, quest hot reload as upstream, NPC item bonuses, bard song skill-ups, 87 more rules read; the ledger lists 106 unread, down from 193), `RecordStats` (`character_stats_record`), the Lua names of W4g to W4i (4,186 of 4,577 in-scope names bound, 391 missing, none of them called by the server's quests), `tests:zone-state`, the eq-bot coverage group 6 (WP-R15: doors, death and rez, tribute, PvP loot and zone state at packet level), `combat-sim` and `import-13th-floor` in `eq-devtools`, and the soak and live-test fixes (trade cancel, bind arrival packets, parcel and evolve integrity, the corpse and the no-floor arrival). Not live-tested since: everything of this paragraph (fake-client, unit and database tests only).

**Contents**

- [Not ported yet](#not-ported-yet)
- [Ported: limits and differences](#ported-limits-and-differences)
  - [loginserver (`crates/loginserver`)](#loginserver-cratesloginserver---live-tested-2026-11-29-rof2-login-to-world)
  - [ucs (`crates/ucs`)](#ucs-cratesucs---live-tested-2026-11-29-chat-login-channel-join-and-message-and-2026-12-03-mail-compose-send-live-arrival-read)
  - [queryserv (`crates/queryserv`)](#queryserv-cratesqueryserv---live-tested-2026-11-29-gm-command-zoning-speech-rows)
  - [eqlaunch (`crates/tools`)](#eqlaunch-cratestools---live-tested-2026-11-29-started-the-5-dynamic-zones)
  - [shared_memory (`crates/tools`)](#shared_memory-cratestools---upstream-1d9cb5c-items-and-spells-byte-identical-to-upstreams-shared_memoryexe-2026-11-29)
  - [database layer (`crates/eq-db-repos`, generator `crates/eqdb-gen`)](#database-layer-crateseq-db-repos-generator-crateseqdb-gen)
  - [RoF2 packet layer (`crates/eq-rof2`)](#rof2-packet-layer-crateseq-rof2---live-tested-every-real-client-session-above-runs-through-it)
  - [world (`crates/world`, `rust-world`)](#world-cratesworld-rust-world---live-tested-2026-11-29-rof2-login-character-select-enter-world-into-a-c-zone-with-rust-loginserver-eqlaunch-queryserv-ucs-and-5-c-zones-character-creation-live-tested-too-a-rof2-client-created-a-human-warrior-and-entered-west-freeport-character-delete-live-tested-2026-11-29-scripted-real-client-run-1414-checks-created-a-throwaway-human-warrior-deleted-it-through-the-client-confirmation-dialog-gone-from-character-select-pre-existing-characters-preserved-db-soft-delete-renamed-to-name-deleted-time-with-deleted_at-set)
  - [zone core (`crates/zone`, `rust-zone`)](#zone-core-crateszone-rust-zone---live-tested-2026-11-29-and-2026-11-30)
  - [zone items and inventory (`crates/zone`)](#zone-items-and-inventory-crateszone---live-tested-2026-11-29-with-npcs)
  - [zone NPCs and spawning (`crates/zone`: spawn2.rs, spawngroup.rs, npc_types.rs, npc.rs, movement.rs, zone_npcs.rs)](#zone-npcs-and-spawning-crateszone-spawn2rs-spawngrouprs-npc_typesrs-npcrs-movementrs-zone_npcsrs---live-tested-2026-11-29)
  - [Zone combat, first slice (`crates/zone`)](#zone-combat-first-slice-crateszone)
  - [Zone combat, second slice (`crates/zone`, `special_attacks.rs`)](#zone-combat-second-slice-crateszone-special_attacksrs)
  - [Zone spells, first slice (`crates/zone`)](#zone-spells-first-slice-crateszone)
  - [NPC emotes (`crates/zone`: `npc_emotes.rs`)](#npc-emotes-crateszone-npc_emotesrs---upstream-1d9cb5c-unit-tested-live-tested-2026-12-03-aggro-and-death-lines-of-crusader-zixo)
  - [AA and spell bonus consumers (WP-2; `crates/zone`: `bonus_consumers.rs`, `quest_spawn2.rs`, and the files named below)](#aa-and-spell-bonus-consumers-wp-2-crateszone-bonus_consumersrs-quest_spawn2rs-and-the-files-named-below---unit-tested-not-live-tested)
  - [NPC loot and corpses (`crates/zone`: `loot.rs`, `corpse.rs`)](#npc-loot-and-corpses-crateszone-lootrs-corpsers---ported-2026-11-30)
  - [zone NPC merchants (`crates/zone/src/merchant.rs`)](#zone-npc-merchants-crateszonesrcmerchantrs---integration-tested-with-fake-client-selling-live-tested-2026-11-30-buying-failed-live-and-was-fixed-see-live-test-fixes-round-2)
  - [Zone alternate advancement (`crates/zone`: aa.rs; tests aa_tests.rs, itest_aa.rs)](#zone-alternate-advancement-crateszone-aars-tests-aa_testsrs-itest_aars---fake-client-tested-the-aa-window-live-tested-2026-11-30-activation-not-live-tested)
  - [Zone task system (`crates/zone`: tasks.rs, task_manager.rs; crates/eq-quest-lua; tests itest_tasks.rs)](#zone-task-system-crateszone-tasksrs-task_managerrs-crateseq-quest-lua-tests-itest_tasksrs---fake-client-tested-one-task-assigned-and-handed-in-live-2026-12-03-live-13-the-rest-not-live-tested)
  - [zone geometry (`crates/eq-map`)](#zone-geometry-crateseq-map---library-used-by-rust-zones-npc-movement-oracle-tested-2026-11-29)
  - [Lua quests in the zone (`crates/zone/src/quest.rs`)](#lua-quests-in-the-zone-crateszonesrcquestrs---integration-tested-with-a-fake-client-one-hail-live-tested-2026-11-30)
  - [Lua quest engine, first slice (`crates/eq-quest-lua`)](#lua-quest-engine-first-slice-crateseq-quest-lua---upstream-1d9cb5c-unit-tested-against-a-fake-zone-wired-into-crateszone-below-the-second-slice-below-added-most-of-the-events-and-api)
  - [One process for world and zones (`crates/server`, `rust-server`)](#one-process-for-world-and-zones-cratesserver-rust-server---a-rust-only-improvement-not-in-upstream-host-tested-not-live-tested)
  - [Hot reload (`crates/zone/src/hot_reload.rs`, `quest.rs`, `crates/eq-quest-lua`)](#hot-reload-crateszonesrchot_reloadrs-questrs-crateseq-quest-lua---a-rust-only-improvement-not-in-upstream)
  - [Servertalk and database fuzz (`crates/world/src/fuzz.rs`, `crates/zone/src/fuzz.rs`, both with `fuzz/db_fuzz.rs`)](#servertalk-and-database-fuzz-cratesworldsrcfuzzrs-crateszonesrcfuzzrs-both-with-fuzzdb_fuzzrs---test-only)
  - [Tools: eq-bot (`crates/eq-bot`)](#tools-eq-bot-crateseq-bot---test-tooling-not-a-port-of-an-upstream-program)
  - [zone tradeskills (`crates/zone`: tradeskills.rs)](#zone-tradeskills-crateszone-tradeskillsrs---upstream-1d9cb5c-integration-tested-with-a-fake-client-not-live-tested)
  - [zone vitals (`crates/zone`: bonuses.rs, vitals.rs, innates.rs)](#zone-vitals-crateszone-bonusesrs-vitalsrs-innatesrs---upstream-1d9cb5c-not-live-tested)
  - [zone player groups (`crates/zone`: groups.rs)](#zone-player-groups-crateszone-groupsrs---upstream-1d9cb5c-integration-tested)
  - [zone small opcodes (`crates/zone/src/ops_ad.rs`)](#zone-small-opcodes-crateszonesrcops_adrs---upstream-1d9cb5c-unit-tested)
  - [zone guild bank (`crates/zone/src/guild_bank.rs`)](#zone-guild-bank-crateszonesrcguild_bankrs---upstream-1d9cb5c-unit--and-integration-tested-scratch-guild_bank-table-not-live-tested)
  - [zone guild extras (`crates/zone/src/guild_ops.rs`)](#zone-guild-extras-crateszonesrcguild_opsrs---upstream-1d9cb5c-unit--and-integration-tested)
  - [zone guilds (`crates/zone`: guilds.rs, `crates/world`: guilds.rs)](#zone-guilds-crateszone-guildsrs-cratesworld-guildsrs---upstream-1d9cb5c-integration-tested)
  - [Player death, corpses, consent, drag, resurrection (`crates/zone`: `player_corpse.rs`, `respawn.rs`, `death.rs`, `corpse.rs`)](#player-death-corpses-consent-drag-resurrection-crateszone-player_corpsers-respawnrs-deathrs-corpsers---upstream-1d9cb5c-fake-client-and-unit-tested-not-live-tested)
  - [zone doors, world objects and ground spawns (`crates/zone/src/doors.rs`)](#zone-doors-world-objects-and-ground-spawns-crateszonesrcdoorsrs---upstream-1d9cb5c-not-live-tested)
  - [zone opcodes a real client sends while playing (`crates/zone/src/live_opcodes.rs`, `upstream_opcodes.rs`)](#zone-opcodes-a-real-client-sends-while-playing-crateszonesrclive_opcodesrs-upstream_opcodesrs---upstream-1d9cb5c-unit-tested-not-live-tested)
  - [Client opcodes, wave 2 (`crates/zone`: ops_w3.rs, aggro_meter.rs)](#client-opcodes-wave-2-crateszone-ops_w3rs-aggro_meterrs---upstream-1d9cb5c-unit-tested)
  - [World dynamic zone process (`crates/world`: dz_process.rs, dz.rs; `crates/zone`: dz.rs)](#world-dynamic-zone-process-cratesworld-dz_processrs-dzrs-crateszone-dzrs---upstream-1d9cb5c-unit-tested-database-tested)
  - [zone mounts (`crates/zone/src/horse.rs`)](#zone-mounts-crateszonesrchorsers---upstream-1d9cb5c-unit-tested-not-live-tested)
  - [zone fishing and foraging (`crates/zone/src/fishing.rs`)](#zone-fishing-and-foraging-crateszonesrcfishingrs---upstream-1d9cb5c-unit-tested-not-live-tested)
  - [zone global loot (`crates/zone/src/loot.rs`)](#zone-global-loot-crateszonesrclootrs---upstream-1d9cb5c-unit-tested)
  - [zone guildmaster training (`crates/zone/src/gm_training.rs`)](#zone-guildmaster-training-crateszonesrcgm_trainingrs---upstream-1d9cb5c-unit-tested-not-live-tested)
  - [zone item use (`crates/zone/src/item_use.rs`)](#zone-item-use-crateszonesrcitem_users---upstream-1d9cb5c-unit-tested-not-live-tested)
  - [zone GM commands (`crates/zone`: gmcmd.rs, gmcmd_cmds.rs, gmcmd_table.rs)](#zone-gm-commands-crateszone-gmcmdrs-gmcmd_cmdsrs-gmcmd_tablers---upstream-1d9cb5c-integration-tested-with-eq-bot)
  - [Zone GM client opcodes (`gm_opcodes.rs`)](#zone-gm-client-opcodes-gm_opcodesrs)
  - [Zone petitions (`petitions.rs`)](#zone-petitions-petitionsrs)
  - [Lua quest API, second slice (`crates/eq-quest-lua`: api.rs, `crates/zone`: quest_api.rs, trade.rs)](#lua-quest-api-second-slice-crateseq-quest-lua-apirs-crateszone-quest_apirs-traders---upstream-1d9cb5c-unit--and-integration-tested-with-original-scripts)
  - [zone player to player trades (`crates/zone`: trade_pc.rs, trade.rs)](#zone-player-to-player-trades-crateszone-trade_pcrs-traders---upstream-1d9cb5c-unit-tested-fake-client-tested-itest_trade-eq-bot-two-bot-scenario-in-full_flow-not-live-tested-with-a-real-client)
  - [Lua spell scripts (`crates/eq-quest-lua`: lib.rs, api.rs, bindings.rs; `crates/zone`: quest.rs, spell_effects.rs, buffs.rs)](#lua-spell-scripts-crateseq-quest-lua-librs-apirs-bindingsrs-crateszone-questrs-spell_effectsrs-buffsrs---upstream-1d9cb5c-unit-tested-not-live-tested)
  - [Lua item scripts and scaling items (`crates/eq-quest-lua`: lib.rs, api.rs; `crates/zone`: item_scripts.rs, item_instance.rs)](#lua-item-scripts-and-scaling-items-crateseq-quest-lua-librs-apirs-crateszone-item_scriptsrs-item_instancers---upstream-1d9cb5c-unit-tested-not-live-tested)
  - [Lua quest events, second audit (`crates/eq-quest-lua`: lib.rs; `crates/zone`: corpse.rs, fishing.rs, tradeskills.rs, doors.rs, spells.rs, spell_effects.rs, zoning.rs, player_skills.rs, death.rs, zone_npcs.rs)](#lua-quest-events-second-audit-crateseq-quest-lua-librs-crateszone-corpsers-fishingrs-tradeskillsrs-doorsrs-spellsrs-spell_effectsrs-zoningrs-player_skillsrs-deathrs-zone_npcsrs---upstream-1d9cb5c-unit-tested)
  - [Lua constant tables, `DoAnim`, `create_ground_object` (`crates/eq-quest-lua`: constants.rs, api.rs; `crates/zone`: quest_api.rs)](#lua-constant-tables-doanim-create_ground_object-crateseq-quest-lua-constantsrs-apirs-crateszone-quest_apirs)
  - [zone pets (`crates/zone`: pets.rs; tests pets.rs unit tests, itest_pets.rs)](#zone-pets-crateszone-petsrs-tests-petsrs-unit-tests-itest_petsrs---upstream-1d9cb5c-fake-client-tested-not-live-tested)
  - [Zone spells, slice 2: NPC spellcasting (`crates/zone`: npc_spells.rs)](#zone-spells-slice-2-npc-spellcasting-crateszone-npc_spellsrs---upstream-1d9cb5c-unit-tested)
  - [Zone spells, slice 2b: target selection (`crates/zone`: spell_targets.rs)](#zone-spells-slice-2b-target-selection-crateszone-spell_targetsrs---upstream-1d9cb5c-unit-tested)
  - [Zone spells, slice 2c: bard songs (`crates/zone`: bard.rs)](#zone-spells-slice-2c-bard-songs-crateszone-bardrs---upstream-1d9cb5c-unit-tested)
  - [Zone spells, slice 2d: runes, damage shields, item focus effects (`crates/zone`: spell_mods.rs)](#zone-spells-slice-2d-runes-damage-shields-item-focus-effects-crateszone-spell_modsrs---upstream-1d9cb5c-unit-tested)
  - [Zone spell focus effects, wave 2 (`crates/zone`: spell_mods.rs, spell_crit.rs, spells.rs)](#zone-spell-focus-effects-wave-2-crateszone-spell_modsrs-spell_critrs-spellsrs---upstream-1d9cb5c-unit-tested)
  - [Zone spells, slice 3: spell effects (`crates/zone`: spell_mods.rs, procs.rs, spell_crit.rs)](#zone-spells-slice-3-spell-effects-crateszone-spell_modsrs-procsrs-spell_critrs---upstream-1d9cb5c-unit-tested)
  - [Zone spell effects, wave 2 (`crates/zone`: spell_bonuses.rs, spell_triggers.rs, spell_cures.rs, spell_dispel.rs, spell_illusion.rs, spell_summon_item.rs, spell_hate.rs)](#zone-spell-effects-wave-2-crateszone-spell_bonusesrs-spell_triggersrs-spell_curesrs-spell_dispelrs-spell_illusionrs-spell_summon_itemrs-spell_haters---upstream-1d9cb5c-unit-tested)
  - [Zone spell effects, non-focus remainder (`crates/zone`: spell_rest.rs, spell_invis.rs, spell_bonuses.rs)](#zone-spell-effects-non-focus-remainder-crateszone-spell_restrs-spell_invisrs-spell_bonusesrs---upstream-1d9cb5c-unit-tested)
  - [Bind and teleport spell effects (`bind_effects.rs`)](#bind-and-teleport-spell-effects-bind_effectsrs)
  - [Zone tribute and guild tribute (`crates/zone`: tribute.rs, guild_tribute.rs; world side in `crates/world/src/guilds.rs`)](#zone-tribute-and-guild-tribute-crateszone-tributers-guild_tributers-world-side-in-cratesworldsrcguildsrs---upstream-1d9cb5c-unit-tested)
  - [Zone and world shared tasks (`crates/world`: shared_tasks.rs; `crates/zone`: shared_tasks.rs, tasks.rs, task_manager.rs)](#zone-and-world-shared-tasks-cratesworld-shared_tasksrs-crateszone-shared_tasksrs-tasksrs-task_managerrs---upstream-1d9cb5c-unit-tested-and-tested-with-two-bots-through-the-whole-stack)
  - [Zone spell and look client opcodes (`crates/zone`: spell_client_ops.rs, bandolier.rs, appearance_ops.rs)](#zone-spell-and-look-client-opcodes-crateszone-spell_client_opsrs-bandolierrs-appearance_opsrs---upstream-1d9cb5c-unit-tested)
  - [Zone combat, third slice (`crates/zone`: feign.rs, disarm.rs, mend.rs, special_attacks.rs, spells.rs, procs.rs)](#zone-combat-third-slice-crateszone-feignrs-disarmrs-mendrs-special_attacksrs-spellsrs-procsrs---upstream-1d9cb5c-unit-tested)
  - [Zone NPC AI, slice 2 (`crates/zone`: ai.rs, aggro.rs, faction.rs; tests in those files and itest_npc_ai.rs)](#zone-npc-ai-slice-2-crateszone-airs-aggrors-factionrs-tests-in-those-files-and-itest_npc_airs---upstream-1d9cb5c-unit--and-fake-client-tested-not-live-tested)
  - [Live-test fixes, round 2 (2026-11-30)](#live-test-fixes-round-2-2026-11-30)
  - [Zone spell book, live-test fixes (`crates/zone`: spell_book.rs, npc_stats.rs)](#zone-spell-book-live-test-fixes-crateszone-spell_bookrs-npc_statsrs---upstream-1d9cb5c-unit-tested)
  - [Zone extended targets (`crates/zone`: xtargets.rs)](#zone-extended-targets-crateszone-xtargetsrs---upstream-1d9cb5c-unit-tested)
  - [Zone group roles and marks (`crates/zone`: group_roles.rs)](#zone-group-roles-and-marks-crateszone-group_rolesrs---upstream-1d9cb5c-unit-tested)
  - [Zone leadership AAs (`crates/zone`: leadership.rs, leadership_tests.rs)](#zone-leadership-aas-crateszone-leadershiprs-leadership_testsrs---upstream-1d9cb5c-unit-tested-db-tested-eq-bot-scenario)
  - [Zone raids (`crates/zone`: raids.rs)](#zone-raids-crateszone-raidsrs---upstream-1d9cb5c-unit-tested-eq-bot-multi-bot-scenario-live-tested-2026-12-03-form-raid-chat-disband)
  - [Zone loop: write-behind saves (`crates/zone/src/writer.rs`)](#zone-loop-write-behind-saves-crateszonesrcwriterrs---not-a-port-a-performance-change)
  - [Quest events: the entities a script reads, on demand (`crates/zone/src/quest.rs`, `quest_api.rs`; `eq-quest-lua` host.rs / api.rs)](#quest-events-the-entities-a-script-reads-on-demand-crateszonesrcquestrs-quest_apirs-eq-quest-lua-hostrs--apirs---not-a-port-a-performance-change)
  - [Zone loop: small futures for the passes that usually do nothing (`crates/zone/src`: spells.rs, bard.rs, npc_spells.rs, spell_effects.rs, combat.rs)](#zone-loop-small-futures-for-the-passes-that-usually-do-nothing-crateszonesrc-spellsrs-bardrs-npc_spellsrs-spell_effectsrs-combatrs---not-a-port-a-performance-change)
  - [Combat pass: the food and drink of a client, found without a walk over every bag slot (`crates/zone/src`: inventory_profile.rs, bonuses.rs)](#combat-pass-the-food-and-drink-of-a-client-found-without-a-walk-over-every-bag-slot-crateszonesrc-inventory_profilers-bonusesrs---not-a-port-a-performance-change)
  - [Combat pass: the formulas' `Mob` only where it is read (`crates/zone/src`: combat.rs, special_attacks.rs, spell_mods.rs, procs.rs)](#combat-pass-the-formulas-mob-only-where-it-is-read-crateszonesrc-combatrs-special_attacksrs-spell_modsrs-procsrs---not-a-port-a-performance-change)
  - [Combat pass: one special ability without the two tables (`crates/zone/src`: combat_data.rs, combat.rs, special_attacks.rs, npc.rs, ldon.rs, spell_effects.rs)](#combat-pass-one-special-ability-without-the-two-tables-crateszonesrc-combat_datars-combatrs-special_attacksrs-npcrs-ldonrs-spell_effectsrs---not-a-port-a-performance-change)
  - [Combat pass: the skill cap table has its own hasher (`crates/zone/src`: combat_data.rs, tradeskills.rs)](#combat-pass-the-skill-cap-table-has-its-own-hasher-crateszonesrc-combat_datars-tradeskillsrs---not-a-port-a-performance-change)
  - [Zone instances and dynamic zones (`crates/zone`: instances.rs, instance_zone.rs, dz_db.rs, dz.rs, quest_instances.rs; `eq-quest-lua`: instance_api.rs, expedition_api.rs)](#zone-instances-and-dynamic-zones-crateszone-instancesrs-instance_zoners-dz_dbrs-dzrs-quest_instancesrs-eq-quest-lua-instance_apirs-expedition_apirs---upstream-1d9cb5c)
  - [Zone economy and items misc (`crates/zone`: titles.rs, items_small.rs, alt_currency.rs, augments.rs)](#zone-economy-and-items-misc-crateszone-titlesrs-items_smallrs-alt_currencyrs-augmentsrs---upstream-1d9cb5c-unit-tested-gap-audit-wp-8)
  - [Traps (`crates/zone`: traps.rs)](#traps-crateszone-trapsrs---upstream-1d9cb5c-zonetrapcpp-unit-tested)
  - [LDoN and adventures (`crates/zone`: ldon.rs, adventure.rs; `crates/world`: adventure.rs)](#ldon-and-adventures-crateszone-ldonrs-adventurers-cratesworld-adventurers---upstream-1d9cb5c-unit-tested-gap-audit-wp-10)
  - [Client opcodes of the second audit's first packages (`crates/zone`: env_emote.rs, ops_b.rs, lfg.rs)](#client-opcodes-of-the-second-audits-first-packages-crateszone-env_emoters-ops_brs-lfgrs---upstream-1d9cb5c-unit-tested)
  - [Barter / buyer mode (`crates/zone`: barter.rs; world routing already in `zones.rs`)](#barter--buyer-mode-crateszone-barterrs-world-routing-already-in-zonesrs---upstream-1d9cb5c-unit-tested)
  - [Zone bazaar trader mode (`trader.rs`)](#zone-bazaar-trader-mode-traderrs)
  - [Zone bazaar search (`bazaar.rs`)](#zone-bazaar-search-bazaarrs)
  - [Gap audit C (zone/ops-c)](#gap-audit-c-zoneops-c---upstream-1d9cb5c-unit-tested)
  - [/who in the zone (zone/who)](#who-in-the-zone-zonewho---upstream-1d9cb5c-unit-tested)
  - [Hostile-input fuzz (tests/fuzz)](#hostile-input-fuzz-testsfuzz)
  - [Zone review fixes (fix/review-1)](#zone-review-fixes-fixreview-1)
  - [shared crates](#shared-crates)
  - [eq-formulas (`crates/eq-formulas`)](#eq-formulas-crateseq-formulas---zone-game-formulas-oracle-tested-used-by-the-zone-through-hooksformulas)
  - [Zone entity removal: systems that must hook into `clear_combat_target`](#zone-entity-removal-systems-that-must-hook-into-clear_combat_target)
  - [Zone player skills, group 1 (`player_skills.rs`)](#zone-player-skills-group-1-player_skillsrs)
  - [Zone player skills, group 2 (`player_skills.rs`)](#zone-player-skills-group-2-player_skillsrs)
  - [Zone parcels (`parcels.rs`)](#zone-parcels-parcelsrs)
  - [Zone opcodes, gap audit B packages WP-E, WP-F, WP-G (`ops_skills.rs`, `ops_items.rs`, `ops_misc.rs`)](#zone-opcodes-gap-audit-b-packages-wp-e-wp-f-wp-g-ops_skillsrs-ops_itemsrs-ops_miscrs---upstream-1d9cb5c-unit-tested)
  - [PvP (`pvp.rs`, `special_attacks.rs`, `corpse.rs`, `death.rs`, `spell_effects.rs`)](#pvp-pvprs-special_attacksrs-corpsers-deathrs-spell_effectsrs)
  - [Lua gaps seen on a server running an older build](#lua-gaps-seen-on-a-server-running-an-older-build)
  - [Player event logs, Discord, telnet console, zone sharding (W5, 2026-12-03)](#player-event-logs-discord-telnet-console-zone-sharding-w5-2026-12-03)
  - [Zone auras, find path and pet rename (`aura.rs`, `find_person.rs`, `pet_rename.rs`)](#zone-auras-find-path-and-pet-rename-aurars-find_personrs-pet_renamers---upstream-1d9cb5c-unit-tested-one-db-itest)
  - [Server event scheduler (`eq-db-repos` scheduler.rs, `crates/world/src/scheduler.rs`, `crates/zone/src/scheduler.rs`)](#server-event-scheduler-eq-db-repos-schedulerrs-cratesworldsrcschedulerrs-crateszonesrcschedulerrs---upstream-1d9cb5c-unit-tested)
  - [World CLI, content routing, LSPX, profanity, garbling, raid notes (WP-10, upstream 1d9cb5c)](#world-cli-content-routing-lspx-profanity-garbling-raid-notes-wp-10-upstream-1d9cb5c)
  - [World, UCS, queryserv and loginserver leftovers (WP-10c, upstream 1d9cb5c)](#world-ucs-queryserv-and-loginserver-leftovers-wp-10c-upstream-1d9cb5c)
  - [Client message filters (`crates/zone/src/filtered_msgs.rs`, `Client::FilteredMessage*`, `Mob::CommonDamage`, `Mob::HealDamage`)](#client-message-filters-crateszonesrcfiltered_msgsrs-clientfilteredmessage-mobcommondamage-mobhealdamage)
  - [Class and AA effect consumers, WP-13 (`feat/effect-consumers`)](#class-and-aa-effect-consumers-wp-13-feateffect-consumers)
  - [Spell effect completeness, final pass (WP-16, `feat/effects-final`)](#spell-effect-completeness-final-pass-wp-16-feateffects-final)
  - [Rules read by name (WP-14, 2026-12-03)](#rules-read-by-name-wp-14-2026-12-03)
  - [Lua names bound by W4g to W4i (2026-12-03 evening to 2026-12-04)](#lua-names-bound-by-w4g-to-w4i-2026-12-03-evening-to-2026-12-04)
  - [Engine pieces behind the leftovers (WP-LE2)](#engine-pieces-behind-the-leftovers-wp-le2)
- [Beyond the C++](#beyond-the-c)
- [Open items](#open-items)
- [Known test flakes](#known-test-flakes)
- [Upstream C++ bugs found while porting (not reported upstream)](#upstream-c-bugs-found-while-porting-not-reported-upstream)

## Not ported yet

| Component | C++ size | State |
|---|---|---|
| world (the rest) | see the world section | Ported: the hub, loginserver link and RoF2 character select. Not ported: the parts listed under world below. |
| zone (the game) | 350k lines | Most of it is ported (`crates/zone`, see the zone sections below): boot, zone-in, movement, camp, zoning, chat; items and inventory; NPCs, spawning, respawn, movement and AI (aggro, factions, fear and flee, NPC spell casting); melee, special attacks and the player skills; client and NPC spells, spell effects (focus, procs, criticals, damage shields, runes), buffs and bard songs; pets (summoned, charmed, swarm, suspended, pet AAs); NPC loot, global loot and corpses; player death, corpses and resurrection; HP, mana, endurance and levels; NPC merchants, fishing, foraging, mounts; alternate advancement (purchase, activation, leadership AAs); groups, raids and XTargets; guilds, the guild bank and tribute; the bazaar, barter, parcels and LFG/LFP; doors, objects, ground spawns, traps and the key ring; tradeskills; evolving items; tasks and shared tasks; instances, dynamic zones and expeditions; LDoN adventures; PvP and duels; GM commands, GM opcodes and petitions; the NPC give window and player to player trades; a Lua quest engine and API. |
| Not ported in the zone | - | Bots and mercenaries (the eight mercenary opcodes), the Perl quest engine, and the runtime GitHub SQL downloads of `#gearup`, `#door` and `#object` (left out on purpose; `#gearup` itself is ported in `gmcmd_gearup.rs`). Every in-scope server inventory in the replacement ledger (`docs/ledger/README.md`: client opcodes, server opcodes, GM commands, quest events, Lua API, spell effect ids, server rules, upstream functions, database tables and database updates) is at 0 missing. Zone global buffs and `SendBulkStatsUpdate` do not exist in upstream 1d9cb5c. |
| Perl quest engine | 30k lines + 4,106 quest files | Not ported, and not planned: there is no good Rust embedding. Quests are Lua only; Perl quests need converting to Lua. |
| Lua quest engine | 41k lines + 3,997 quest files | `crates/eq-quest-lua` (mlua with vendored LuaJIT) wired into `crates/zone` (`crates/zone/src/quest.rs`, `quest_api.rs`): script discovery and load order, player, NPC, zone, item, spell and encounter scripts, timers, proximities, and every in-scope upstream Lua API name (`docs/ledger/lua-api.tsv`: 0 missing; the bot/mercenary query helpers in `bot_api.rs` return the same empty/null results upstream gives with bots and mercenaries disabled). Every quest event upstream raises is raised (`docs/ledger/quest-events.tsv`: 0 missing; the excluded entries are bot events plus `EVENT_ITEM_TICK` and `EVENT_PET_COMMAND`, which upstream never raises). Live-tested with one hail. |
| Other client versions (Titanium, SoF, SoD, UF, RoF, Larion patches) | rest of the 68k | Not planned: RoF2 only. The loginserver still accepts Titanium and Larion logins. |
| Database tables | 250 upstream headers | All generated (`crates/eq-db-repos`) except `launcher`, which has no integer key (the C++ skips it too; `crates/world/src/db.rs` handles `launcher`, 0 missing in `docs/ledger/db-tables.tsv`). |
| Hand-written repository extensions | 71 files, 235 methods (inventory estimate) | 71 files / 201 upstream methods ported (all 71 candidate headers complete), excluding Rust SQL builders. |
| EQEmu log system (`logsys_categories`, file logs, log reload) | - | Ported as `crates/eq-log` (categories, levels per console/file/gmsay/discord from `logsys_categories`, `logs/<process>_<pid>.log` files, console formatting, reload via `ServerOP_ReloadRequest` Logs). Wired into login, world, zone, ucs, queryserv, eqlaunch, shared_memory, eq-stream. The gmsay output (zone and world, `log_relay.rs`) and the Discord log sink (zone and world) are registered now, see "World, UCS, queryserv and loginserver leftovers (WP-10c)"; the player event webhooks are in UCS, see "Player event logs, Discord, telnet console, zone sharding". Not ported: `eq-map`/`eq-quest-lua` library prints (follow-up), console lines carry no timestamp (as upstream), `func` is the Rust module path, timestamps are UTC off Windows, eqlaunch is silent by default (upstream Detail level). |
| Discord webhooks + player event formatter | 1,374 lines | Ported in UCS (`crates/ucs/src/discord.rs`): the embed of 30 event types, the webhook message queue, delivery through the system `curl` (no TLS library); the TRADE embed is ported too. See "Player event logs, Discord, telnet console, zone sharding". |
| `utils/` and `client_files/` (scripts, combat sim, client file import/export) | 28k lines | Most in-scope tools are ported in `crates/eq-devtools` (`eq-devtools`), `crates/eqdb-gen`, and `crates/eq-quest-lua/quest-examples/SpawnManipulation.lua`; remaining in-scope tools are tracked in `docs/ledger/dev-tools.tsv` (see `docs/replacement-plan.md` S5). |
| Spire / web admin integration | - | Not checked (zone websocket API, zone sidecar HTTP mode, world telnet `api` and world CLI are ported; see `docs/replacement-plan.md`). |
| Linux / macOS | - | Linux: built and tested by CI (`.github/workflows/ci.yml` runs fmt, clippy, `cargo test --workspace` and `eq-ledger check` on Ubuntu 24.04 arm64; `.github/workflows/acceptance.yml` runs sharded bot scenarios, database tests, C++/Rust differential tests (`diff_cpp`) and C++/Rust load comparison (`compare_cpp`) on Ubuntu 24.04 arm64; the `Dockerfile` builds the programs; eqlaunch and shared_memory have Unix paths). Developed on Windows x64, except `rust-server` (below), which was developed and run on Linux; never run against a live client on Linux. On the container `rust-server` was developed in, one zone test, `oracle_tests::movement_manager_matches_the_cpp`, fails by the last digits of one float (it passes on the CI runner, and fails there with and without `rust-server`'s changes), so float results can differ between Linux machines. macOS: not built or tested. |

## Ported: limits and differences

### loginserver (`crates/loginserver`) - live tested 2026-11-29 (RoF2 login to world)
Ported from upstream EQEmu 1d9cb5c. Its upstream changes since 23.8.1 need nothing here: DES
through OpenSSL EVP gives the same bytes, legacy UsertoWorldResp already uses "local", and
`show_player_count` is already honoured (the SetShowPlayerCount fix, #4971).
- LSPX (external loginserver, with the environment variable `LSPX` set, address `eqemu_loginserver_address`, default
  `login.eqemulator.net:5999`): ported (`lspx.rs`). A login of an unknown `eqemu` account is created with the id the external
  loginserver gives, a wrong password of a known one is checked there (and the new hash stored), and
  `/v1/account/credentials/validate/external` answers "Credentials valid!" with the account id. The exchange (UDP login as a client,
  1500 ms deadline) is the one the health check already used. Tested against a fake external loginserver; not against the real one.
- The command handler CLI and the default opcode files are ported, see "World, UCS, queryserv and loginserver leftovers (WP-10c)".
  Legacy servertalk worlds do not exist in upstream 1d9cb5c.
- Token login: fails like the C++ (the C++ never implemented it).
- Kept C++ bug: after an old password hash is upgraded, the account is saved again with the old hash.
- Fixed vs C++: the healthcheck works (the C++ one never connects); malformed packets are dropped
  instead of read past the end; an auto-create insert that fails (a concurrent login for the same
  new name won it) only succeeds if this password verifies against the row in the database, so a
  login never writes its hash over another request's account (the C++ runs logins synchronously).
- Login packet password: raw bytes as the C++ (offset after the username's bytes, hashed as sent).
  Difference left: a non-ASCII username byte is looked up in MySQL as its UTF-8 form (the C++ sends
  the raw byte).
- Not live-tested: Titanium login, account auto-creation, password-hash upgrade, web API.
- Least certain: nothing left after the RoF2 live test; Titanium/Larion byte layouts unverified.
- **Live bug (2026-11-29), world link:** after an hour or two the C++ world's end of the 5998 link
  was gone (netstat: only the loginserver's half, still ESTABLISHED), world.exe did not reconnect, and
  the loginserver kept the world listed and sent each play request (sequence 5..35) into the link with
  no answer; the client showed "unknown error". Logs had no timestamps.
  - Compared with the C++: world and loginserver send no keepalive on this link (no ServerOP_KeepAlive,
    no SO_KEEPALIVE); the C++ removes a world only when its TCPConnection disconnects (EOF, read error
    or a failed uv_write); a play request for a world that is not listed is only logged ("invalid id"),
    and the client gets no reply. The Rust already removed a world on EOF and read errors, but a failed
    write only stopped the writer task: the world stayed listed and later sends were dropped silently.
    The world's first frames could also reach the event loop before its `TcpOpen` (and be dropped).
  - Fixed: a write error now ends the connection and removes the world like the C++; dropping a world
    closes its socket through the writer (no task abort); `TcpOpen` is queued before reading starts; the
    removal log says why (closed by world, read/write error, duplicate, bad handshake); every log line
    has a `[YYYY-MM-DD HH:MM:SS]` local-time stamp (UTC off Windows); each forwarded play request logs
    how long ago that world last sent LSStatus (a C++ world sends it every 15 s). Tests: a fake world
    that registers, then closes (FIN) or resets (linger 0), is removed and a following play request
    sends nothing; a world the loginserver drops sees its socket close. The old build also handled
    the FIN and reset cases, so the tests pin the C++ behavior but do not reproduce the live state.
  - Still unexplained: why world.exe lost its end without reconnecting. An ESTABLISHED half on loopback
    means no FIN or RST ever arrived, and 30 play requests got no RST, so a TCP endpoint was still
    accepting the data. A dead world socket would have reset the link and removed the world (old build
    included). The C++ loginserver would have shown the same silence here. The new status-age log line
    tells next time whether world was still sending (link alive, world not answering) or had gone quiet.

### ucs (`crates/ucs`) - live tested 2026-11-29 (chat login, channel join and message) and 2026-12-03 (mail: compose, send, live arrival, read)
- Discord (`ServerOP_PlayerEvent`, `ServerOP_DiscordWebhookMessage`): see "Player event logs, Discord, telnet console, zone sharding";
  "reload logs" reloads eq-log.
- Kept C++ bugs: `setmessagestatus` does not check mail ownership (any client can mark or delete any
  mail id); a password on a temporary channel saves it to `chatchannels`; mail notifications need the
  exact name capitalisation.
- Fixed vs C++: values are bound as SQL parameters; overlong inputs are truncated or ignored; at most
  4096 client UDP datagrams wait for the main loop (more are dropped and counted), so a flood while it
  awaits MySQL cannot exhaust memory.
- Config: `files.mail_opcodes` is empty locally, so it reads `assets/opcodes/mail_opcodes.conf`.
- Not live-tested: item-link conversion for older clients; packet loss; non-ASCII text.

### queryserv (`crates/queryserv`) - live tested 2026-11-29 (GM command, zoning, speech rows)
- Old-protocol world detection and a database ping timer are not in upstream 1d9cb5c (its `queryserv.cpp` and
  `worldserver.cpp` have neither): nothing to port. Discord webhooks: see the W5 section.
- Kept C++ quirk: a trade/loot event that omits empty augment slots stops parsing there (detail rows
  mostly zero after the first missing field).
- Fixed vs C++: LFGuild name/comment escaped (C++ is injectable); expired LFGuild entries are removed
  (C++ only removes them when the DELETE fails); frames over 16 MiB drop the connection.
- Not live-tested: ETL detail rows (loot, trade, merchant, hand-in), LFGuild replies in zone,
  non-ASCII text (mysql_async is utf8mb4).

### eqlaunch (`crates/tools`) - live tested 2026-11-29 (started the 5 dynamic zones)
- Fixed vs C++: no call into a deleted zone object when a process dies; 16 MB frame cap; the zone log
  is opened with normal buffering.
- Not live-tested: restarting a crashed zone, stop/restart from world.

### shared_memory (`crates/tools`) - upstream 1d9cb5c, items and spells byte-identical to upstream's `shared_memory.exe` (2026-11-29)
- Library `eqemu_tools::shared_memory` plus a 4-line `shared_memory` bin. `SharedLayout` is the extension
  point for a fork: `Item`/`Spell` layout types, `fill_item`/`fill_spell` (the `fill_item!`/`fill_spell!`
  macros assign by field name), `item_after_fill`, `items_finish`, `spell_after_fill`, `items_size`,
  `mutex_name`, `connection_charset`, `extra_rules`. `Vanilla` is upstream.
- Items go through `ItemsRepository::All` (typed columns, `as _` into the field type = the C++ implicit /
  `static_cast` conversion), spells through `SELECT * FROM spells_new` by column position, as upstream.
- Mutex is `EQEmuMutex_<name>` (global on Windows, as upstream), so run it only while no server is loading shared memory.
- The connection is `utf8mb4` like upstream's libmariadb: the bytes of text columns go into the item
  structs unchanged (curly quotes in names are UTF-8, not cp1252).
- Layouts (`src/layout.rs`) are generated from the upstream headers by the WP-L layout harness
  (`tools/genlayout.py --json dump.json`); ItemData is 1324 bytes, SPDat_Spell_Struct 1088, `timer_id` int8.
  Regenerate them when `item_data.h` or `spdat.h` change.
- Acceptance: `tests/shared_memory_compare.rs` runs upstream's exe (`EQEMU_UPSTREAM_SHARED_MEMORY`) and the Rust
  tool into scratch dirs on the same database and compares both files (345,371 items, 40,915 spells).
- Not ported: the UPDATE that blanks `hotfix_name` when it equals `hotfix_` (logged only); content
  flags / expansion loading (only affects a log line); C++ float-parser edge cases (hex floats,
  underflow) that do not occur in the data.
- Out-of-range writes are skipped instead of corrupting memory (a damage shield type for a spell id past the
  array; upstream writes it out of bounds). Kept: a failed item insert stops the load; the bard
  `Type` is read from `bardtype`, not `bardeffecttype`.
- Extra flag: `--shared-dir=PATH`.

### database layer (`crates/eq-db-repos`, generator `crates/eqdb-gen`)
- 249 tables generated from upstream EQEmu 1d9cb5c's `common/repositories/base/base_*_repository.h`
  (`eqdb-gen --from-headers`), with the C++ generator's type rules and full method set
  (FindOne, GetWhere, InsertOne/Many, UpdateOne, DeleteOne/Where, Count, ReplaceOne/Many, ...).
  Regenerate from the workspace root: `cargo run -p eqdb-gen -- --from-headers <EQEmu tree>`.
  `tests/cpp_parity.rs` checks every table against its header (`EQEMU_CPP_DIR` = that tree), except
  `tool_game_objects` (hand-written legacy header, skipped by the test).
- `eqdb-gen` still reads information_schema when given no `--from-headers`; `--extern` writes the
  modules with `eq_db_repos::` paths, for a crate of extra tables (a fork's) that implements the
  public `Entity` and uses `Repo<T>`.
- Differences: methods return `Result`; FindOne/DeleteOne take the key's own type; writes bind values
  (`Stmt::to_cpp_text()` gives the C++ text); InsertMany/ReplaceMany split above 65,535 values;
  reserved-word columns (`from`, `to`, `mod`) are quoted (the C++ SQL for `mail` and
  `faction_list_mod` is a syntax error); 4 extension methods escaped that the C++ pastes raw.
- Kept C++ behavior: the key is the first integer primary-key column (`rule_values` UpdateOne/DeleteOne
  act on the whole ruleset); InsertOne returns 0 for tables without auto-increment; insert id cut to
  32 bits; `decimal` is f32; datetime as UNIX time (NULL = -1).
- The header is the spec. A database at an older schema lacks columns the upstream tables read
  (before 9326-9328: `character_stats_record.heal_amount`, `character_parcels{,_containers}.evolve_amount`;
  `spell_buckets` is older still),
  and repo calls on those tables fail there. `tests/live.rs` tests such tables, and tables the
  database lacks (bots, mercs), on a scratch table made from the entity's columns.
- Hand-edited upstream headers, followed as written: `tool_game_objects` (plain `int` fields:
  `i32`); `bot_heal_rotations` FindOne does not read its 10 float columns (they stay 0);
  `bot_blocked_buffs` reads its unsigned columns with `atoi`. Fixed vs C++: `merc_stats` reads
  three floats with `strtof` and no NULL check (a NULL crashes the C++; the Rust reads 0);
  `adventure_template.graveyard_radius` is a `std::string` written with `std::to_string`, which
  does not compile, so the Rust uses the column's type (`float unsigned`).
- Charset: utf8mb4, upstream's (DBcore sets none; its vcpkg libmariadb 3.4.7 talks utf8mb4; observed by WP-SM: 42 item
  names with curly quotes differ from a latin1 link). One hook, `conn::set_connection_charset` (a fork on libmariadb
  3.1 passes `"latin1"`), applied through mysql_async `setup` so pooled connections keep it, by `conn::opts`
  (world, zone, shared_memory). loginserver, ucs and queryserv build their own mysql_async options, which are
  utf8mb4 already. Text stays raw bytes: a latin1 column's E9 reaches an upstream zone's spawn packet as C3 A9
  (tests `charset_bytes_per_connection_setting`, zone `non_ascii_names_keep_their_bytes[_utf8mb4]`). Uncertain: floats are bound exactly where the C++ writes 6
  decimals; zero bytes and blobs stored exactly (the C++ writes `x00` and does not escape blobs);
  `bit`, `set`, unsigned `double` mappings untested (not in the schema).
- `bugs` and `login_server_admins` cannot be inserted with default values (the C++ fails the same way).
- Header-parity exception: `bugs.date` NewEntity is `e.date = 0` (a null `std::string`, undefined in C++); the
  Rust default is the empty string, and a NULL column reads as an empty string.
- The existing ports (loginserver, ucs, queryserv, tools) still use their own hand-written SQL; switching
  them to this layer is not done.
- The zone repository batch ports 33 methods from 15 hand-written upstream headers:
  `lootdrop_entries`, `merchantlist_temp`, `skill_caps`, `group_id`, `group_leaders`,
  `raid_details`, `raid_members`, `guilds`, `guild_members`, `guild_permissions`,
  `guild_ranks`, `guild_tributes`, `instance_list`, `instance_list_player`, and
  `character_instance_safereturns`. The nine earlier headers have 25 upstream methods in
  `src/ext` when counted without Rust query builders. This supersedes the earlier estimate of 27.
- Fixed vs C++ in these extensions:
  - Leadership AA keeps the in-place byte encoding but binds the resulting bytes, fixing
    unescaped quotes, backslashes, and NUL truncation. Raid notes and names, guild member
    notes, and guild rank titles also use bound values in place of concatenated SQL.
  - Guild rank title changes update the matching guild and rank atomically, avoiding data
    loss if a C++ delete succeeds and its following insert fails.
  - Guild favor, guild member, and leadership AA writes update only the requested columns,
    preventing the C++ read-modify-write from overwriting concurrent changes to other columns.
  - Guild membership statistics return zero counts for an empty guild. The C++ converts
    the resulting NULL aggregate cells through a null string pointer.
- Kept C++ behavior in this batch: safe-return upserts assign the returned insert ID even on
  the duplicate path and write coordinates rounded to six decimals. Guild rank and permission
  loads keep the first row for a repeated key and exclude guild IDs at or above 50,000.
- The second zone repository batch ports 64 methods from 16 hand-written upstream headers:
  `buyer`, `buyer_buy_lines`, `buyer_trade_items`, `trader`, `dynamic_zones`,
  `dynamic_zone_members`, `dynamic_zone_lockouts`, `character_expedition_lockouts`,
  `respawn_times`, `spawn2`, `grid`, `grid_entries`, `zone_state_spawns`, `zone`,
  `npc_types`, and `character_exp_modifiers`. Upstream `dynamic_zone_templates` defines
  no custom extension methods.
- Fixed vs C++ in batch 2:
  - In `TraderRepository::GetTraderItem`: C++ selected non-existent column names `serialnumber`,
    `charges`, and `entity_id` which fail against the schema; fixed to query the actual table
    columns `item_sn`, `item_charges`, and `char_entity_id`.
  - Escaped and parameterized input values across buyer, trader, dynamic zones, and lockouts
    (`welcome_message`, `search_string`, `character_name`, `expedition_name`, `event_name`, `uuid`),
    preventing SQL injection and quote truncation bugs.
  - Guarded against empty input collections in batch methods (`delete_by_many_instances`,
    `get_characters_with_dz`, `get_lockouts_by_characters`, `get_lockouts_by_names`, `insert_lockouts`,
    `add_lockout_duration`), preventing MySQL syntax errors from empty `IN ()` clauses.
  - Safe arithmetic for timer remaining and lockout duration calculations avoiding signed underflows.
- Kept C++ behavior in batch 2:
  - `TraderRepository::update_item` and `CharacterExpModifiers::SetEXPModifier` perform replace writes.
  - Safe-return and zone-in coordinates format with six decimals matching C++ `std::to_string`.
  - `NpcTypesRepository::GetOpenIDInZoneRange` partitions IDs by zone range `[zone_id * 1000, zone_id * 1000 + 999]`
    and returns 0 on overflow.
  - `BuyerBuyLinesRepository::GetWelcomeData` queries distinct buyers and row count from the buyer table.
- The third zone repository batch ports 34 methods from 14 hand-written upstream headers:
  `character_corpses`, `character_evolving_items`, `character_parcels`, `char_recipe_list`,
  `inventory_snapshots`, `account_flags`, `adventure_stats`, `command_subsettings`,
  `merc_stance_entries`, `merc_subtypes`, `mercs`, `bot_inspect_messages`,
  `bot_inventories`, and `bot_spell_settings`.
  With this batch, all 54 hand-written repositories in upstream EQEmu 1d9cb5c `common/repositories/`
  with custom persistence logic are ported. The remaining candidate headers from the original 71-file
  estimate (spells/buffs, permanent merchantlist, loot tables, AA abilities/ranks, tasks/activities,
  factions, pets, data buckets) define only base methods in upstream C++, which are generated
  directly into `crates/eq-db-repos/src/tables` and supported by base `Repo<T>` methods.
- Fixed vs C++ in batch 3:
  - In `BotInventoriesRepository::SaveAllArmorColors`: C++ wrote only 7 format placeholders `{}`
    in `IN (...)` while passing 8 armor slot arguments (`slotHead`, `slotChest`, `slotArms`, `slotWrist1`,
    `slotWrist2`, `slotHands`, `slotLegs`, `slotFeet`). This shifted `slotFeet` (19) into the
    `owner_id = {}` placeholder and dropped the real `owner_id` argument entirely, updating only bots
    owned by id 19 and omitting `slotFeet`. Fixed to format all 8 slots in `IN (...)` and match the
    owner's bots properly.
  - In `MercSubtypesRepository::GetSubtype`: C++ generated `WHERE class_id = {} AND proficiency_id = {}`,
    but column `proficiency_id` does not exist in `merc_subtypes` (which has `tier_id`), causing a MySQL
    error 1054. Fixed to query `tier_id` matching caller `m->GetTierID()`.
  - In `BotInspectMessagesRepository::SaveAllInspectMessages`: C++ generated `INSERT INTO ... VALUES (SELECT ...)`,
    which is invalid MySQL syntax for subqueries in `VALUES`, and failed to escape `inspect_message`.
    Fixed to valid `INSERT INTO ... SELECT ...` with escaped message.
  - Escaped string inputs across `CharacterParcels` (`character_name`), `AccountFlags` (`p_flag`, `p_value`),
    `CommandSubsettings` (`parent_command`, `sub_command`), `CharacterCorpses` (`entity_variables`), and
    `BotInspectMessages` (`inspect_message`), preventing SQL injection and quote truncation.
  - Guarded against empty input slices in `bury_instances` and `insert_update_many`, preventing MySQL
    syntax errors from empty `IN ()` or `VALUES ()`.
- Kept C++ behavior in batch 3:
  - `AdventureStatsRepository::update_adventure_stats_entry` maintains LDoN theme prefix mapping
    (GUK, MIR, MMC, RUJ, TAK) with win/loss counters, inserting row on first win/loss or updating counter.
  - `CharacterParcelsRepository::get_next_free_parcel_slot` searches starting from slot 1 up to `max_slots`,
    returning -1 (`INVALID_INDEX`) when full.
  - `CharRecipeListRepository::insert_update_many` performs `ON DUPLICATE KEY UPDATE char_id = char_id` to
    leave existing recipe records unchanged.
  - `CommandSubsettingsRepository::get_all` synchronizes the database with default static records, inserting
    missing base entries and deleting unlisted commands.
- Next repository work: complete bot subsystem repository integration when porting the bot SDK and zone bots.
- The fourth zone repository batch ports 45 methods across 18 headers:
  `character_buffs`, `character_spells`, `character_memmed_spells`, `merchantlist`,
  `loottable_entries`, `lootdrop_entries`, `aa_ability`, `aa_ranks`,
  `character_alternate_abilities`, `tasks`, `task_activities`, `character_tasks`,
  `faction_list`, `faction_values`, `pets`, `base_data`, `db_str`, and `character_peqzone_flags`.
  With this batch, all 71 repository headers in the original inventory estimate are implemented.
- Fixed vs C++ in batch 4:
  - In `PetsRepository::GetPoweredPetEntry`: C++ interpolated `pet_type` raw into SQL: `WHERE \`type\` = '{}'`,
    vulnerable to SQL injection. Fixed to escape `pet_type`.
  - In `LoottableEntries`, `LootdropEntries`, `TaskActivities`, and `CharacterTasks`: batch `IN ({})` queries
    now guard against empty input collections, returning empty results or 0 affected rows instead of generating
    malformed MySQL syntax `IN ()`.
  - In `CharacterBuffs`, `CharacterSpells`, `CharacterMemmedSpells`, and `CharacterAlternateAbilities`:
    save operations safely guard empty slices when performing batch replacements and insertions,
    preventing empty `VALUES ()` syntax errors.
- Kept C++ behavior in batch 4:
  - `CharacterBuffs::save_character_buffs` deletes existing buffs for a character before replacing active buffs.
  - `Merchantlist::get_merchant_entries_for_zone` preserves the full multi-tier subquery matching `Zone::LoadMerchants`.
  - `FactionValues::set_character_faction` uses `ON DUPLICATE KEY UPDATE` to preserve upsert semantics for temp and permanent values.
  - `BaseData` and `DbStr` preserve exact caret-separated file line formats matching `base_data_repository.h` and `db_str_repository.h`.

- Connection charset follows upstream (utf8mb4) through one hook in `eq-db-repos`; a fork can override it with `set_connection_charset` (see README, Extension model).

### RoF2 packet layer (`crates/eq-rof2`) - live-tested (every real-client session above runs through it)
- Ported from upstream EQEmu 1d9cb5c `common/patches/rof2.cpp` (with `rof2_ops.h`, `rof2_structs.h`,
  `eq_packet_structs.h`, `emu_oplist.h`, `utils/patches/patch_RoF2.conf`). All 113 ENCODEs and 70 DECODEs,
  `SerializeItem`, and the slot converters are ported. Struct layouts come from a header dump (a
  header-only MSVC program that prints `sizeof`/`offsetof` of upstream's headers; `pdbgen --json`): 364
  structs with compile-time size and offset asserts, checked against an MSVC compile of the same headers.
- Upstream changes (newer than the 23.8.1 release) that are in: `OP_MercenarySwitch` (opcode 0x1b37; numbered
  mid-list, so every later emu opcode number moves up by one, which is internal only), the new
  `OP_MercenaryDataUpdate` size and the one trailing `MercUnk05`, and in `SerializeItem` the evolving block:
  `instance_id`/`parcel_item_id` carry the evolve unique id except in parcel and merchant packets, and the
  progress is recomputed (`CalculateEvolveProgression`) from the current amount and the evolving-items
  cache's `required_amount` (`ItemInstance::evolve_current_amount` / `evolve_required_amount`; progress 0
  when the id is not cached or the amount is not positive).
- Tested: 3,646 vectors (2,476 encode, 1,170 decode, 155 distinct opcodes) recorded by a C++ oracle (upstream's real
  rof2.cpp, linked against upstream's `common.lib` from a scratch build) match byte for byte; random and
  truncated input never panics. The vectors cover evolving items in every item packet type, with and without
  a cached `required_amount`, and OP_MercenaryDataUpdate with several mercenaries.
- Item packets carry `EQ::ItemInstance*` pointers, not bytes. The caller passes an `ItemResolver` in
  `Context` that maps those pointer values to `ItemInstance`s. A Rust world or zone has to supply it.
- Evolving items: the C++ sends 4 uninitialised stack bytes in `EvolvingItem_Struct` (`unknown005[4]`), and
  the Rust sends zeros. The oracle compiles rof2.cpp with that one struct zeroed (`harness/patch_rof2.py`).
- `bool` fields of the emu structs are read and copied as `u8`. The vectors only use 0 and 1 (other values
  are undefined behaviour in the C++).
- `Context::now` stands in for `time(nullptr)` (OP_TaskDescription). The caller sets it, and the default is 0.
- An opcode with no `patch_RoF2.conf` line gets wire opcode 0, which is what the C++ stream sends.
- Not ported: `RoF2::Register` / `Reload` (stream identification and opcode-file reload) and the opcode
  bypass. Those belong to the stream layer that world and zone will need.
- Extensions: a server fork registers one or more `Extension`s through `eq_rof2::register` (opcode names
  numbered after the stock ones in registration order, `patch_RoF2.conf` lines, encoders and decoders tried
  in registration order, `item_fixup`, `say_link_body_size`, `saylink_item_id`, `placeable`; `Extension::NONE`), and the
  `encode_stock`/`decode_stock`/`decode_emu_stock` entry points skip them. `Context::extra_aa` carries the
  PlayerProfile AA entries beyond the emu struct's 240. Nothing is registered by default; no fork code is in
  this crate. The extension test registers two.
- World reads the vanilla emu layouts (CharacterSelectEntry_Struct 338 bytes).

### world (`crates/world`, `rust-world`) - live-tested 2026-11-29 (RoF2 login, character select, enter world into a C++ zone; with Rust loginserver, eqlaunch, queryserv, ucs and 5 C++ zones). Character creation live-tested too: a RoF2 client created a Human Warrior and entered West Freeport. Character delete live-tested 2026-11-29 (scripted real-client run, 14/14 checks: created a throwaway Human Warrior, deleted it through the client confirmation dialog, gone from character select, pre-existing characters preserved, DB soft delete: renamed to `<name>-deleted-<time>` with `deleted_at` set)
Ported from vanilla upstream EQEmu 1d9cb5c, with no fork behaviour (fork-specific character rules, per-IP policy changes and so on live in a fork's own crate that implements the
hooks below). Struct layouts are generated from a layoutdump of the upstream headers
(`tools/regen_structs.sh`, compile-time size/offset asserts; field names checked against the headers
with `tools/check_structs.py`), `src/ops.rs` from `servertalk.h`, rule defaults (1,003 rules) from
upstream `ruletypes.h` (`tools/gen_rules.py`).
- Ported: servertalk server (handshake with the shared key; Zone, Launcher, QueryServ, UCS; zone
  list, group-id ranges, auto zone ports, zone boot/assignment, `#zonestatus`, `#lock`, `#uptime`,
  world time, zone locks, server reloads relayed and staggered, shutdown timers); every relay case of
  `ZoneServer::HandleMessage` (groups, raids, tells with the tell queue, channels, emotes, voice
  macros, rez, ZoneToZone, client list and keepalives, who/friends/LFG/LFP, guild relays and guild
  tribute timers, spawn conditions, consent, bazaar/barter/parcels, QS/UCS relays); launchers
  (`launcher`/`launcher_zones`, dynamics, boot timer); the loginserver client (NewLSInfo, LSStatus
  every 15 s, UsertoWorldReq/Resp incl. legacy, LSClientAuth incl. legacy, fatal error, remote addr,
  account update, zone boot/sleep/info, player join/leave/zone change); client list entries (stale
  check, CheckAuth with account auto-create and `honorlsworldadmin`, per-IP limits/exemptions);
  RoF2 clients on UDP 9000 (eq-stream + stream identification by the RoF2 login signature, eq-rof2
  translation): login, guild list, LogServer, ApproveWorld, EnterWorld, ExpansionInfo, max chars,
  membership, char info (equipment, tints, binds repair, the item's Hero's Forge model when the
  inventory row has no ornament),
  name approval and reservation, random names, char create request, character creation (SoF+
  validation against `char_create_combinations`, start zones, skills/languages, starting items,
  `SaveCharacterCreate` rows), delete (soft/hard), checksums,
  enter world (go home/tutorial checks, instances, group rows, MOTD, mail key, chat server at the
  LocalAddress for local clients),
  zone auto-boot, IncomingClient, AcceptWorldEntrance, ZoneServerInfo/ZoneUnavail; boot cleanup
  (groups, raids, guild online, snapshots, trader/buyer, buckets, corpses, instances, timers).
- Hooks for forks (`src/hooks.rs`; `World::hooks: Arc<dyn WorldHooks>`, every default is upstream;
  `rust_world::run(dir, Hooks { world, rules })`, `Hooks::vanilla()`, `Rules::with_defaults(table)`):
  W1 `client_packet` (before the stock dispatch; `Some(keep_going)`), W2 `client_connected` (a non-zoning
  login reaching character select) / `client_dropped`, W3 `char_select_characters` (the account's
  characters, before the 12-entry cut), W4 `char_select_prefetch` / `char_select_entry_start` (after class
  and deity are set) / `char_select_entry_end` (after the equipment), W5 `before_char_info` (packets sent
  right before OP_SendCharInfo), W6 `allow_create` (false answers OP_ApproveName 0), W7
  `adjust_new_character`, W8 `after_create` / `after_delete`, W9 `who_class`, W10 `ip_exempt` /
  `ip_over_limit` / `enter_world_ip_check`, W11 `fresh_login_group`, W12 `client_checksum`, W13
  `name_char_ok`, W14 `zone_message` (before the stock relay), W15 `extra_character_tables` (hard delete).
  `Client::send_char_info(id)` takes no set: a fork keeps its own per-client state in the hook.
- Telnet console: ported (see the W5 section). Not ported: EQW/web interface and the HTTP API, world's DynamicZone cache (world keeps none: the database is the source of truth; its `Process` runs against the database, see "World dynamic zone process"; `ServerOP_DzCreated` and `DzGetBulkMemberStatuses` are dropped), Titanium/SoF..RoF clients,
  `UpdateOrphanedRules` / `UpdateInjectedRules` / `RestoreRuleNotes` (they would
  delete or rewrite rules this build does not know), the content database,
  legacy (pre-servertalk) peers. Ported since: the world's player event logs (see the W5 section), the world event
  scheduler (see "Server event scheduler"), `ZoneStateSpawns` purges at boot (see "zone state saving"),
  `eq-log` settings, the CLI (see "World CLI"),
  `WorldContentService::FindZone` in `EnterWorld` (see "World content routing"), the AdventureManager (LDoN)
  and SharedTaskManager (see "LDoN and adventures" and "Zone and world shared tasks").
- Automatic database updates (`common/database/database_update.cpp`, `crates/eq-db-update`): ported. With
  `server.auto_database_updates` (default `true`) world reads `db_version` at boot, adds its
  `bots_version` and `custom_version` columns when they are missing, and for each version above the
  database's up to 9328 runs the entry's check and, where the check asks for it, the entry's SQL
  (all statements of it; the empty statement after the last `;`, error 1065, is not an error), then
  writes the new version. The 298 entries of `database_update_manifest.h` and the 1 of
  `database_update_manifest_custom.h` are in `crates/eq-db-update/src/manifest.rs`, written by
  `eqdb-gen --update-manifest <EQEmu tree>`. Before entries run, `DatabaseDumpService::DatabaseDump` backs
  the database up with `mysqldump` (all tables, `backups/<db>-<date>.tar.gz` or `.zip`, credentials in
  `login.my.cnf` for the time of the dump; a line with `mysqldump:` in the dump ends world). Deviations from
  the C++ (it logs a failed backup, prints "dump created" and migrates anyway, which loses data): a backup
  that cannot be made (no mysql, dump folder or credentials file not writable, dump file missing or without
  mysqldump's `-- Dump completed` line) ends world with exit code 1 before any entry runs; the credentials
  file is `<dump folder>login.my.cnf` (a service sandbox needs only that folder writable); the `.sql` is
  removed only when the archive exists. A database ahead of the binary (a `custom_version` the binary
  does not carry, 25 against 0) is not written back lower (the C++ resets it). An entry that
  fails ends world with exit code 1, unless the operator at a terminal answers `y` to skip it within 60 s.
  `rust-world database:updates [--skip-backup]` is world.exe's `database:updates` (see "World CLI"). Zone
  (`rust-zone`, not a zone hosted by `rust-server`) waits up to 5 minutes for world's update run
  (the C++ ends after 5 s, which a service manager turns into a restart loop), then ends with exit code 0. Not ported: the bot manifest, and world turning the `Bots:Enabled` rule on when it finds bot
  tables (bots are out of scope); the partial dumps of `database:dump` (the dump code takes their table
  list, no command passes one yet). Tests: `crates/eq-db-update/tests/peq.rs` on a real database (the
  Acceptance workflow on Linux arm64): the database is up to date and the server takes each of the 298 checks as SQL (3 name a table that later
  entries dropped, which is the one failure allowed); a run
  of updates in a database of its own with its backup, a failing entry, a skipped one and one that asks
  first; entries 9325, 9327 and 9328 replayed against copies of the PEQ tables (9 tables, 335 columns and
  their indexes equal to PEQ's afterwards).
- Developer tools (`utils/`, `client_files/`, `crates/eq-devtools`, program `eq-devtools <tool>`): 10 of the 17 `utils/` tools in scope plus `export-client-files` (`client_files/export`) and `import-client-files` (`client_files/import`).
  `conf-to-oplist` and `oplist-to-conf` (`utils/scripts/opcode_scripts/conf_to_oplist.pl`,
  `oplist_to_conf.pl`: they read and write `opcodelist.txt`, `patch_OLD.conf` and `patch_NEW.conf` of
  the current folder), `struct-fields` (`utils/scripts/struct_fields.sh`, stdin to stdout),
  `export-spells` and `import-spells` (`utils/scripts/export_spells.pl`, `import_spells.pl`, the same
  options). Differences from the Perl: the default config is `eqemu_config.json` (a config that is the
  old XML is still read) and the port of the config is used. Tests: `tests/oracle.rs`, the output of
  the original Perl 5 scripts and of GNU sed on 3 sets of files (upstream's own `opcodelist.txt` and
  `patch_OLD.conf`, a named list against `patch_RoF2.conf`, a set of malformed lines), the same bytes;
  `tests/peq.rs` on a real database (the Acceptance workflow on Linux arm64): `spells_new` written
  out, read back into a copy of the table in a database of its own, the copy written out again (the
  same file) and compared row by row by the server.
  `parse-crashes` (`utils/scripts/parse_crashes.pl`, the crash logs of `logs/`), `import-showeq`
  (`utils/scripts/import_showeq <date> <patch file>`; its `# Unmatched:` lines come in name order, the
  Perl's in the order of a hash) and `xmltojson` (`utils/xmltojson`, Go: `eqemu_config.xml` to
  `eqemu_config.json`; the members of an object come in the order of the XML, the Go's in the order of
  a Go map; it reads UTF-8 and windows-1252, the Go the encodings of its `charset` package). Tests:
  the output of the Perl for 3 `logs` folders and for one set of ShowEQ files, the same bytes; for
  `xmltojson` 430 texts (130 written by hand, 300 damaged at random) with what the Go program built
  from upstream's source did with each: the same exit and the same JSON value on all 430 (100 files
  written, 330 refused). Outside the fixture, 16,000 texts damaged at random were run through both
  programs on 2026-12-03 with the same result on each.
  One more tool is a Lua script: `utils/scripts/Examples/SpawnManipulation.pl` is
  `crates/eq-quest-lua/quest-examples/SpawnManipulation.lua`, run by a test of that crate.
  `import-13th-floor` (`utils/scripts/import_13th_floor.pl`: the items of a 13th-floor `items.txt` into
  `items_new`, a copy of `items`, and `missing_item_fields.txt`). One difference: the Perl sends the
  item lines in batches of 502, then 501, and never sends the lines after the last full batch (run
  here on 2026-12-03 with a file of 501 items it printed "501 items imported" and "Added or updated
  0E0 entries."); the Rust sends them. Test (`tests/peq.rs`, the Acceptance workflow): a file of 502
  items against a table of 410 rows, with what the Perl printed, the statement it wrote and the 36
  columns it set in each of the 512 rows of `items_new`; the same on each.
  The spell tools were also run next to the Perl originals on 2026-12-03 (perl 5.38, DBD::mysql 4.052)
  on the 40,722 rows of `spells_new`: the same file of 28,101,824 bytes, the same console output, the
  same table checksum after the import.
  `combat-sim <offense> <mitigation> [rounds]` (`utils/combat-sim`, a page of 115 lines of JavaScript
  that charts how often each roll D1..D20 comes up): the same round, counted and printed as 20 lines.
  The page calls `parseInt` on numbers, which reads their text (`parseInt(2e-7)` is 2), and its round
  fails without a roll when offense + mitigation + 10 is below 2; both are kept. Test: upstream's
  `app.js`, unchanged, run under node 22 with the two random numbers of a round given, for 19 x 19
  pairs of offense and mitigation and 144 pairs of random numbers each: the same roll on all 51,984
  rounds, and the same value on 28 inputs of `parseInt`.
  Not ported: the other 5 tools of `docs/ledger/dev-tools.tsv` (`EQExtractor2`, `TaskMaster`,
  `Examples/ListIteration.pl`, `convert_maps_to_mmfs.pl`, `linux_installer/install.sh`).
- Differences from upstream: char select reads every character of the account and cuts to 12 after the
  hook (upstream limits the query: same list); the mail key is written with one UPDATE (upstream:
  FindOne + UpdateOne, which also logs a missing row); items for char select and starting items are read from `items` instead of shared
  memory (no hotfix); the RoF2 opcode table is compiled into eq-rof2 (upstream
  `patch_RoF2.conf`) instead of read from `assets/patches/`; starting items with no slot go to the
  first free general slot only (no bag fallback); instance expiry is checked as `start_time +
  duration` here; a second servertalk handshake on a connection is ignored.
- Kept C++ bugs: `LSBootUpdate(zone, true)` sends ServerOP_LSZoneBoot with instance 1 (boot timer and
  SendLSZones); `ServerOP_Motd` saves nothing (`SetRule("MOTD")` is not a rule); AcceptWorldEntrance
  falls through to ZoneToZone; BuyerMessaging falls into the unknown-opcode log; LFG matches' second
  pass skips the match filter; LFP matches copy 384 of 432 member bytes; char select
  rewrites binds 1-3 from home whenever there are fewer than 5; tint `UseTint` is the top byte of the
  colour; the zone-not-found path moves the character to arena but keeps its zone id; the random-name
  loop draws a new length each test; `BootDynamics(0)` stops every zone and keeps the count;
  `CheckBannedIPs` treats a failed query as banned; `EQLConfig` escapes `len & 0x3F` chars; guild
  tribute cost reads both levels from the second tribute.
- Fixed vs C++: every struct read is bounded (short packets are zero-padded instead of read past the
  end; `strcpy` of unterminated names is cut at the field); the loginserver name in
  GetAccountIDFromLSID is escaped; `%` in names is not a format string; an empty `launcher` row does
  not read row[0]; a ghosted launcher's link is not deleted under its live connection; material slots
  above 8 are ignored; packets shorter than the opcode are dropped; who/friends reply sizes are kept
  but never overrun; at most 4096 client UDP datagrams wait for the main loop (more are dropped and
  counted), so a flood while it awaits the database cannot exhaust memory.
- Live-tested as listed in the heading. Also tested with fakes: zones/launcher/UCS/loginserver over localhost TCP
  (`tests/servertalk_hub.rs`) and a RoF2 client over UDP through login, char select, create and enter
  world (`tests/client_flow.rs`, needs `EQEMU_SERVER_DIR` and the database; writes only
  `zz_rustworld_*` copies; vanilla expectations: no character-set packet, the class is stored as chosen,
  no buckets).

### zone core (`crates/zone`, `rust-zone`) - live-tested 2026-11-29 and 2026-11-30
- Fixed vs C++ (2026-12-02): `SaveCharacterData` no longer writes the zone-in copy of `mailkey` back. World writes a fresh key at every enter-world; the save of the previous (kicked or linkdead) session overwrote it and UCS closed the new session ("Chat Key does not match", seen on a live relog). Test: `itest_mailkey`.
- Live-tested 2026-11-29: a RoF2 client went from a C++ zone into rust-zone (static qeynos2) through rust-world, walked, chatted (say, the UCS channel joins) and camped; character_data saved zone 2 and the camp position, and the currency row was unchanged. With rust-login, rust-world, rust-ucs, rust-queryserv and C++ zones alongside.
Ported from **vanilla upstream EQEmu** (github.com/EQEmu/EQEmu main 1d9cb5c, 2026-11-17), with no fork
behaviour: a fork plugs in through `ZoneHooks`, `NpcHooks`, `ItemHooks` and a rule table (below). The
emu structs (`src/structs.rs`) are generated from a layoutdump of the upstream headers
(`pdbgen --json`, names in `tools/structs.txt`), the 1,003 rule defaults from upstream `ruletypes.h`
(`tools/gen_rules.py`). What each C++ function became:

- **zone/main.cpp**: argument handling (`zone[:port] [launcher [instance]]`, `dynamic_*` = sleep),
  config, DB connect, `LoadRules`, `LoadVariables`, `ZoneStore::LoadZones`,
  `WorldContentService::SetExpansionContext/ReloadContentFlags`, the 32 ms loop, opening the client
  UDP port once the zone port is known (`EQStreamManagerInterfaceOptions(port, false,
  RuleB(Network, CompressZoneStream))` + the four resend rules), the stream identifier, ctrl-c.
  Not ported: items/spells shared memory (spells: `SPDAT_RECORDS` and `player_1` read from
  `spells_new`; items from `items` on first use), the profanity list, bot commands, NPC scale
  (`npc_scale_manager`), the plugin check, websocket API (the event scheduler is ported), `UpdateWhoTimer`
  keepalive, DB ping, content database (multi-tenancy: content is read from `database`, logged).
  Guilds, factions, titles, tributes, evolving items, commands, tasks, quest parsers and saylinks
  are loaded or served (their sections below).
- **zone/worldserver.cpp**: `Connect`/`OnConnected` (SetLaunchName, SetConnectInfo, SetZone,
  ZoneConnected emote, GetTimeSync, LSZoneBoot), `SetZoneData`, `SendEmoteMessage`,
  `SendChannelMessage`, `HandleMessage` for KeepAlive, SetConnectInfo, ChannelMessage, EmoteMessage,
  AcceptWorldEntrance, ZoneToZoneRequest (both directions), WhoAllReply, Motd, ShutdownAll,
  ZoneShutdown, ZoneBootup, ZoneIncClient, DropClient, KickPlayer, MultiLineMsg, Uptime (falls into
  Petition like the C++), ZoneReboot, SyncWorldTime, ChangeWID, OOCMute, UCSServerStatusReply.
  The other cases (groups, raids, guilds, petitions, rezz, CZ/WW, DZ, tasks, shared tasks, adventures,
  reloads, bazaar, parcels, LFG/LFP, ZonePlayer/#summon, KillPlayer, Revoke, ...) are handled in
  `worldserver.rs`, `chat.rs`, `worldops.rs` and the feature modules; an opcode nothing handles is
  logged ("Unhandled world opcode"). What is still dropped is listed under "Open items".
- **common/net/servertalk_client_connection.cpp**: the client link (100 ms reconnect, downgrade
  handshake, OnConnect on connect and on server hello) for world and queryserv.
- **zone/queryserv.cpp**: `CheckForConnectState` (connects when `Logging:PlayerEventsQSProcess`),
  `HandleMessage` (PlayerEventLogSettings decoded into the zone's event settings, see the W5 section). Not ported: turning the link off
  at runtime, `SendQuery`.
- **zone/zone.cpp**: constructor fields, `Bootup`, `Init` (LoadZoneCFG with file-name fallback,
  default ruleset switch, timezone, `LoadStaticZonePoints` with content filtering and virtual
  points split out), `LoadZoneCFG`, `AddAuth/RemoveAuth/GetAuth` + the 60 s stale sweep,
  `Process` (dynamic auto-shutdown, weather, auth sweep), `Shutdown`, `~Zone` (SetZoneData(0)),
  `GetTimeSync`, `RequestUCSServerStatus`, `SetUCSServerAvailable`, `StartShutdownTimer` (zone row
  `shutdowndelay`), `ChangeWeather/HasWeather/weatherSend`, `GetClosestZonePoint(WithoutZone)`,
  `GetZoneDescription`. Map, water and pathing, grids, spawn conditions, groups and spawn2, corpses,
  traps, ground spawns, objects, doors, merchants, veteran rewards, alt currencies, AA, base data,
  instance timers, `ClearExpiredRespawnTimers` and quest hot reload have their own sections below.
  Blocked spells are ported (see "zone blocked spells"). Not ported: global buffs,
  mercs, the data bucket cache (buckets are read and written straight in `data_buckets`) and `QGlobalPurge` (the
  DELETE the C++ runs at boot). Zone state saving is ported (see "zone state saving").
- **common/zone_store.cpp**, **common/content/world_content_service.cpp**,
  **content_filter_criteria.h**, **common/eqtime.cpp**, **common/timer.cpp**, **common/rulesys.cpp**
  (`LoadRules/SetRule`, every ruletypes.h default generated by `tools/gen_rules.py`),
  **common/strings.cpp** (ToInt/ToUnsignedInt/ToFloat/ToBool/IsNumber/MillisecondsToTime),
  **common/eqemu_config.cpp** (the zone's fields).
  The zone rule defaults (`rule_defaults.rs`) are upstream's (1,003 rules, `tools/gen_rules.py` on
  1d9cb5c's `ruletypes.h`): e.g. `Inventory:EnforceAugment*` true, `Character:AllowCrossClassTrainers`
  false, `Character:MaxLevel` 65, `Zone:AutoShutdownDelay` 60000. `Rules::with_defaults(table)` takes a
  fork's table; an unknown rule name panics in the getters (a typo) and `set` ignores it.
- **common/eq_stream_ident.cpp / eqstream.cpp / eq_stream_proxy.cpp**: RoF2_world and RoF2_zone
  signatures (first opcode + length, OP_AckPacket skipped), 30 s identify timeout, opcodes from the
  server's `patch_RoF2.conf` (fallback: eq-rof2's copy), translation through `eq-rof2`.
- **zone/client_packet.cpp**: `HandlePacket`; connecting handlers `ZoneEntry`, `ApproveZone`,
  `ClientError`, `ClientReady`, `ClientUpdate` (as ClientReady), `ReqClientSpawn`, `ReqNewZone`,
  `SendAAStats`, `SendExpZonein`, `SetServerFilter` (size check only), `SpawnAppearance`,
  `WearChange`, `WorldObjectsSent`, `ZoneComplete`; `CompleteConnect` (UpdateWho, connected state,
  SendAllPackets, timers, zone flags, the GM state message, `EnteringMessages` without the saylink,
  weather, first-login/last_login update + trader cleanup, `client_data_loaded`, RequestTellQueue,
  CanEnterZone check); connected handlers `ClientUpdate`, `Camp`, `Logout`, `Save`, `SaveOnZoneReq`,
  `ZoneChange`, `ChannelMessage`, `WhoAllRequest` (/who all), `Jump`.
  `Handle_Connect_OP_ZoneEntry` follows the C++ order: auth/antighost, account, the guild/LFG
  select, SetIngame, shared plat, the character loads below, safe-point fix, LDoN clamps, empty buffs,
  group clear, OP_PlayerProfile, OP_ZoneEntry (hp 1, z+6), OP_ZoneSpawns, OP_TimeOfDay,
  OP_CharInventory (the real inventory, see "zone items" below), OP_XTargetResponse, OP_Weather,
  OP_NewZone.
  This list was the first slice's; everything it named but the items below has since been ported
  (each in its own section): factions, AA, tribute, guilds, groups, raids, pets and suspended
  minions, buffs, the key ring, HP/mana/endurance updates, `OP_ExpUpdate`, skill caps, alt
  currency, task state, DZ and adventures, the bazaar, parcels, XTargets, GM commands, quest
  events, tells and group, guild and raid speech, `ZoneWho` (/who in the zone). Still not ported
  (no packet sent): bot settings, ServerAuthStats stats (`SendBulkStatsUpdate` does not exist in upstream 1d9cb5c), disciplines (as a
  system), language skill-ups. Ported since: the message filters (see "Client message filters"), drunk garbling and the profanity filter (see "Profanity, garbling and raid notes").
- **zone/client_process.cpp**: `Process` (SendAllPackets, idle position broadcast, linkdead and camp
  timers, autosave in the tic, the ServerAuthStats warnings, kicked/disconnected/error, linkdead on a
  dead stream, packet loop, logout/zoning teardown), `OnDisconnect` (SetIngame(0), OP_LogoutReply).
  The ServerAuthStats move to the Bazaar after 11 tics is logged, not done.
- **zone/client.cpp**: constructor timers, `Save` (position unless locked, time played, lastlogin,
  tribute fields, hunger/thirst clamp; writes character_currency, character_bind and
  character_data, the inventory snapshot (see "zone items"), the current pet (see "zone pets"), buffs, tribute, persistent timers, task state, AA and leadership ranks: each
  section below names its rows),
  `~Client` (UpdateWho(2), Save(2), RemoveAuth, OP_DeleteSpawn to others), `SendZoneInPackets`
  (SpawnID appearance, OP_NewSpawn to others, PVP appearance, OP_RaidUpdate name packet; not: AA
  stats, exp, guild), `FillSpawnStruct` (no equipment/light/illusions/HP ratio), `MakeSpawnUpdate`,
  `UpdateWho`, `Message`, `MessageString` (simple and formatted), `ChannelMessageReceived` (say,
  shout, auction, OOC, broadcast, GMSay, tell, UCS relay, emotes; anti-spam; the karma/level and
  revoked checks), `ChannelMessageSend`, `WhoAll`, `Kick`, `WorldKick`, `Disconnect`,
  `SendLogoutPackets`.
- **zone/zoning.cpp**: `Handle_OP_ZoneChange` (all zone modes, zone-point lookup, routing
  middleware, restrictions, expansion check), `SendZoneCancel`, `SendZoneError`, `DoZoneSuccess`,
  `CanEnterZone`, world's ZoneToZone reply (`SetZone` saves character_data). Instances: see "Zone instances and dynamic zones". Not ported: ProcessMovePC's per-mode extras (zone sharding: see the W5 section; EVENT_ZONE is raised, see "Lua quest events, second audit").
- **zone/entity.cpp**: id pool (1..1500, then above), AddClient/RemoveClient, by name/lsid/charid/
  account, QueueClients, QueueCloseClients (distance test over all clients instead of the close-mob
  cache), `SendZoneSpawnsBulk`, `ChannelMessage`, `ChannelMessageFromWorld`, `MessageStatus`,
  `UpdateWho`, `Save`, `Clear`.
- **zone/zonedb.cpp, common/database.cpp, common/shareddb.cpp**: `LoadCharacterData`, MemmedSpells, SpellBook, Languages, LeadershipAbilities, Skills, Currency,
  MaterialColor, Bandolier, PotionBelt, BindPoint, `SaveCharacterData`, `SaveCharacterCurrency`
  (ZeroPlayerProfileCurrency), `SaveCharacterBinds`, `SetIngame`, `GetMailKey`, `GetSharedPlatinum`,
  `CharacterDataRepository::GetTotalTimePlayed`, `GetInstanceVersion`, `GetServerType`, `GetZoneTimezone`,
  `LoadZoneFlags`, a character-scoped data bucket read.
- Upstream changes (newer than the 23.8.1 release) that the port follows: `Handle_OP_ClientUpdate` (#4975: the
  position broadcast follows `m_Position`/`m_Delta` changes), `GetTotalTimePlayed` (`SUM(time_played)`
  read with `Strings::ToUnsignedInt`: a sum that does not fit 32 bits reads 0), the
  `m_clear_wearchange_cache_timer` (10 minutes, in the 6 s tic), `IsContentFlagEnabled` with
  `enabled == 1` (`is_content_flag_enabled`; the enabled-flag list used by the content filter SQL
  still takes any non-zero value, as upstream does).

Kept C++ behavior worth knowing:
- `Handle_OP_ClientUpdate` reads `prevAnimation` from the packet (`int32 prevAnimation = ppu->animation`
  just before `animation = ppu->animation`), so an animation change alone never counts as a position
  update; a non-zero delta always does.
- The zone always loads the "default" rule set at startup (`GetVariable("RuleSet")` runs before
  `LoadVariables`), then reloads "default" again in SetExpansionContext.
- LoadZoneCFG fog slots 1..3 read `fog_X2..4` (`fog_X1` is never read); rain/snow ints are narrowed to uint8.
- `GetClosestZonePoint` compares an unsquared distance with `max_distance` squared.
- `SaveCharacterBinds` renumbers the set binds 0, 1, 2...; LFP/LFG are only read when already set.
- RoF2 `OP_ZoneServerReady`, `OP_PreLogoutReply` and `OP_LogoutReply` are 0x0000 in
  patch_RoF2.conf, so they go out with opcode 0, as from the C++.

Fixed vs C++ (crashes/overruns): spell book slot 720 and out-of-range bandolier, potion belt,
material and leadership indexes from the DB are skipped (the C++ writes past the arrays); world
messages the C++ reads without a size check (ChannelMessage, EmoteMessage, KickPlayer, WhoAllReply,
MultiLineMsg) are dropped when short; KickPlayer with no name and no account kicks no one
(the C++ reads an uninitialized pointer); a mail key under 8 chars gives an empty short key (the
C++ substr throws); a CRC-only datagram is dropped. Data loss: Save skips character_currency,
character_bind or character_data when that table's query failed at zone-in (the C++ saves the
profile's zeros over the real row); each LoadCharacter* stays independent, as in the C++. At most
4096 client UDP datagrams wait for the main loop; more are dropped and counted (memory bound).

Differences: deflate output is miniz_oxide's, not zlib's (see eq-stream); all client packets go
reliable (the C++ sends a few unreliable); the client's filters (`SetServerFilter`) are applied only to hidden spell damage, melee crit and spell crit messages (see "opcodes a real client sends while playing"); float to
int position conversions saturate where the C++ is UB.

Zone point list order: `LoadStaticZonePoints` does `LinkedList::Insert` (head), so the list, `OP_SendZonepoints` and the closest-point searches run in reverse load order; matched in `static_zone_point_list`. Empty PP buff slots are `SPELLBOOK_UNKNOWN` (0xFFFFFFFF).

Tests: unit tests pinned to the C++ (conversions, packet bodies, NewZone fill, zone points,
weather, rules, content filter SQL text, Strings::*, EQTime, Timer); `itest.rs` fake world over
TCP (boot/shutdown/incoming client/accept/zone-to-zone/reconnect/shutdown-all, no DB); with
`EQEMU_SERVER_DIR`: zone data from scratch copies, and `itest_client.rs`: fake world + two fake RoF2
clients over compressed UDP through boot -> incoming client -> zone-in (packet order) -> spawns of
each other -> movement -> say/OOC via world -> /who all -> camp/logout, checking the
`zz_rustzone_character_data` row the save wrote.

Least certain with a real client: whether the RoF2 client finishes loading without the packets
not sent yet (the bulk stats update). The real-client runs listed above zoned in and played without it.

**Hooks for forks** (`src/hooks.rs`, `Server::hooks: Arc<dyn ZoneHooks>`, default `Vanilla`;
`rust_zone::run(args, dir, Hooks { zone, npc, rules })`, `Hooks::vanilla()` for upstream; PLAN §5.6).
Every default is the upstream behaviour:
- Z1 `client_packet(z, client, op, d) -> bool`: a connected client's packet before the stock dispatch.
- Z2 `character_loaded(z, client, char_id, &mut pp)`: after LoadCharacterData.
- Z3 `before_profile_send(z, client, &mut pp, &mut extra_aa)`: OP_PlayerProfile is about to be queued;
  `extra_aa` reaches eq-rof2's `Context::extra_aa` (`Client::extra_aa`).
- Z4 `complete_connect` / `client_tick` (the 6 s tic, after the stock autosave) / `client_dropped`
  (`~Client`, before the save).
- Z5 `camp_delay_ms(z, client) -> Option<u32>` (default `None`): `Some(ms)` starts the camp timer before
  the GM fast-camp rule is read; `None` = upstream (GM rule, else 29000). The plan's `u32` default 29000
  would put the GM rule in front of a fork's instant camp; upstream order is kept for `None`.
- Z6 `zone_version(rules, zone_id, version) -> i32`: the instance version of `ZoneStore::zone` and
  `zone_with_fallback` (`ZoneStore::hooks`, set by `run`). `load_static_zone_points` takes its version
  from `NpcHooks::content_version`.
- Z7 `leave_group_on_disconnect() -> bool` (default true): checked in `on_disconnect`.
- Z8 `shutdown(z)`: Zone::Shutdown, before the stock save and WorldKick of every client (upstream
  already does that).
- Z9 `world_message(z, op, d) -> bool`: a servertalk message before the stock `world_handle_message`.
- `aa_instant_cast(z, client, rank_spell) -> bool` (default false): true casts that AA's spell at once
  (`Server::instant_aa_cast`: DoCastingChecksOnCaster + SpellFinished, no cast bar, cast time 0, even while
  casting); stock does that only for a bard's 0 cast time AA while casting.
- U1 `Hooks::rules`: the rule table `Rules::with_defaults` starts from.
- `NpcHooks` (below) and `ItemHooks` (zone items) stay separate traits.

### zone items and inventory (`crates/zone`) - live-tested 2026-11-29 (with NPCs)
- Live-tested 2026-11-29 (scripted real-client run, 15/15 checks): rust-zone with NPCs and real inventory in qeynos2: 177 NPC spawns, latin1 names, targeting, client currency/equipment/inventory = DB, camp, DB currency and 275 inventory rows unchanged, zone saved, re-entry. No crashes; only unhandled RoF2 opcodes were logged (such as OP_FloatListThing).
Ported from **vanilla upstream EQEmu** (github.com/EQEmu/EQEmu main 1d9cb5c, 2026-11-17). What each
C++ function became:

- **common/item_data.cpp / item_data.h** (`item_data.rs`): `IsEquipable`, `IsClassCommon/Bag/Book`,
  the item/bag/effect constants, `GetPlayerRaceBit`, `GetPlayerClassBit(GetPlayerClassValue)`,
  `Deity::GetBitmask`. Not ported: `IsType1H/2HWeapon`, `IsPetUsable`, `IsQuestItem`,
  `ConvertAugType*` (nothing here calls them).
- **common/shareddb.cpp, items** (`item_data.rs`): the `LoadItems` row fill (every vanilla field and
  the `Items:Disable*` rules; the `disable*` variables never apply, as in the C++, whose content_db
  variable cache is empty) from `ItemsRepository` rows, and `GetItem`. Items come from an
  `ItemSource` trait. The stock `DbItems` reads rows by id on first use and keeps the ones found (unknown ids, which clients choose, are not kept); a failed
  items query at zone-in fails the inventory load (no inventory saves), never reads as a missing item. (Shortcut:
  the C++ maps all ~345k items from shared memory. A shared-memory `ItemSource` over the
  `crates/tools` layout can replace `DbItems` without other changes.)
- **common/item_instance.cpp** (`item_instance.rs`): the instance (charges, price, colour,
  attunement, merchant fields, serial number with the `guids` set, exp/scaling flag, ornaments,
  recast timestamp, evolving details, contents, custom data), the constructors, `Clone`,
  `IsStackable/Charged/Expendable/Weapon/Ammo`, `IsEquipable(race,class)`, `IsEquipable(slot)`,
  `IsAugmentable`, `AvailableWearSlot`, `AvailableAugmentSlot`, `IsAugmentSlotAvailable`,
  contents (`GetItem/PutItem/PopItem/DeleteItem/Clear/ClearByFlags/FirstOpenSlot/
  GetTotalItemCount/IsNoneEmptyContainer`), augments (`GetAugment/GetAugmentItemID/PutAugment/
  RemoveAugment/IsAugmented/GetAugmentIDs/ContainsAugmentByID/GetAugmentEvolveUniqueID`),
  `Get/SetCustomDataString`, `IsSlotAllowed`, `IsDroppable`, `GetOrnamentHeroModel`,
  `SetEvolveEquipped` (the flag and the evolve timer). `SharedDatabase::CreateBaseItem` is
  `ItemInstance::create_base`. Not ported:
  - `ScaleItem`, the scaled ItemData copy of charm items. Only stats differ, and the RoF2
    serialiser sends the unscaled item.
  - item timers and the evolve timer.
  - `UpdateOrnamentationInfo`/`IsOrnamentationAugment` and `CanTransform`.
  - the `GetItem*` stat totals (stats are not ported), `RemoveTaskDeliveredItems` and
    `TransferOwnership`.
- **common/inventory_profile.cpp** (`inventory_profile.rs`) and the RoF2 inventory lookup of
  **common/eq_limits.cpp** (`DynamicLookup(RoF2, gm)` from World:ExpansionSettings and
  World:UseClientBasedExpansionSettings): `GetItem`, `PutItem`, `PushCursor`, `GetCursorItem`,
  `SwapItem` (with its fail states), `DeleteItem`, `CheckNoDrop`, `PopItem`, `HasSpaceForItem`,
  `HasItem`, `HasItemByUse`, `HasItemByLoreGroup`, `HasEvolvingItem`, `HasItemEquippedByID`,
  `FindFreeSlot`, `FindFreeSlotForTradeItem`, `FindFirstFreeSlotThatFitsItem(WithStacking)`,
  `CalcSlotId` (both), `CalcBagIdx`, `CalcSlotFromMaterial`, `CalcMaterialFromSlot`,
  `CanItemFitInContainer`, `SupportsContainers`, `GetAugmentIDsBySlotID`, `FindBrightestLightType`,
  `SetGMInventory`, `PushItem`. Not ported (no callers here yet): `GetSlotByItemInst`,
  `SupportsClickCasting`, `SupportsPotionBeltCasting`, `CountItemEquippedByID`,
  `(Has|Count)AugmentEquippedByID`, `Set/GetCustomItemData`, `GetItemStatValue`.
- **common/shareddb.cpp, inventory** (`inventory_db.rs`): `GetInventory`, `GetSharedBank`,
  `SaveInventory`, `UpdateInventorySlot`, `UpdateSharedBankSlot`, `DeleteInventorySlot`,
  `DeleteSharedBankSlot`, `SaveCursor`, `VerifyInventory`, `GetItemRecastTimestamps`,
  `ClearOldRecastTimestamps` and `GetAccountIDByChar`; from zonedb.cpp, `NoRentExpired` and
  `SaveCharacterInvSnapshot`. `GetInventory` covers the client-version/expansion checks, charges,
  attunement, colour, ornaments, recast timestamps, augments, cursor bag rows going to the cursor
  queue, and the guid rewrite `ReplaceMany`.
- **zone/inventory.cpp, client_process.cpp, client_packet.cpp** (`inventory.rs`):
  - The zone-in load and send of `Handle_Connect_OP_ZoneEntry`: `ClearOldRecastTimestamps`, the
    `SetGMInventory` switches, `GetInventory`, then `BulkSendInventoryItems` (with the linkdead-trade
    return, `RemoveNoRent`, `RemoveDuplicateLore` and `MoveSlotNotAllowed`), then the queued cursor
    items as limbo `OP_ItemPacket`s. A character with no rows gets no `OP_CharInventory` at all, as
    in the C++.
  - The handlers: `Handle_OP_MoveItem` (inside a transaction, as `TransactionBegin/Commit`),
    `Handle_OP_DeleteItem` and `Handle_OP_ItemLinkResponse`.
  - `SwapItem`: slot validation, the "summon" no-op, destroy from the cursor, the banker distance
    check, the stack count check, the recursive no-source swap, the shared bank `VerifyInventory`,
    the WorldKick for no-drop into the shared bank, trade slots with no partner, stacking,
    splitting, whole-stack moves, attuning on equip, the race/class/deity/level fail messages, and
    the saves of step 7.
  - `SwapItemResync` (the copper coin token, then a resend or OP_DeleteItem) and
    `DeleteItemInInventory` (OP_DeleteItem / OP_DeleteCharge / OP_MoveItem replies, one per
    quantity).
  - `SummonItem`: all the augment checks and messages with RoF2 item links, recast timestamps,
    attune, ornaments, and the equip-slot fallback to the cursor.
  - `PushItemOnCursor`, `PutItemInInventory`, `SendItemPacket` (OP_ItemPacket /
    OP_ItemLinkResponse), `SendCursorBuffer`, `CheckLoreConflict`, `IsValidSlot`, `IsBankSlot`,
    `IsAugmentRestricted`, `CanTradeFVNoDropItem`, `SharedDatabase::CreateItemLink`, and the
    inventory snapshot of `Save` and of the client tic.
  - Item packets carry the instance pointers the RoF2 encoder resolves. Each client keeps the
    `eq_rof2::ItemInstance` views of its queued item packets until they are encoded.
- Not ported in those files (where it is part of a move, the move is still made and only the extra
  step is skipped):
  - quest events (EVENT_EQUIP_ITEM, EVENT_UNEQUIP_ITEM, EVENT_DESTROY_ITEM), player event logs
    (ITEM_DESTROY, ITEM_CREATION, POSSIBLE_HACK) and item discovery.
  - `ApplyWeaponsStance`, the auto-attack timer reset, the AFK timer and the casting kick of a move.
    (The item bonuses are ported, see "zone vitals"; `OP_WearChange` is ported, see "zone opcodes a real
    client sends while playing".)
  - the buyer checks (`CheckIfMovedItemIsPartOfBuyLines`) and the trader's satchel re-put for pre-RoF2 clients (a trader moving a satchel or what is in it ends trader mode, ported).
  - world containers (tradeskill objects): step 3 of `SwapItem` is ported (`world_containers.rs`): a move out of slots
    4000-4009 pops the item into the destination, a move in puts it (an empty slot, a stack topped up to the stack size, or a swap
    with what is there), with no container open the move goes on as before.
  - trades: ported (see "zone player to player trades"); a move into a trade slot with no trade partner leaves the item on
    the cursor and resends it (Fixed vs C++: the C++ summons a new item of the same id and deletes the cursor one, which
    loses a bag's contents and an item's augments).
  - `InterrogateInventory` and `DisenchantSummonedBags` (Inventory:TransformSummonedBags is logged).
  - the database rows of evolving items are ported (see "Evolving items" in the WP-F items section):
    rows are inserted at zone-in, on loot and pick-up, soft deleted on destroy and updated after a move.
  - Ported since the first slice, each in its own section: `DropItem` (see "zone doors, world objects and
    ground spawns"), `NukeItem`, bandoliers, dyes, `OP_MoveMultipleItems`, merchants, parcels, the alcohol part of
    `Handle_OP_DeleteItem` (see "zone item use") and `MoveItemCharges`, `PutLootInInventory` and
    `AutoPutLootInInventory` (see "NPC loot and corpses"). Not ported: `DecreaseByID` and the lazy bank
    load near a banker.
- `EntityList::GetClosestBanker`: the nearest class 40 NPC by X/Y distance, from the NPC list; with
  none in range a bank or shared-bank move kicks the client ("Inventory desync"), as in zone.exe.

Hooks for forks: a fork registers `item_data::register_hooks(Box<dyn ItemHooks>)` once at startup. Every
method defaults to the vanilla behaviour:
- `on_item_loaded(&self, row: &Items, item: &mut ItemData)` (default: nothing): adjust an item as it is loaded.
- `is_equipable(&self, item, race, class) -> bool` (default `ItemData::IsEquipable`).
- `equip_slots(&self, inst) -> u32` (default: the item's Slots).
- `on_swap(&self, inv, from, to, number) -> Option<bool>` (default None: the vanilla move).
- `ItemSource` (see above) and `Items::bankers` are the other extension points.

Kept C++ behaviour worth knowing:
- `SaveCursor` stores the cursor front at slot 33 and the queued items at 6011, 6012, ... Those are
  also the slots of the front bag's contents (`CalcSlotId(33, i)` = 6010 + i), so a bag with
  contents on the cursor and a cursor queue overlap in the table. On load, every 6010-6209 row
  becomes a separate cursor item.
- `GetInventory` returns false for a character with no inventory rows: no OP_CharInventory is sent
  and the shared bank is not read. It rewrites every row's `guid` with a new serial number.
- `SetOrnamentHeroModel(item->HerosForgeModel)` at load: the row's `ornament_hero_model` is ignored.
- `RemoveDuplicateLore` tests `(uint64)1 << slot_id` for every slot id up to 11409. The shift wraps
  at 64 on x86, so bag and bank slots whose `slot & 63` is above 33 are never checked.
- `HasItem`/`HasItemByUse`/`HasItemByLoreGroup` on the cursor walk the queue past non-bag items and
  stop at the first bag: the C++ `continue` skips the "only the visible cursor" break.
- `HasItemByLoreGroup` compares the signed lore group with the unsigned argument (lore group -1
  matches 4294967295).
- `IsSlotAllowed(slot)` for a negative slot tests bit `slot & 31` (an x86 shift).
- `InventoryProfile::SwapItem` into a bag slot whose parent is not a bag, or into a slot that can
  hold nothing (world slots, out-of-range ids that pass the checks), returns success and destroys
  the item (`MarkDirty`). `PutItem` does the same. `PutItem(slotCursor)` replaces the front and
  drops the next queued item; no client path reaches it with a queue.
- The default `World:ExpansionSettings` (16383) lacks the HoT bit, so with client-based settings
  off, general slots 9 and 10 are disabled for non-GMs. A GM inventory keeps them.
- `DeleteItemInInventory(slot, 0)` with an item left sends nothing. A stackable or charged item
  that is partly used sends one OP_DeleteItem/OP_DeleteCharge per charge removed.
- `GetSharedBank` deletes a shared bank row it cannot place (via `SaveInventory(char, nullptr,
  slot)`). Rows are placed in the order the database returns them (InnoDB primary key order).

Fixed vs C++ (crashes and data loss):
- `InventoryProfile::SwapItem` between a container and one of its own bag slots (including the
  cursor and 6010-6209) is refused with swapNotAllowed. The C++ destroys the bag or leaves a
  dangling pointer to its content (use-after-free).
- `InventoryProfile::DeleteItem(slotCursor, qty)` that leaves charges puts the item back without
  popping the next queued cursor item, which the C++ loses.
- `Client::SwapItem` from a world-container slot (4000-4009) with no container open is refused. The
  C++ swaps (destroying the destination item) and then dereferences the missing source item.
- A database error while loading the inventory blocks every inventory write for that client, and
  is logged. The C++ sees an empty inventory, and its later saves (`SaveCursor`, moves) overwrite
  the stored rows.
- The serial counter wraps instead of overflowing when it skips known guids near INT32_MAX.

Differences:
- A failed save query stops that save; the C++ logs it and goes on with the next statement.

Tests:
- `tests/inventory_oracle.rs`: 9,103 results from 300 scenarios match byte for byte, including
  every serial number. A C++ oracle recorded them (`harness/items`: the real upstream
  item_instance.cpp, inventory_profile.cpp, item_data.cpp and eq_limits.cpp, with stubs for
  logging, rules and the database). The generator avoids the C++ crash and data-loss cases fixed
  above. Per command: put 2,974, swap 1,483, dump 838, delete 692, cursor 644, pop 399, putaug 327,
  findtrade 187, hasspace 167, findfree 160, hasitem 153, calc 105, firstfit 103, haslore 94,
  nodrop 89, firstfitstack 84, augslot/light/custom 81 each, canfit/calc2 75 each, slotallowed 73,
  hasuse 72, equipable 66.
- Unit tests: the LoadItems row fill, race/class/deity bits, serials, CreateBaseItem charges, custom
  data, ClearByFlags, the RoF2 lookup, the fixed cases, item links, augment restrictions, the
  SwapItem stacking/level/banker/world-slot cases, and that a failed load never writes.
- With `EQEMU_SERVER_DIR` (scratch `zz_rustitems_*` tables, synthetic items):
  - `itest_items.rs` zones a character into rust-zone through a fake world and a fake RoF2 client.
    The character has a bag with contents, a stack, a weapon, a no-rent item, armour of another
    class, two cursor items and a bank item. The test checks OP_CharInventory and the limbo item
    packet, the no-rent deletion and the guid rewrite. It then equips, splits and re-stacks, tries
    the refused equip (fail message, resync packets), takes the bank item out with a banker near,
    destroys the cursor item, camps, zones in again, and compares every `inventory` row and the
    second OP_CharInventory.
  - A second test checks the rows SummonItem writes (the cursor queue at 33/6011, a bag in a
    general slot).

Least certain with a real client:
- whether the RoF2 client accepts the serialised items exactly as it does from zone.exe. The bytes
  come from eq-rof2's SerializeItem (oracle-tested against the C++ rof2.cpp), with serial numbers
  from this zone's counter.
- that no OP_CharInventory is sent for an empty character (the C++ does the same).
- the resync packets.
- bank moves next to a banker NPC (GetClosestBanker reads the NPC list; the itest spawns one).

### zone NPCs and spawning (`crates/zone`: spawn2.rs, spawngroup.rs, npc_types.rs, npc.rs, movement.rs, zone_npcs.rs) - live-tested 2026-11-29
- Live-tested 2026-11-29 (scripted real-client run, 15/15 checks): rust-zone with NPCs and real inventory in qeynos2: 177 NPC spawns, latin1 names, targeting, client currency/equipment/inventory = DB, camp, DB currency and 275 inventory rows unchanged, zone saved, re-entry. No crashes; only unhandled RoF2 opcodes were logged (such as OP_FloatListThing).
Ported from **vanilla upstream EQEmu** (github.com/EQEmu/EQEmu main 1d9cb5c, 2026-11-17); a fork's
differences go through `NpcHooks` (below). Combat, spells, NPC spell AI, loot and quests have their own sections.
What each C++ function became:

- **zone/zone.cpp**: in `Init`, after the zone cfg: the map, water map and pathfinder for
  `map_name` (`Map::LoadMapFile`, `WaterMap::LoadWaterMapfile`, `IPathfinder::Load`, from
  `server.directories.maps`), `LoadGrids`, `RespawnTimesRepository::ClearExpiredRespawnTimers`,
  `spawn_conditions.LoadSpawnConditions`, `LoadSpawnGroups` (Init fails when it fails, as in the
  C++), `PopulateZoneSpawnList`. In `Process`: `spawn_conditions.Process`, the 1 s `spawn2_timer`
  pass (a point whose Process returns false is removed), the 10 s `initgrids_timer` (then
  `LoadGrid` for every point), and `mMovementManager->Process()` last. `Depop`, `Repop(is_forced)`
  (with `ClearSpawnTimers`), `Despawn`, `SpawnConditionChanged`, `InstantGrids`.
- **zone/spawn2.cpp**: `Spawn2` (constructor with time left / disabled / triggered timer,
  `resetTimer`, `despawnTimer`, `Process` with every early return of the C++, `Reset`, `Depop`,
  `Repop`, `ForceDespawn`, `DeathReset` with `UpdateRespawnTime`, `LoadGrid`,
  `SpawnConditionChanged` for DoNothing/DoDepop/DoRepop/DoRepopIfReady/signals),
  `PopulateZoneSpawnList` (bulk npc_types load, respawn_times for the instance, spawn2 with the
  content filter, spawn2_disabled, the list built with `Insert` = newest first, each point
  processed as it is added), `SpawnConditionManager` (`Process`, `ExecEvent`,
  `UpdateSpawnEvent`, `UpdateSpawnCondition`, `LoadSpawnConditions` with the catch-up of events,
  `FindNearestEvent`, `SetCondition` local/world/remote, `ReloadEvent`, `GetCondition` for this
  zone, `Check`). World's `ServerOP_SpawnCondition` and `ServerOP_SpawnEvent` (worldserver.cpp).
- **zone/spawngroup.cpp**: `SpawnEntry`, `SpawnGroup::GetNPCType` (group and type limits, the
  min/max time window, the condition filter, the chance roll), `SpawnGroupList`,
  `LoadSpawnGroups` and `LoadSpawnGroupsByID` (the same SQL text, `Strings::ToInt/ToFloat` on
  the cells).
- **zone/zonedb.cpp** `LoadNPCTypesData` (single and bulk, the zone's `npctable` cache, the
  aggro/assist radius defaults, the armor tint and npc_types_tint rows, `NPC:DisableLastNames`),
  `UpdateRespawnTime`, `GetSpawnTimeLeft`; **waypoints.cpp** `GetRandomWaypointFromGrid`.
- **zone/npc.cpp** `NPC::NPC` (the fields the spawn packet and movement read: size defaults by
  race/gender incl. the lava dragon and wurm sizes, the Mob speeds, flymode from npc_types or
  Floating for boats, `RemoveNumbers` + `MakeNameUnique`, the AI_Init roambox defaults,
  `AI_Start`'s timers, `SendTo` and the guard spot), `LevelScale`'s level roll (level only),
  `FillSpawnStruct`, `Depop`, `SendPositionToClients`, `HandleRoambox`, `CanPathTo`,
  `GetEquipmentMaterial` (no items). **zone/mob.cpp** `FillSpawnStruct` (every field incl. the
  texture/equipment rules, hero's forge models, the destructible-object block when special
  ability 34 is set, cross-class trainers for the zone-in bulk), both `CreateSpawnPacket`s with
  `SetSpawnLastNameByClass`, `CreateDespawnPacket`, `MakeSpawnUpdate`, `GetAppearanceValue`,
  `SetAppearance` (its packet), `GetHPRatio`, `RandomTimer`, `GetGroundZ`, `FindDestGroundZ`,
  `GetZOffset`, `GetRaceGenderDefaultHeight` (common/races.cpp, generated by
  `tools/gen_race_heights.py`), `IsPlayerRace`, `IsBoat`. **mob_appearance.cpp**
  `GetHerosForgeModel`, `GetEquipmentColor` (no items).
- **zone/entity.cpp**: `AddNPC` (spawn queue, `SendPositionToClients`, spawned-in-water),
  `AddToSpawnQueue`/`CheckSpawnQueue` (50 ms, `OP_NewSpawn` + guard-point appearance +
  `OP_Untargetable` + position), `MobProcess` for NPCs with the idle-zone rule (60 s settle,
  `path_when_zone_idle`), `RemoveNPC`/`RemoveMob` (`OP_DeleteSpawn`, id back to the pool, the
  limit record), `Depop`, `LimitAddNPC`, `LimitCheckType/Group/Name`, `MakeNameUnique`,
  `RemoveNumbers`, `GetFreeID` (NPC ids taken), and `SendZoneSpawnsBulk` now with the NPCs.
- **zone/waypoints.cpp**: `AI_SetRoambox`, `UpdateWaypoint`, `CalculateNewWaypoint` (all ten
  wander types), `GetClosestWaypoint(s)`, `SetWaypointPause`, `AssignWaypoints`, `WalkTo`,
  `RunTo`, `NavigateTo`, `RotateTo`, `StopNavigation`, `SendTo`, `GetFixedZ`, `FixZ`.
- **zone/mob_ai.cpp**: `AI_Process`'s idle branch for an NPC (think and movement timers,
  `time_until_can_move`), `AI_DoMovement` (roambox first, then grids incl. quest-control
  states and GridRandomPath's forced pause, then the guard point), `AI_SetupNextWaypoint`
  (one-way grids depop with or without the spawn timer).
- **zone/mob_movement_manager.cpp**: everything but the stats dump: the Rotate/MoveTo/FlyTo/
  SwimTo/TeleportTo/StopMoving/EvadeCombat commands (the C++ float/double mix kept, so positions
  are bit-identical), `NavigateTo` (0.5 s / cylinder / heading re-path rule), `RotateTo`,
  `Teleport`, `StopNavigation`, `UpdatePath` (no map: move + stop; ground with the navmesh,
  AdjustRoute, the "no valid path" teleport and stuck behaviors; underwater; boats; swim when
  in liquid with line of sight), `SendCommandToClients` (close/medium/long ranges from
  `Pathing:ShortMovementUpdateRange` and `Range:MobCloseScanDistance`, the last-seen-position
  skip), `FillCommandStruct`, both `FixHeading`s. **client.cpp** `CheckSendBulkNpcPositions`
  (60 s or a move of MobCloseScanDistance, from `Handle_OP_ClientUpdate`) and the
  `m_last_seen_mob_position` set at CompleteConnect.

**Hooks for forks** (`src/npc_hooks.rs`, `Server::npc_hooks: Arc<dyn NpcHooks>`, default `Vanilla`):
- `fn content_version(&self, rules: &Rules, version: u16) -> u16` - the instance version the zone's
  content is read with (spawn data, zone points, doors, ground spawns, objects, traps, merchant lists,
  NPC scaling). Default: unchanged.
- `fn spawn2_row(&self, rules: &Rules, version: u16, row: &mut Spawn2Row, enabled: &mut bool)` -
  each spawn2 row before its point is built. Default: nothing.
- `fn after_populate<'a>(&'a self, s: &'a mut Server) -> HookFuture<'a>` - after
  PopulateZoneSpawnList's normal load. Default: nothing.

Not ported here (the first slice's list, kept for what is still true; factions, merchants, NPC spells, quest
`AddItem`/`SummonItem`, emote-free quest events, fear, flee, leash, NPCs opening doors, proximities, buff
ticks, the NPC aggro scan and `#repop` have been ported since, see their sections): **npc_scale_manager
(`ScaleNPC`): an npc_types row with hp 0 spawns with curHp 0 here, the C++ fills its HP from
npc_scale_global_base (100%)**, LevelScale's HP/damage/stat scaling (the level roll is ported), special abilities other than the combat ones (see the combat slices), pets owned by
NPCs (client pets: see "zone pets"), mercs, bots, the zone controller NPC (`Zone:UseZoneController`),
follow,
the client idle/AFK state (`IsIdle` is never true here), the remote branch of
`GetCondition`, the UpdatePath fly-to-target branch (no targets), the `NPC::NPC` removal of an existing
mob with the same name, MovementStats/`DumpStats`.

Kept C++ behavior worth knowing:
- `LoadNPCTypesData`: a type already cached stops a load there (returns nothing), so a bulk
  load after a type was cached loses the rest of the zone's types until they load one by one.
- `Spawn2::Process` reloads a missing group (`LoadSpawnGroupsByID`) only when a *copy* of the
  initgrids timer says it fired: in practice only on the frame the 10 s timer elapses.
- PopulateZoneSpawnList logs "Loaded [n] spawn2 entries" with the respawn timer count.
- `resetTimer` with a variance larger than the respawn time: the uint32 range wraps below 0
  and a negative roll becomes a huge timer (the 100 ms floor does not catch it).
- `SetWaypointPause` pause type 0: `pause - roll / 2` (the `/ 2` binds to the roll).
- `CalculateNewWaypoint` GridRandom/GridCenterPoint with an empty list: `Waypoints.size() - 1`
  wraps (Int(0, -1), then cur_wp 1).
- `LoadSpawnConditions` writes spawn_condition_values at boot when an event resets a condition,
  `spawn_conditions[id]` inserts a default condition for an unknown id, and a Repop appends
  the zone's events again (the list is not cleared).
- spawn_condition_values.value is uint8: `UpdateSpawnCondition` truncates the int16.
- `HandleStuckBehavior` switches on the raw stuck_behavior: an out-of-range value pushes nothing.
- `ForceDespawn` with a despawn value other than 1-4 restarts the timer at 100000 ms.
- `MakeNameUnique` matches names case-insensitively and a suffix like "1.5" counts as 0
  (Strings::ToInt fails, returns 0).
- `SendCommandToClients` skips a client that already saw the mob at that position only when
  the animation is 0.
- `AddNPC` sends the NPC's position (OP_ClientUpdate) before its OP_NewSpawn (queued 50 ms).
- Zone-in: NPCs within 600 units go in OP_ZoneSpawns via FillSpawnStruct (no class last name,
  cross-class trainer class), farther ones as OP_NewSpawn via CreateSpawnPacket (class last
  name, no cross-class) once connected.

Fixed vs C++ (crashes, hangs, out-of-bounds reads):
- `MakeNameUnique` ignores a numeric suffix outside 0..299 (the C++ indexes `used[300]` with it).
- `ForceDespawn` on a point whose spawn group is gone does nothing (the C++ dereferences null).
- `UpdateWaypoint` with a negative index, `GridRandomCenterPoint` with cur_wp out of range and
  `GridRandomPath`'s forced pause read past `Waypoints`; GridRandomPath with no candidate loops
  forever (`while (patrol == cur_wp)` over an empty list): these keep the current target.
- Spawn event `ActionDivide` by 0 keeps the value (integer division by zero in the C++).
- MobProcess casts every mob, clients included, to NPC to read `respawn2` (undefined
  behavior); here only NPCs are read.

Differences: `mob_list`/`npc_list` are std::unordered_map in the C++ (implementation-defined
order); here entities are walked in id order (zone-in spawn order, NPC process order), and
clients are processed before NPCs in a frame (the C++ interleaves them). The movement manager
walks mobs in `std::map<Mob*>` pointer order in the C++, id order here, and sends to clients in
id order (the C++ uses AddClient order). `frame_time` comes from a monotonic clock
(system_clock in the C++). `zone->random` is std::mt19937 in the C++ and rand's StdRng here:
same ranges, different sequences.

Tests: unit tests pinned to the C++ source (spawn group roll, limits and time windows, row
parsing, npc_types fields and tints, spawn struct fields, names, speeds, flymode, condition and
event logic, respawn time math, movement steps, waypoint pauses); **oracles** (`oracle/build.sh`,
MSVC, from the upstream sources, vectors in `oracle/vectors/`): `spawngroup.txt` - the real
`spawngroup.cpp` (4,000 GetNPCType calls with scripted rolls, limits and hours; the
LoadSpawnGroups/ByID SQL and parsed rows); `movement.txt` - the real `mob_movement_manager.cpp`
with `position.cpp` (600 scenarios of NavigateTo/RotateTo/StopNavigation/Teleport/Process with
varied frame times and 0-3 clients: every position bit-identical, 2,285 OP_ClientUpdate packets
byte-identical; 400 FixHeading pairs); `waypoints.txt` - functions extracted verbatim from
waypoints.cpp, entity.cpp, eqtime.cpp, spawn2.cpp and strings.cpp (3,891 CalculateNewWaypoint,
600 SetWaypointPause, 1,363 AssignWaypoints, 1,500 Spawn2 timer, 800 MakeNameUnique, 1,500
EQTime cases; the C++ inputs that hang or read out of bounds are not generated): 14,659
vectors in all. The movement oracle runs without a map (FixZ is then a no-op in the C++). Re-verified against upstream 1d9cb5c7 (2026-11): the NPC oracles (`oracle/build.sh`) and the item oracle (`harness/items`) were rebuilt from the upstream checkout and reproduced the committed vectors byte for byte (no diffs).
Integration (`itest_npcs.rs`, with `EQEMU_SERVER_DIR`): felwitheb (zone 62) from
`zz_rustnpcs_*` copies of its spawn2/spawngroup/spawnentry/npc_types/grid rows, a fake world
and a fake RoF2 client: the client gets the NPCs in OP_ZoneSpawns with MakeNameUnique names; a
point changed to despawn 3 with a 2 s respawn despawns (OP_DeleteSpawn), writes its
respawn_times row and respawns (OP_NewSpawn, new entity id); a roambox NPC walks (OP_ClientUpdate,
animation = walk speed 18) on the navmesh; a grid NPC starts walking after the 10 s delayed grid
load (turn update then walk updates). The DB tests in this crate now use the `zz_rustnpcs_`
prefix and BOOT_TABLES copies the (empty) spawn tables, because Zone::Init reads them.

Least certain with a real client: hp-0 NPCs showing 0% HP (ScaleNPC is ported since 2026-12-03); whether the
client accepts NPC spawns with no equipment items for player-race NPCs (texture fields only);
the OP_ClientUpdate rate and animation values while walking (pinned to the C++, not watched in a
client); RoF2 OP_ZoneSpawns for many NPCs (one OP_ZoneEntry per spawn via eq-rof2).

Findable NPCs (2026-12-02, bug: merchants, parcel merchants and bankers showed plain red names instead of gold / purple on the
RoF2 client). Root cause: the RoF2 client colours the names of findable NPCs (class and findable flag from npc_types) from the
find list, not from the spawn packet, and the zone never sent `OP_SendFindableNPCs`; the Spawn_Struct and the RoF2 spawn encoder
were already byte-identical to upstream (diff_cpp: spawns identical, `OP_SendFindableNPCs` C++ 93 vs Rust 0). Now ported
(`zone_npcs.rs` `findable_packet`, `update_findable_npc_state`, `send_findable_npc_list`): `EntityList::SendFindableNPCList` to a
client at zone-in, `UpdateFindableNPCState` add on `AddNPC`, remove on NPC death and on `Zone::Depop`. diff_cpp now asserts the
packet is sent and the counts agree (within the spawn-group RNG picks). Every special kind (guild banker, adventure merchant,
tribute master, guildmasters, LDoN merchants) goes through the same `findable` flag.

### Zone combat, first slice (`crates/zone`)

Ported from upstream EQEmu 1d9cb5c. The slice covers ordinary melee between a connected
RoF2 client and an unowned NPC, and solo kill credit.

| C++ source | Rust coverage |
|---|---|
| `client_packet.cpp` — `Handle_OP_AutoAttack`, `Handle_OP_TargetMouse`, `Handle_OP_TargetCommand`, `Handle_OP_SpawnAppearance` | Four-byte attack toggle, target selection and command echo or rejection, and combat-relevant standing/sitting state. Target buffs and assist roles are in the XTarget and group role sections, autofire and ranged attacks in the second slice and the WP-E opcodes. |
| `client_process.cpp` — `Client::Process` melee and dead-timer branches, `attack.cpp` — `Client::SetAttackTimer`, `DoAttackRounds`, `NPC::SetAttackTimer`, `DoMainHandAttackRounds`, `DoOffHandAttackRounds` | Haste-adjusted main and offhand delays, inventory weapon checks, ordinary double/triple and dual-wield rounds, equipment-triggered delay refresh, and five-second cleanup after client death. The client rechecks dual-wield eligibility each tick. The NPC currently starts its attack timers when it first reaches melee range. Spell and AA bonuses, procs, skill gains and special attack rounds are ported later (see the second and third slices and the spell effect slices). |
| `aggro.cpp` — `CombatRange`, `CheckLosFN`, `CheckWillAggro`, `mob.cpp` — `IsFacingMob`, `client.cpp` — `ClientToNpcAggroProcess` | Size-based reach with the vertical LoS check (a fleeing, not blind target triples the reach), vanilla no-map LoS fallback, client facing, and timed NPC-to-client faction aggro using loaded faction and character standing rows. Social assists and NPC-to-NPC scans are in "Zone NPC AI, slice 2"; the underwater-only NPC rule and invisibility checks are still not ported. |
| `attack.cpp` — `Mob::Attack`, `NPC::Attack`, `DoAttack`, `DoDamageCaps`, `GetHandToHandDamage`, `GetHandToHandDelay`, `GetWeaponDamageBonus`, `CommonOutgoingHitSuccess`, `CommonDamage` | Ordinary fist and equipped melee attacks, base damage and swing hate, primary weapon bonus, and the existing `eq-formulas::Formulas` avoidance, hit chance, AC, mitigation, damage-table and critical routines. `OP_Animation` and `OP_Damage` use eq-rof2 structs. Animation uses the upstream 100 ms throttle and animation range. Nearby damage recipients are measured from the defender. Spell effects, shields and runes are ported (spell slices); elemental damage, push and the full item and AA bonus aggregation are still deferred. |
| `hate_list.cpp` — `AddEntToHateList`, `RemoveEntFromHateList`, `GetHateTop`, `GetDamageTopOnHateList`, `attack.cpp` — `AddToHateList` | ID-based entries, initial and per-swing hate, HP-capped damage credit, client-only smart hate modifiers, and stale-target cleanup. Group and raid credit are ported (group and raid XP, loot rights), hate expiry and out-of-range pruning are in the second slice; frenzy, hate modifiers from bonuses, tunnel vision, improved taunt and special target preferences are still deferred. |
| `mob_ai.cpp` — `Mob::AI_Process` engaged branch, `npc.cpp` — `NPC::Process`, `mob.cpp` — `SendHPUpdate` | NPC selects a client from hate, stops and turns in reach, or chases through the movement manager. Retaliation reports absolute HP to the client and percentage HP to targeters. The slice sends updates after damage. The full HP timer cadence and recipient list are deferred. Flee and spell AI are ported (NPC AI slice 2, NPC spellcasting); NPC regeneration is not (summon, leash, tether, enrage, flurry and rampage are in the second slice). |
| `attack.cpp` — `NPC::Death`, `spawn2.cpp` — `Spawn2::DeathReset`, `corpse.cpp` — `Corpse::Corpse`, `FillSpawnStruct` | `OP_Death`, respawn record and timer, and an NPC corpse on the dead spawn's ID with the client rename workaround. The corpse appears to clients zoning in before it decays. Death releases spawn limits and clears per-client position caches through the same cleanup as despawn while retaining the corpse ID. The corpse now holds the NPC's loot and coin (see "NPC loot and corpses"); kill quests (EVENT_DEATH) and faction changes are ported (see the quest and NPC AI sections). |
| `exp.cpp` — `GetExperienceForKill`, `CalculateExp`, `AddEXP`, `SetEXP` | Solo kill XP uses the top damage dealer, con, zone and character experience rules, then sends `OP_ExpUpdate` and saves `character_data`. Group kill XP split (`Group::SplitExp`) divides experience across in-zone group members proportional to level with group bonuses. AA uses standard or normalized formulas, optional modern scaling, kill and unused-point limits, point conversion and `OP_AAExpUpdate`. XP is banked across level thresholds and applies `SetLevel`. AA advancement and the gain messages and events are ported (see "Zone alternate advancement"); localized XP gain messages and level-based and per-character zone modifiers are deferred. |
| `attack.cpp` — `Client::Death`, `zoning.cpp` — `GoToDeath` | Non-hover path with logout, `OP_BecomeCorpse`, `OP_Death`, experience loss, the player corpse, bind transfer, HP/position save and hate removal; the hover window with `Character:RespawnFromHover` (see "Player death, corpses, consent, drag, resurrection"). Signed combat HP survives through -10 and death begins at -11. The dead mob uses the upstream -500 sentinel. The bind packet sends zero coordinates, while the zone saves the bind position immediately. A missing bind ends with timed disconnect. Player corpses, hover/rez, XP loss and item/currency loss are ported ("Player death, corpses, consent, drag, resurrection"); DelayDeath bonuses are deferred. |

Kept C++ quirks include the strict facing wrap thresholds near 0/512, the reach reduction
for very large hit boxes, the first-entry tie in ordinary hate selection, and the last-entry
tie in solo damage credit. The swing resolver keeps zero-base NPC attacks in the formula path,
as upstream does even when the NPC's configured minimum and maximum match. Rust checks NPC
skill IDs before indexing formula arrays and bounds classic riposte chains. Counters resolve
before the suspended swing's damage notification. Main, double and triple attacks consume
their rolls before the off-hand check, including the same-delay dual-wield animation roll.
Direct NPC swings hit GM-flagged clients normally. Explicit invulnerability produces a
swing with damage code -5. Stale entity IDs are cleared before reuse.

Rear-hit stun, bane immunity exceptions, localized target rejection and the full melee push path remain deferred; procs are ported (third slice and "Zone spells, slice 3"). Combat builds formula snapshots on demand,
including equipment stats for smart aggro, so the per-tick cost at high population is unmeasured.

Unit tests cover reach/facing, swing outcomes, hate and damage ranking, death packet fields,
NPC limit and position-cache cleanup, client HP from 0 through -11, riposte ordering, GM
invulnerability, AA point conversion, and XP crossing a level threshold with the current level held. The database-backed fake RoF2 test in `itest_combat.rs`
uses only `zz_<pid>_` tables for writes. It starts auto-attack on a neutral NPC, asserts positive
`OP_Damage` from that NPC and decreasing client HP, then verifies the kill and corpse packets,
`OP_ExpUpdate`, saved XP, and the respawn timer. Live UAT of combat passed (2026-11-30, see the summary at the top); a C++ combat oracle was not written (the eq-bot diff harness compares combat with the C++ zone).

### Zone combat, second slice (`crates/zone`, `special_attacks.rs`)

Ported from upstream EQEmu 1d9cb5c, written against entity ids (a client, an NPC or a pet: `Server::fighter(id)`
builds the formula snapshot, `combat_body`, `deliver_hit` and `check_increase_skill` work for either), on top of the
first slice's `single_swing`/`resolve` swing resolver.

| C++ source | Rust coverage |
|---|---|
| `special_attacks.cpp` — `Mob::GetBaseSkillDamage`, `DoSpecialAttackDamage`, `Client::OPCombatAbility`, `MonkSpecialAttack`, `TryBackstab`, `RogueBackstab`; `client_packet.cpp` — `Handle_OP_CombatAbility` | `OP_CombatAbility` with the upstream checks (skill cap, target id, range, stun, casting except bards, `pTimerCombatAbility`, RoF2 tiger claw on its own timer) and reuse times. Bash (shield or two-hander, the slam race bypass), frenzy (berserker extra rounds), kick (warrior, ranger, monk, beastlord, berserker, `ExtraAllowedKickClassesBitmask`), the monk special attacks, rogue backstab (behind a target only, piercing primary, double backstab at `DoubleBackstabLevelRequirement`; a frontal stab is an ordinary swing). Damage goes through `resolve` (avoidance, hit chance, mitigation, damage table, crits); a riposted special attack gets the defender's counter first, as `DoAttack -> DoRiposte`. `OP_Damage` types follow `SkillDamageTypes` (the table only covers skills 0..=77, everything else reports hand to hand), `OP_Animation` is throttled by the 100 ms animation timer. |
| `special_attacks.cpp` — `Client::RangedAttack`, `ThrowingAttack`, `DoArcheryAttackDmg`, `DoThrowingAttackDmg`, `GetRangeDistTargetSizeMod`; `NPC::RangedAttack`, `DoRangedAttackDmg` | Archery and throwing through `OP_CombatAbility` with `m_atk = 11`: bow and arrow type checks, range from the items plus the size mod, `MinRangedAttackDist`, the single-ammo restock from a quiver then the personal inventory, ammo consumption (`ArcheryConsumesAmmo`, `ThrowingConsumesAmmo`) through `delete_item_in_inventory`, a shot delay timer from the weapon delay, weapon plus ammo damage (`GetWeaponDamage` with bane, magical and melee-immunity rules). NPCs with the ranged attack special ability shoot from out of melee reach (attack count, min and max range, chance and damage modifier parameters, `ArcheryNPCMultiplier`). Damage lands at once (the `ProjectileDmgOnImpact` off path). |
| `client.cpp` — `Client::CheckIncreaseSkill`; `attack.cpp` skill-up calls | The chance formula (`SkillUpMaximumChancePercentage`, `SkillUpMinimumChancePercentage`, `SkillUpModifier`), the cap check, no skill-up against gray, aggro-immune or client targets. Called for the ability skills, the weapon skill and Offense on every client swing (-15), Defense when a hit lands on a client, Riposte, Block, Parry and Dodge through the `avoid_damage` callback (-10), Hide, Sneak, Taunt, Archery and Throwing. The new value is sent with `OP_SkillUpdate` and written to `character_skills` at the end of the swing (`flush_skill_saves`). |
| `special_attacks.cpp` — `Mob::Taunt`; `client_packet.cpp` — `Handle_OP_Taunt`, `Handle_OP_Hide`, `Handle_OP_Sneak` | Taunt (modern and classic systems, `TauntOverLevel`, taunt immunity, distance and no-combat-zone checks, its reuse timer) for clients and NPC callers. Hide and sneak: the skill roll, reuse timers, appearance packets, the rogue messages, skill-ups; rogue evade is in the third slice; shroud of stealth and breaking stealth from combat are not ported. |
| `mob_ai.cpp` — `Mob::Flurry`, `Rampage`, `AreaRampage`, `AddRampage`, `StartEnrage`, `ProcessEnrage`; `attack.cpp` — `DoMainHandAttackRounds`, `DoOffHandAttackRounds`, `ProcessAttackRounds`, the rampage damage modifier; `hate_list.cpp` — `AreaRampage` | NPC special abilities from `special_abilities`: flurry (chance, hits, damage percent and flat), rampage with its rampage list (filled by every hate add, hits the listed mobs within `NPC_RAMPAGE_RANGE2`, `RampageHitsTarget`, `DefaultRampageTargets`, `MaxRampageTargets`, the damage modifier and flat damage parameters, `OP_Damage` special 2), area rampage (hate list members inside the reach box scaled by `AERampageMaxDistance` or the range percent parameter, the tank only when alone, special 1), one special per round, triple and quadruple attack and the non-live round rules moved to `npc_main_hand_rounds` (pets no longer triple, as upstream), enrage (hp threshold, duration and cooldown parameters, `LiveLikeEnrage`, an enraged NPC ripostes every frontal attack), the flurry, rampage and enrage messages to the clients within 200. |
| `mob.cpp` — `Mob::HateSummon`; `mob_ai.cpp` — the tether and leash block of `AI_Process`, `hate_list_cleanup_timer`; `hate_list.cpp` — `RemoveStaleEntries`; `special_attacks.cpp` — `NPC::DoClassAttacks` | Summon (level 1 moves the client next to the NPC through `move_pc`, level 2 moves the NPC; hp threshold, timer and the NPC's line), tether (back to the spawn point) and leash (spawn point, full HP, buffs faded, hate wiped), the 6 s hate cleanup that drops entries untouched for 10 minutes or out of `npc_aggro_max_dist` on two checks in a row (the NPC leaves combat when the list empties), and the NPC class attacks on `classattack_timer` (rogue backstab, monk specials by level, warrior kick or bash, berserker frenzy, ranger and beastlord kick, cleric, shadow knight and paladin bash, `NPCBashKickLevel`). |

Kept C++ quirks: `OPCombatAbility` computes the haste modifier as `10000 / (100 + GetHaste())` while `GetHaste()` is
100-based, so every combat ability reuse time is halved at no haste. An NPC's `DoClassAttacks` default reuse is `TauntReuseTime * 1000` for classes without an attack.
The ability reuse timers are not persisted (`p_timers` in C++ survive a camp).

Not ported (still deferred): the NPC pet taunt, Master Wu (`DoubleSpecialAttack`),
`SkillReuseTime`, `ConsumeProjectile` (Endless Quiver) and `DoubleRangedAttack` bonuses (the spell/item/AA bonus structs do not carry
them), `ProjectileDmgOnImpact` and the arrow/item animation, ranged and special attack procs and `TryCastOnSkillUse`, elemental weapon
damage, `CanFacestab`, armor penetration and crit options of the NPC special ability
parameters, `AddToHateList` side effects beyond hate and damage (assist calls, XTargets), the EVENT_USE_SKILL/EVENT_SKILL_UP quest
events (PvP damage rules are in "PvP"). Feign death, disarm, rogue evade, mend, bind wound, harm touch and lay on hands are in 'Zone combat, third slice'.

Unit tests (`special_attacks.rs`) cover the base damage formulas against the C++ expressions, the size mod and skill-up chance,
each ability (kick, bash, frenzy, monk specials with their own timer, backstab behind and in front, taunt), archery (range, too close,
ammo consumption and the shot timer, the quiver restock, a kill), throwing, the NPC ranged attack, flurry, rampage (list order, one entry
per id, packet marker), area rampage, enrage, hate ageing, leash and tether, summon, the NPC class attacks and the rampage list
scrub on removal. `itest_combat2.rs` runs a fake RoF2 client against a database-backed zone (`zz_` tables only): a kick over
`OP_CombatAbility` (damage type, skill-up saved to `character_skills`, the reuse refusal) and a flurrying NPC.

### Zone spells, first slice (`crates/zone`)

Ported from upstream EQEmu 1d9cb5c. The slice covers ordinary memorized RoF2 spells
cast by clients on themselves, other clients for beneficial spells, and ordinary NPCs for
detrimental spells. Zone startup reads `spells_new`, the source of the shared-memory file.

| C++ source | Rust coverage |
|---|---|
| `client_packet.cpp` — `Handle_OP_CastSpell`; `spells.cpp` — `CastSpell`, `DoCastSpell`, `CheckFizzle`, `SpellProcess`, `CastedSpellFinished`, `InterruptSpell` | Memorized gem and class/level checks, mana and single-stack reagents, fizzle, cast and in-zone recovery/recast timers, channeling checks for movement and incoming melee damage, and `OP_BeginCast` / `OP_InterruptCast`. Uses the existing spell cost, cast time and specialization formulas. Bard songs are in slice 2c, item clicks in "zone item use" and AA casting in "Zone alternate advancement"; casting skill gains, special reagents, persistent recast timers and extra gem AA are still deferred. |
| `spells.cpp` — `SpellFinished`, `DetermineSpellTargets`, `SpellOnTarget`; `entity.cpp` — `AESpell` | Self, single, PB AE and targeted AE using range and line of sight with ordinary PvE eligibility. Uses formula resistance and partial direct damage. Group, directional and AE targets are in slice 2b and PvP in "PvP"; detailed spell hate, reflect, immunities outside the supported effects, combat and quest hooks, and full spell messages are still deferred. |
| `spell_effects.cpp` — `SpellEffect`; `attack.cpp` — `CommonDamage` | `OP_Action`, direct damage via `OP_Damage`, healing and HP updates, NPC spell hate and damage credit, and the existing spell-aware combat death path. Supports current HP and mana, one-time HP/mana changes, and basic stun. Focus, criticals, damage shields and runes are in slices 2d and 3; cast restrictions per effect and the effect types those sections list as not ported are still deferred. |
| `spells.cpp` — `AddBuff`, `CheckStackConflict`; `bonuses.cpp` — `ApplySpellsBonuses` | Level-based client long slots, RoF2 short slots, NPC long slots, same-spell refresh, same-position effect strength, independent ordinary NPC DoTs, and basic overwrite/block commands. Aggregates HP, mana, AC, ATK, primary stats and mana regen; root and movement speed feed movement. AA/item or spell slot increases, discipline slots and special stacking exceptions are deferred. |
| `spell_effects.cpp` — `BuffProcess`, `DoBuffTic`, `BuffFadeBySlot`; `attack.cpp` — `TryRootFadeByDamage` | Six-second HoT and DoT ticks, basic root-break rolls, suspended durations where supported, death fading for nonpersistent buffs, and RoF2 `OP_Buff` add and fade. Uses the existing duration and effect value formulas. Special fade triggers and root-break bonuses are deferred (focus is in slice 3). |
| `client_packet.cpp` — `Handle_OP_BlockedBuffs`, `Handle_OP_ClearBlockedBuffs`, `Handle_OP_RemoveBlockedBuffs`; `spdat.cpp` — `IsBeneficialSpell`, `IsGroupSpell`; `spells.cpp` — `SpellOnTarget` (the blocked-buff check) | `blocked_buffs.rs`: `Spells:EnableBlockedBuffs`; the client's list and its pet's list (`BTreeSet`, at most 20 entries), set with `Initialise`, added to, cleared and removed from; only valid, beneficial (`SpellData::is_beneficial`, the C++ rules for Cancel Magic, Calm/Dispel Sight/Memory Blur and group targets) spells without `no_block` are kept; the answers carry the list and the flags 0x54 / 0x5a. A spell on a client's list does not land on it, nor on its pet when the pet list holds it (`land_spell_with`, silently, as in the C++). The bot lists (`Bots:AllowBotBlockedBuffs`) are not ported. |
| `zonedb.cpp` — `LoadBuffs`, `SaveBuffs`; `client.cpp` — `SetMana`, `SendManaUpdatePacket`; `client_mods.cpp` — `CalcManaRegen` | Character buff rows round-trip on save and fill the RoF2 player profile. The basic mana tick includes meditation, starvation, legacy minimums, level bonuses and spell regen. Sends `OP_ManaChange`. Item mana regeneration is ported ("zone vitals"); AA mana regeneration, mount meditation and fast regen are deferred. |

Kept the upstream channeling distance calculation that can treat a move across the origin as
zero displacement. A timed buff still takes effect at zero ticks before it fades. Buff saves
use a transaction and are suppressed after a failed load. Entity references are cleared before
IDs can be reused. The current slice does not rebuild saved caster links or manage saved
charm and illusion effects. Client snare applies through the buff packet, while the server
applies speed changes to NPC movement.

Unit tests cover basic stacking, buff bonuses, DoT ticks and expiration, movement effects and
stun. The fake RoF2 test uses a loopback zone and `zz_<pid>_` scratch tables to check direct
damage and retaliation, a self-heal, and a HoT that saves, reloads into the profile, ticks,
and fades.

### NPC emotes (`crates/zone`: `npc_emotes.rs`) - upstream 1d9cb5c, unit-tested, live-tested 2026-12-03 (aggro and death lines of Crusader Zixo)

`Zone::LoadNPCEmotes` (the `npc_emotes` table at zone init), `NPC::GetNPCEmote` (one row of the emote id and event, at random when there are several) and `NPC::DoNPCEmote` are ported, with the types say, emote, shout and proximity (200 units, type 10, GENERIC_STRING) and the tokens `$mname $mracep $mrace $mclass $mclassp $name $class $classp $race $racep` (no target gives "foe", "class", "classes", "race", "races"). Events raised: on spawn (after EVENT_SPAWN), on despawn (`NPC::Depop`, before EVENT_DESPAWN), enter combat and leave combat (with the NPC's quest combat events), on death and after death (a corpse is made) with the killer as `$name`, the killer's killed-NPC emote (a pet's owner counts), and hailed (`Client::CheckEmoteHail`: a say that starts with "hail" to the target NPC in `Range:Say`, not engaged, not a pet).

Kept C++ quirks: the tokens are replaced one after another, so `$mclassp`, `$classp` and `$racep` come out as "Warriorp", "Warriorp", "Humanp" (the shorter token goes first); the killed-PC emote never fires (`Client::Death` passes the dead client's own emote id, 0).
Not ported: `DoQuestPause` on a hail (the NPC does not pause or face the player), the emote of a dying pet.

### AA and spell bonus consumers (WP-2; `crates/zone`: `bonus_consumers.rs`, `quest_spawn2.rs`, and the files named below) - unit-tested, not live-tested

The bonuses are read straight from the AA ranks of a client and the buffs of a mob (`aa_effects`, `buff_effects`, `bonus_sum_limit`, `bonus_max`: `aabonuses + spellbonuses`; the item bonuses are not computed in this port, as before). Consumers added where upstream reads them:

| Effect | Where | Notes |
|---|---|---|
| ReduceTradeskillFail 268, Salvage 331, TradeSkillMastery 263 | `tradeskills.rs` (`aa_chance`, the failure salvage rolls, `CanIncreaseTradeskill`) | per tradeskill by the effect's limit value; salvage rolls once per salvage count of the recipe, not for `tradeskill 75` or quest recipes |
| PetCriticalHit 218, PetMeleeMitigation 397, PetAvoidance 215 | `eq-formulas` `try_critical_hit` (`TryPetCriticalHit`), `pets.rs` `PetOwnerBonus`, `combat.rs` `npc_mob` | a client's pet crits only with the owner's chance (`Combat:PetBaseCritChance` + 218); the pet reads its owner's bonuses every 3 s and at spawn (the C++ reads them at every swing). Before this a pet never crit |
| PetShield 210 | `spell_effects.rs` | the pet shields its owner; kept C++ quirk: the shielder's mitigation is `limit_value` when `max_value` is set, else 50 |
| MitigateDamageShield 305 | `spell_mods.rs` `damage_shield` | an off-hand hit (`hit.hand` secondary) takes the attacker's `DSMitigationOffHand` off a damage shield; an AA value is made positive, a buff's negative base takes the spell's max value when that is positive |
| DoubleRiposte 223, GiveDoubleRiposte 224 | `combat.rs` `melee_swing` | the riposting mob rolls for a second counter; the "return special attack" form (224 with a limit value above 0) is not ported; the second counter is queued with the first (the C++ stops when the attacker died between them) |
| TripleBackstab 258, FrontalBackstabChance 252 (Seized Opportunity) | `special_attacks.rs` `try_backstab` | the triple stab only after a successful double attack roll, as in the C++; Chaotic Backstab (253) is not ported (it needs the backstab minimum damage of `CommonOutgoingHitSuccess`, which the port does not have) |
| DoubleRangedAttack 347 | `special_attacks.rs` `ranged_volley`, `throwing_volley` | the second shot skips the ranged timer and uses an arrow |

`eq.discord_send(webhook, message)` (every webhook of that name through `ServerOP_DiscordWebhookMessage`, a newline appended, none found is logged) and `eq.spawn_from_spawn2(id)` (spawns the NPC of that spawn point now, whatever its timer or enabled flag; not ported: the random waypoint of a `wp_spawns` group) are bound.

Still without a consumer (see `gap_WP2_20261203.md` of the work notes): DoubleSpecialAttack (the HeadShot, Assassinate, ArcheryDamageModifier and ShieldEquipDmgMod part is ported, see below); the bash and kick stun (StunBashChance, StunResist, FrontalStunResist), Sanctuary and ImmuneFleeing are ported (see below); Packrat, ForageAdditionalItems and ShieldDuration are ported (see below); still without a consumer: BaseMovementSpeed and the run speed cap (the zone does not compute a client's run speed), MysticalAttune, RootBreakChance, CastonFocusEffect and the rare effects (Confuse, TransferItem, MagicWeapon, IllusionOther, MasteryofPast, SetBreathLevel) are not started.
Combat bonus leftovers, slice 4 (WP-3): the item bonus pass (`bonuses.rs`) now also fills what `AddItemBonuses` does and the StatBonuses did not carry: `SkillDamageAmount` from `ExtraDmgSkill/ExtraDmgAmt` capped by `Character:ItemExtraDmgCap` (kept: an `ExtraDmgSkill` of "all skills" is -1 in an unsigned column, so the C++ branch for it never runs), the heroic resists (`HeroicMR`..`HeroicCorrup`) and the resist cap mods from items, and the stat bonuses mapping now hands the combat mob the item `DamageShield`, `SpellShield`, `MeleeMitigation`, `DoTShielding`, `HealAmt`, `SpellDmg`, `DSMitigation`, `ProcChance`, `StunResist`, heroic STR/STA/INT/WIS, the regens and `ManaRegen`. `MeleeMitigation` (item shielding) trims the attacker's flat damage in the resolver, as `CommonOutgoingHitSuccess` does. Packrat 221 (percent off the whole weight; AAs, buffs, worn effects), ForageAdditionalItems 313 (the second forage) and ShieldDuration 255 (the /shield ability) are consumed. Not ported: skill mods of items (`SkillModType/Value`, no consumer), the heroic bonuses beyond the ported ones. The rest (run speed 271/290, 327, 244, 407, `AdditiveWornBonuses`) is in the WP-4 paragraph below.
Combat bonus leftovers, WP-4 (`feat/combat-rest-2`): **Fixed (a real bug):** `has_shield_item` was never set, so a shield in the secondary slot added nothing to `ACSum`'s soft cap (the shield AC raises the cap: `softcap += shield_ac`); `client_mob` now sets it with the shield, and `shield` (shield block, shield bash damage, SE 349) was already set. Regression test `shield_in_secondary_adds_shield_ac_cpp`. Client run speed (`run_speed.rs`, `Mob::_GetRunSpeed`): base 28 (0.7) or `runspeed * 40`, GM speed 325, the larger of the buff/item speed and the AA `BaseMovementSpeed + movementspeed` (a snare below zero always wins, floor -85%), capped by `Character:BaseRunSpeedCap` + `IncreaseRunSpeedCap` (SE 290, spell, item and AA), 0 while rooted, stunned or mezzed. SE 271 and 290 fold into the spell, worn-item and AA bonuses (SE 3 also into the item and AA `movementspeed`). Its consumer is the warp check (`CheatManager::MovementCheck`), which used the float 0.7 before and now compares against the integer `GetRunspeed()` as C++ does (a test distance changed with it). The client itself computes its speed from its buffs, so no speed packet changes. Kept/not ported: the buff speed is the zone's single slow/fast value (C++ sums `spellbonuses.movementspeed`). A mounted client takes its mount NPC's base run speed with no modifier (a GM's 325 wins over the mount, as the C++ `else if`). `_GetWalkSpeed` is not ported: for a client only the movement engine and `SendStatsWindow` (not ported) read it. MysticalAttune 327 (AA only, as C++): adds buff slots, `current_buff_slots` (15 + bonus + level>70 + level>74, up to 42). RootBreakChance 244: the caster's AA + item + spell value is kept per (slot, spell) when a root lands (`Buffs::root_break`) and lowers `Spells:RootBreakFromSpells` when a spell breaks the root. CastonFocusEffect 407: a focus whose limits pass queues the named spell as a self cast (`fade_casts`, run on the next spell pass), not when it is the focused spell; kept C++: with `Spells:LiveLikeFocusEffects` the focus is read twice, so the spell is cast twice. `Spells:AdditiveBonusWornType`: worn effects of that worn type (2 = all) are collected with an `additive` flag and stack for SE 158, 169, 171..177, 364, 178 (adds the base value, as C++), 184, 200, 188, 232, and for 182, 266, 498, 499 (which also run the best-wins test after, as C++); SE 471 `Double_Melee_Round` (chance, damage mod; no consumer upstream either) adds and then takes the best-wins test. Deadly Strike (`TryCriticalHit`, a rogue's throwing crit from behind, level*12 in 1000) now tries `TryAssassinate` first (the field `assassinate_damage` it read was never filled). `CanFacestab`: an NPC that gets a primary weapon with damage from its loot (`AddLootDrop`) may backstab from the front (`Npc::can_facestab`; the `Combat:ClassicNPCBackstab` rule is read when it backstabs, not when it equips). The NPC stun from behind of `DoAttack`: an NPC of level 5+ that lands a hit on a moving client from behind rolls `Combat:StunChance`, then the frontal stun resist (SE 293) and the stun resist (SE 195) save the client with their messages, else 3 seconds; kept: it is read after the whole hit resolved with damage above 0 (C++ rolls right after the hit chance passed). `ProcessItemCaps`: the item HP, mana and endurance regen are capped when read (`Character:ItemHealthRegenCap`, `ItemManaRegenCap`, `ItemEnduranceRegenCap` + SE 317, 318, 489 from AAs, buffs and worn effects, times the regen multiplier; they were never capped before), and the item ATK cap now adds SE 341; kept/not ported: the Avatar (spell 2434) proc's ATK shuffle. Item `SkillMod`: the strongest raise and cut per skill is kept in the item bonuses (`skillmod`, no consumer upstream beyond the Lua getter).
Combat bonus leftovers, slice 2 and 3 (WP-3): `bash_stun.rs` is the bash/kick stun of `Mob::CommonDamage` (a melee hit with damage of skill Bash, or Kick by a warrior of `PCKickStunLevel` / `NPCKickStunLevel`): `StunBashChance` 231 for a client, frontal stun immunity by class and race (`FrontalStunImmunityClasses/Races`, the NPC flags, Oggok, only from the front), `SpecialAbility::StunImmunity`, the roll `> 98 || > 55 - bonus`, `FrontalStunResist` 293 then `StunResist` 195 (messages "You avoid the stunning blow." / "You shake off the stun effect!"), `Combat:StunDuration`, `Combat:ClientStunMessage`, and the failed roll's 80% interrupt of a cast (spells 859..=1023 excluded). SPA 195/231/293 now fold into the AA, spell and (StunResist) item bonuses. Not ported: the NPC-behind-a-moving-client stun of `Mob::DoAttack` (`Combat:StunChance`), `TwoHandBash` 226 (a C++ no-op). Sanctuary 312: the hate top pick gives a client under it score 1 and a divine aura, mezzed or feared client 0 (both lose to an ordinary entry), and it fades on a detrimental cast or a cast on someone else (C++ precedence kept: any detrimental cast ends it). ImmuneFleeing 342: `CheckFlee` skips the mob and `ProcessFlee` ends a flee that began earlier unless the mob is feared or blind. Kept C++ behavior: a stun-immune defender never reaches the interrupt roll (`can_stun` is false first).
Combat bonus leftovers, slice 1 (WP-3): `eq-formulas` `outgoing_archery_backstab` (the archery and backstab part of `CommonOutgoingHitSuccess`, called from the zone resolver): archery and non-berserker throwing damage halved (minimum 1), `ArcheryDamageModifier` 301, the ranger's 2x shot at `ArcheryBonusLevelRequirement` on a stationary NPC (`ArcheryBonusRequiresStationary`), `ArcheryBaseDamageBonus`, `TryHeadShot` (217/346, only on the shooter's target, humanoids unless `HeadshotOnlyHumanoids`), the backstab minimum damage by level (7, level, 1.5x above 50, 2x from 60; also the berserker frenzy minimum), `TryAssassinate` (439/345, level `AssassinateLevelRequirement`), Chaotic Stab (253: a frontal stab for the minimum, no double or triple; `Double_Backstab_Front` 473 can add a normal stab), `ShieldEquipDmgMod` 349 (primary hand base damage and hate with a shield). The messages (bow double damage, FATAL BOW SHOT, ASSASSINATES) are sent from `finish_special_hit`. The effects fold into the AA, spell and worn-effect bonuses like the C++ (`aa_bonuses.rs`, `spell_bonuses.rs`, negation included). Still not ported: the rogue throwing "Deadly Strike" assassinate inside `TryCriticalHit` (the damage input exists, the zone never fills it), `CanFacestab`, NPC ranged attackers do not fill the headshot/moving context, worn effects of items are used only through the existing worn-effect pass. Note: the zone never sets `Mob::has_shield_item`, so the shield AC of `ac_sum` is not added (pre-existing, not changed here).

### NPC loot and corpses (`crates/zone`: `loot.rs`, `corpse.rs`) - ported 2026-11-30
Ported from upstream EQEmu 1d9cb5c:
- `zone/loot.cpp` - `NPC::AddLootTable` (coin from mincash/maxcash/avgcoin, `Zone:GlobalLootMultiplier`,
  the probability gate per `loottable_entries` multiplier), `AddLootDropTable` (the droplimit 0 /
  mindrop 0 scan of every entry, else the weighted picks with the no-loot roll, mindrop, the
  droplimit-10 default over 100 entries and the extra rolls for `multiplier` > 1), `AddLootDrop`
  (equip-on-spawn: NoPet, empty slot first, AC then HP upgrades, the multi-slot last-better rule;
  worn items show in the spawn packet through `NPC::GetEquipmentMaterial`/`Mob::GetEquipmentMaterial`),
  `MeetsLootDropLevelRequirements`, `CheckTrivialMinMaxLevelDrop`. Every roll draws from
  `zone->random` in the C++ order (`ZoneRandom`, so tests script it).
- `zone/zone_loot.cpp` - `Zone::LoadLootTables` into a per-zone cache (`ZoneSpawns::loot`), with the
  content filter of the `loottable` row. The loot is rolled in `Spawn2::Process` after the guard
  point is set, as the C++ does.
- `zone/corpse.cpp` - `Corpse::Corpse(NPC*)` (the NPC's items and coin move to the corpse; decay from
  `NPC:Minor/MajorNPCCorpseDecayTime`, the `variables` `decaytime <min> <max>` rows, or
  `NPC:EmptyNPCCorpseDecayTime + 1000` when empty), `Process` (the `NPC:CorpseUnlockTimer` that
  lifts the looter list, decay, depop), `AllowPlayerLoot`/`CanPlayerLoot` (the killer's character
  for a solo kill; a group's or raid's rights follow "Zone raids" and the killer slots below), `MakeLootRequestPackets`, `LootCorpseItem`, `EndLoot`, `IsEmpty`.
- `zone/client_packet.cpp` - `OP_LootRequest`, `OP_LootItem`, `OP_EndLootRequest`. Opening a corpse
  takes the coin at once (`AddMoneyToPP`: `OP_MoneyUpdate`, saved to `character_currency`) and
  sends it back in `OP_MoneyOnCorpse` (response 1, 0x42, 0xef), then each item as an
  `ItemPacketLoot` in corpse slots 23.., the request echo and the Loot All reply (response 6). A
  GM (`pp.gm`) sees the items and the "contains" message (peek for status below 100, loot for 100+).
  Taking an item acks the request, puts the item on the cursor (or, with `auto_loot`, tries worn
  slots, stacks, then a free slot, then the cursor) and saves it. An emptied corpse is removed
  when the looter closes it.
- `zone/inventory.cpp` - `PutLootInInventory`, `AutoPutLootInInventory`, `TryStacking`,
  `MoveItemCharges`; `zone/client.cpp` - `AddMoneyToPP`.

Kept C++ quirks: a loottable whose entries name no lootdrop is not cached (no coin either); a
lootdrop holds one entry per item id (the first row wins); a probability of exactly 0 or 100 still
draws its gate roll; a probability above 100 always drops; the 10 ms loot cooldown ends a "Loot All"
sent twice in one frame; the unlock timer starts at death.

Not ported: quest `AddItem`/`RemoveItem`/
`EVENT_LOOT*`, task loot updates, NPC light from worn items, bow/arrow/two-hander/weapon flags and
player states of worn loot (`SetBowEquipped`, `SendAddPlayerState`, facestab), the NPC's own
`InventoryProfile` and `CalcBonuses` from worn loot, wear change packets when a worn item is taken
from a corpse or made trivial, `OP_ItemLinkText` (no RoF2 opcode), the
group/raid coin split and "has looted" messages, PVP loot (see 'PvP' below),
bag contents on NPC corpses, `LootCoin`, adventure/dynamic zone loot rules, and player event logs.
`AutoPutLootInInventory`'s equip step skips `SendWearChange` and the equip quest event. The
item link in "You have looted" has no augment ids (`CreateItemLink`).

The killer is the client that dealt the last hit, else the top-damage client (a solo kill is both).

Tests: unit tests script `ZoneRandom` for the coin, the gate, both drop paths, multipliers,
level limits, equip rules and trivial levels (`loot.rs`), plus decay, permission, money text and
corpse slot tests (`corpse.rs`). `itest_loot.rs` is a database-backed fake RoF2 client (scratch
`zz_<pid>_` tables): it kills an NPC with a known table, opens the corpse (coin 1p 2g 3s 4c, the
blade in corpse slot 23), checks `character_currency`, takes the blade (saved on cursor slot 33),
closes the corpse and sees `OP_DeleteSpawn`. Looting an NPC corpse was live-tested 2026-11-30 (see the summary at the top).

### zone NPC merchants (`crates/zone/src/merchant.rs`) - integration-tested with fake client; selling live-tested 2026-11-30 (buying failed live and was fixed, see "Live-test fixes, round 2")
Ported from **vanilla upstream EQEmu** (github.com/EQEmu/EQEmu main 1d9cb5c, 2026-11-17) `zone/client_packet.cpp`, `zone/zone.cpp`, and `zone/client.cpp`.
Covers merchant list management, shop sessions, price calculation, buying, selling, and temporary merchant inventory persistence.

| C++ source | Rust coverage |
|---|---|
| `client_packet.cpp` — `Handle_OP_ShopRequest` | Range check (`Range:Shop` rule, default 20.0), class 41 (merchant) check, NPC alive and valid, faction standing / greeting check (`Faction:GreetingProb`, `Merchant:GreetIndifferent`), session tracking on client, and bulk transmission of merchant inventory via `MerchantClick_Struct` and item packets. |
| `client.cpp` — `MerchantRejectMessage` | A merchant that refuses on faction (Dubious or worse) says a random speech by what weighs most: the race modifier (race speeches with the race number, or the non-standard race ones), the class modifier, the deity modifier, or your own standing / no faction (the deeds speeches), as `SayString` (string ids 1154-1171). Every early return of `Handle_OP_ShopRequest` (wrong size, no such NPC, not a merchant, out of range) is logged in the `Merchants` log category. |
| `client_packet.cpp` — `Handle_OP_ShopEnd` | Closes open merchant session, resets active merchant entity ID, and sends `OP_ShopEnd`. |
| `client_packet.cpp` — `Handle_OP_ShopPlayerBuy` | Buy price calculation (`calc_buy_price` using `Merchant:UseClassicPriceMod`, `Merchant:SellCostMod`, `Merchant:UsePriceMod`, charisma and faction bonuses via `eq_formulas::Formulas`), money deduction via `take_money_from_pp` with coin conversion and `OP_MoneyUpdate`, inventory placement via `try_stacking` or free inventory/bag slots, temporary list charge decrement and deletion on exhaustion (`SaveTempItem`), currency DB persistence, and `OP_ShopPlayerBuy` confirmation. |
| `client_packet.cpp` — `Handle_OP_ShopPlayerSell` | Nodrop and slot validation, sell price calculation (`calc_sell_price` with price modifiers), item removal via `DeleteItemInInventory`, money award via `add_money_to_pp` with `OP_MoneyUpdate`, temporary list insertion (`SaveTempItem`) for NPCs with `keeps_sold_items`, currency DB persistence, and `OP_ShopPlayerSell` confirmation. |
| `zone.cpp` — `LoadMerchants`, `LoadTempMerchants`, `SaveTempItem` | Permanent merchant lists loaded from `merchantlist` with content filtering; temporary merchant inventory loaded from `merchantlist_temp` per zone and instance; `SaveTempItem` updates charges or inserts next available slot (skipping permanent items). |
| `client.cpp` — `TakeMoneyFromPP`, `AddMoneyToPP`, `GetCarriedMoney` | Currency math taking largest denominations first and breaking down change into lower denominations; money update packets (`OP_MoneyUpdate`). |

Kept C++ behavior:
- Upstream `Zone::SaveTempItem` (`zone.cpp:400`) explicitly checks `if (ml.item == item) return 0;`: items permanently sold by the merchant are never added to `merchantlist_temp`.
- Stackable items sold to the merchant find an existing temporary slot with matching item ID and add charges up to the item's stack size before allocating a new temporary slot.
- In `calc_buy_price`, charged items (`max_charges > 1`, such as wands/potions) do not multiply single price by quantity, while stackable/common items multiply by quantity.
- Client coin breakdown deducts higher denominations first, returning proper change into smaller coin pools.

Not ported:
- Feign death / invisibility merchant trading restrictions (deferred pending spell invisibility detection).

Tests:
- Unit tests: classic and modern price modifier formulas across charisma and faction boundaries, buy and sell price calculations with sell rates and quantity multipliers, and coin deduction/change math.
- Fake-client integration test (`crates/zone/src/itest_merchants.rs`): boots zone with a merchant NPC, connects a RoF2 client, opens the merchant (`OP_ShopRequest`), buys an item (verifies money decreased and item placed in inventory DB), sells the item back (verifies money refunded, item removed from inventory DB, and item recorded in scratch `zz_<pid>_merchantlist_temp`), and closes shop (`OP_ShopEnd`).

### Zone alternate advancement (`crates/zone`: aa.rs; tests aa_tests.rs, itest_aa.rs) - fake-client tested; the AA window live-tested 2026-11-30, activation not live-tested

Ported from upstream EQEmu 1d9cb5c, RoF2 only.

| C++ source | Rust coverage |
|---|---|
| `aa.cpp` — `Zone::LoadAlternateAdvancement`, `ZoneDatabase::LoadAlternateAdvancementAbilities`; `aa_ability.cpp` | `aa_ability` (enabled), `aa_ranks`, `aa_rank_effects`, `aa_rank_prereqs` are read at `Zone::Init` into `Zone::aa` (`AaData`): rank chains (`prev`/`next`, `current_value`, `total_cost`, prerequisites inherited from the previous rank with the higher requirement kept), the class column shifted one bit, `GetRankByPointsSpent` (clamps past the last rank), `GetMaxLevel`. An empty table anywhere leaves no AA data, as in the C++. |
| `aa.cpp` — `CanUseAlternateAdvancementRank`, `CanPurchaseAlternateAdvancementRank`, `HasAlreadyPurchasedRank`, `GetAA`, `SetAA` | Class, shroud categories, `Expansion:CurrentExpansion` / `UseCurrentExpansionAAOnly`, the character's `expansions` mask, race bit (unknown or past Drakkin counts as Human), deity bit, account status, Drakkin heritage; purchase checks for level, rank order, already owned, expendable charges, prerequisites and price. |
| `client_packet.cpp` — `Handle_Connect_OP_SendAATable`, `Handle_Connect_OP_UpdateAA`, `Handle_OP_AAAction`, `Handle_OP_ResetAA`; `aa.cpp` — `SendAlternateAdvancementTable/Rank/Points/Stats`, `PurchaseAlternateAdvancementRank`, `FinishAlternateAdvancementPurchase`, `AutoGrantAAPoints`, `ResetAA`, `RefundAA`; `client.cpp` — `SaveAA` | `OP_SendAATable` (one packet per usable rank, current and next), `OP_RespondAA`, `OP_AAExpUpdate` (also at zone-in from level 51 and after every kill), buy / set-exp / disable-exp actions, the purchase messages (`AA_GAIN_ABILITY`, `AA_IMPROVE`), `character_alternate_abilities` rows written with REPLACE, `aapoints_spent` recomputed as the ranks' total cost plus `expended_aa`, `OP_ResetAA` for status 50 and up, `AutoGrantAAPoints` after `CompleteConnect`. |
| `zonedb.cpp` — `LoadAlternateAdvancement`; `client_packet.cpp` — `ReloadExpansionProfileSetting` use | At zone-in the purchased ranks the character can still use fill `Client::aa` and the PlayerProfile `aa_array` (slots in database order, the first 240; entries past the emu array are left to the `before_profile_send` hook's `extra_aa`). |
| `aa.cpp` — `ActivateAlternateAdvancementAbility`, `GetAlternateAdvancementCooldownReduction`, `ExpendAlternateAdvancementCharge`, `TogglePassiveAlternativeAdvancement`, `UseTogglePassiveHotkey`, `TogglePurchaseAlternativeAdvancementRank`, `ResetAlternateAdvancementRank`; `spells.cpp` — the AA part of `SpellFinished`, `InterruptSpell`/`StopCasting` | `OP_AAAction` activate: the rank must be usable, owned, have a spell, no effects (a passive only through its toggle hotkey), charges left when expendable, and its timer (`spell_type` + 1000 in the `timers` table) expired, else the "You can use this ability again in ..." message; the recast is the rank's minus `HastenedAASkill` of the owned ranks; non-cast-while-hidden spells end hiding, a `sneak` spell needs 4 s of hiding, a pet spell targets the pet, a spell that needs standing stands the caster up (or says `STAND_TO_CAST`). The spell is cast through the client cast path with slot 0xFF (no gem, no fizzle); when it lands the charge is spent (the row goes with the last one, `expended_aa` grows), the client gets the timer entry (`begin` 0, `end` 0) and the persistent timer starts; a cast that fails or is interrupted says `ABILITY_FAILED` and resets the timer. The toggle hotkeys buy or reset the next/previous rank without price or messages ("You enable/disable an ability."). |
| `aa.cpp` — `GrantAlternateAdvancementAbility`, `GrantAllAAPoints`; `exp.cpp` — `SetEXP` (AA part); `eq-quest-lua` — `Client:GrantAlternateAdvancementAbility(aa_id, points, ignore_cost)`, `Client:GrantAllAAPoints(unlock_level, skip_grant_only)`, `EVENT_AA_BUY` / `EVENT_AA_GAIN` / `EVENT_AA_EXP_GAIN` / `EVENT_AA_LOSS` | A grant buys ranks 1..points of an ability in order (price unless `ignore_cost`; a rank that cannot be bought is skipped) with the messages, packets and saved rows of a purchase; `GrantAllAAPoints` gives every usable rank of every non-charged ability (grant-only ones unless skipped) up to the unlock level (0: the character's level) for free, then clears and resends the client's AA table, points and stats. A script's call is applied after the script returns (`HostAction::GrantAa` / `GrantAllAa`), so the Lua call answers `true` at once instead of the C++'s result. `EVENT_AA_BUY` (cost, rank id, previous and next rank id: `aa_cost`, `aa_id`, `aa_previous_id`, `aa_next_id`) fires for every purchase and grant, `EVENT_AA_GAIN` (`aa_gained`) with the AA point message of a kill or quest experience, `EVENT_AA_EXP_GAIN` (`aa_exp_gained`, the unsigned change of the AA experience bar) there too. `EVENT_AA_LOSS` is dispatched by the event table but nothing in the zone loses points yet. Leadership AAs are in "Zone leadership AAs". |
| `common/ptimer.cpp` — `PersistentTimer`, `PTimerList`; `client_packet.cpp` — `p_timers.Load`; `client.cpp` — `Save`; `aa.cpp` — `SendAlternateAdvancementTimer(s)`, `ResetAlternateAdvancementTimer(s)`, `ResetOnDeathAlternateAdvancement`; `attack.cpp` — `Client::Death` | `ptimer.rs` (`PTimers`): start, expired (an enabled one that ran out is cleared, or restarted with `reset`), remaining (0xFFFFFFFF disabled), clear, load (unexpired rows only; the expired row stays in the table as in the C++) and store (REPLACE of the unexpired timers at every save; the deletes of `Clear` are queued and go out with the next save). Every running AA timer (1000..2999) is sent as an `OP_AAAction` entry at zone-in after the experience bar; a failed cast sends the reset entry; death clears the timers of `reset_on_death` abilities and the Lay on Hands timer (87) of a paladin. |
| `exp.cpp` — `SetEXP` (AA part), `AddEXP` | The kill experience path (`apply_exp`) already banks AA XP through `eq-formulas` (standard/normalized, modern scaling, per-kill and unused-point caps, `expAA`/`aapoints` split); it now sends the point gain message (`GAIN_SINGLE_AA_*`, `GAIN_MULTI_AA_MULTI_AA`) and builds `OP_AAExpUpdate` with the shared `stats_packet`. |
| `bonuses.cpp` — `CalcAABonuses`, `ApplyAABonuses` | `ClientAa::bonuses` (an `eq_formulas::StatBonuses`) is rebuilt at load, purchase and reset for AC (1, 416), stats (4-10; CHA 0 skipped), flat max HP (69) and mana pool (97). `combat::client_mob` passes it as `aabonuses`, so the eq-formulas stats, max HP/mana and combat read it; `Client::calc_bonuses` reruns after a purchase, a reset and auto-grant. Every other effect is not applied. |

Instant AA (`ActivateAlternateAdvancementAbility`'s bard path): a bard who is casting and activates an AA whose spell has a 0 cast time gets `DoCastingChecksOnCaster` then `SpellFinished(.., CastingSlot::AltAbility, mana, .., timer, duration, false, rank)` at once (`Server::instant_aa_cast`): no begin-cast packet, the current cast goes on, and the AA's charge and timer are spent when it lands; a failure says nothing and resets nothing (upstream just returns). The fork hook `ZoneHooks::aa_instant_cast(z, client, rank_spell) -> bool` (stock false) takes that path for any AA. Limits: `DoCastingChecksOnCaster` checks only the stun (this port does not track mez, fear, silence, divine aura, caster requirements or the combat flags yet), and the `SpellFinished` part is the port's shared one (target, mana, recast and recovery timers, landing) without its zone and target checks (`DoCastingChecksZoneRestrictions` / `DoCastingChecksOnTarget` are not ported anywhere). In 1d9cb5c this path does not call `DoCastingChecksOnTarget` or `TryTriggerOnCastFocusEffect` itself.

Not ported: the Lua `SetAAPoints`/`RemoveAAPoints` (`AddAAPoints` is bound) and the other quest APIs (so `EVENT_AA_LOSS` never fires), QS AA rate rows (the AA gain and purchase player events are ported), new-title notification, `SoundForAAEarned`, the entity-wide reload on `ServerOP_ReloadAAData`, Titanium-era filtering; from the activation: the start of a bard song, `BreakInvisibleSpells` (invisibility buffs), the weapon stance of the toggle AAs, the `aaDireCharm`/`aaManaBurn` special cases of the spell effects, the focus recast reduction of ordinary spells. Fixed (memory safety): `SendAlternateAdvancementPoints` wrote one entry per purchased ability past the 240-entry `OP_RespondAA` array and `LoadAlternateAdvancement` filled `aa_array` slots past its end; both stop at 240. A rank chain that loops no longer hangs the zone. Kept: `SaveAA` writes nothing when no rank is owned (a reset still deletes the rows), `AutoGrantAAPoints` always resends the tables, and `Client::ResetAA` leaves a charged ability's row to the delete.

Tests: unit tests (aa_tests.rs, ptimer.rs) cover the chain linking, every purchase rule, expansion/race/deity/status limits, the packet layouts, the 240-entry bound, the purchase state changes and the saved/loaded rows; the fake-client test (itest_aa.rs, `zz_<pid>_` scratch tables, loopback) zones in a character with an AA row and checks the PlayerProfile entry, the AA table, `OP_RespondAA` and `OP_AAExpUpdate`, a refused purchase (missing prerequisite), two purchases and their saved rows, and the points saved on logout; it also seeds two stored AA timers (one running, one expired: only the running one reaches the client, both rows stay), activates a hotkey AA (the timer entry, the refusal while it runs, the stored timer after the save), spends the two charges of an expendable one (the row is deleted with the last) and toggles a passive on and off.

### Zone task system (`crates/zone`: tasks.rs, task_manager.rs; crates/eq-quest-lua; tests itest_tasks.rs) - fake-client tested; one task assigned and handed in live 2026-12-03 (live 13), the rest not live-tested

Ported from upstream EQEmu 1d9cb5c (`zone/task_manager.cpp`, `task_client_state.cpp`, `tasks.cpp`, and `client_packet.cpp`), RoF2 only.

| C++ source | Rust coverage |
|---|---|
| `task_manager.cpp` — `TaskManager::LoadTasks`, `LoadClientTaskState`, `SaveClientTaskState`, `SendActiveTasksToClient`, `SendCompletedTasksToClient` | Enabled tasks and activities loaded from DB at zone boot via `eq-db-repos` (`Tasks`, `TaskActivities`) with scratch table prefix support (`db.repo::<T>()` and `db.t(...)`). Character task state (`character_tasks`, `character_activities`, `completed_tasks`) loaded at zone-in and saved during client saves and on task acceptance/completion. Active tasks and completed tasks sent to client on connect via `OP_TaskDescription`, `OP_TaskActivity`, and `OP_CompletedTasks`. |
| `task_client_state.cpp` — `ClientTaskState`, `AcceptNewTask`, `CancelTask`, `HasTaskSlot`, `UnlockActivities` | Solo tasks and quests tracked in client state (active task slot, active quest slots up to 19, completed tasks list). Activity progression algorithm `get_active_elements` linear step calculation, activity state tracking (Hidden, Active, Completed), match list helpers (`is_in_match_list`, `is_in_match_list_u32`, `is_in_match_list_partial`). |
| `client_packet.cpp` — `Handle_OP_AcceptNewTask`, `Handle_OP_CancelTask` | Packet dispatch and handling for client accepting offered tasks (`OP_AcceptNewTask`) and canceling active tasks (`OP_CancelTask`). |
| `tasks.cpp` — `TaskInformation`, `ActivityInformation`, `TaskBuffer` | Packets serialized with upstream binary buffer layout (`build_task_description`, `build_task_activity_short`, `build_task_activity_long`, `build_task_activity_complete`, `build_cancel_task`, `build_task_select_window`). |
| Lua bindings (`crates/eq-quest-lua`) — `eq.task_selector`, `eq.assign_task`, `Client:AssignTask`, and task events | Task quest events (`TaskAccepted`, `TaskStageComplete`, `TaskUpdate`, `TaskComplete`, `TaskFail`, `TaskBeforeUpdate`). Player/client methods for task selection window and direct task assignment. |
| Activity updates & completion rewards | Activity updates hooked in zone systems: `Kill` (`death.rs`), `Loot` (`corpse.rs`), `SpeakWith` (`quest.rs`), `Deliver` (quest hand-ins), `Explore` (periodic movement check). Completion rewards: Experience via `client_add_exp`, cash/coin breakdown into client currency, item rewards via `summon_item`. Task failure and expiration handled via periodic task timer. |

Shared tasks are in "Zone and world shared tasks". The dynamic zone of a shared task and the DZ task switches (a door's `dz_switch_id`, the `Touch` activity) are ported (see "Zone and world shared tasks"). Not ported: client task leaderboard / active task group sync packets.

Tests:
- Unit tests (`tasks.rs`): match list parsing, client task state slot assignment, step-based active element progression, task buffer binary serialization.
- Fake-client integration test (`itest_tasks.rs`): boots zone with tasks enabled, seeds scratch tables `zz_<pid>_...`, client connects and receives `OP_CompletedTasks`, client assigned task 9999 via Lua `e.self:AssignTask(9999)`, receives `OP_TaskDescription` and `OP_TaskActivity`, engages and kills target NPC, receives `OP_TaskActivityComplete`, exp and coin rewards granted, verifies row written to `completed_tasks`, row deleted from `character_tasks`, and exp persisted in `character_data`.

### zone geometry (`crates/eq-map`) - library, used by rust-zone's NPC movement; oracle-tested 2026-11-29
Ported from upstream EQEmu 1d9cb5c:
- `zone/map.cpp` + `raycast_mesh.cpp`: `.map` V1 (raw faces) and V2 (zlib: terrain tiles,
  models, placeables, placeable groups), the AABB raycast tree, FindBestZ, FindClosestZ,
  FindCeiling, FindGround, LineIntersectsZone, LineIntersectsZoneNoZLeaps, CheckLoS,
  DoCollisionCheck, and `Mob::CheckLosFN(pos, size, pos, size)` (`check_los_fn`). The zone
  globals Map reads (`newzone_data.underworld`, `max_z`, `RuleI(Map, FindBestZHeightAdjust)`) are
  `Map::limits`. There is no `IsUnderworld` in the public zone source; the underworld rule lives
  in FindBestZ/FindGround.
- `water_map*.cpp` + `oriented_bounding_box.cpp`: `.wtr` V1 (BSP) and V2 (boxes, with glm's mat4
  multiply/inverse evaluation order); ReturnRegionType, InWater, InVWater, InLava, InLiquid (the
  V1/V2 difference kept), InPvP, InZoneLine.
- `pathfinder_*.cpp`: navmesh (`.nav` V2 loader, FindRoute, FindPath with every
  PathfinderOptions field and the smoothing/step loop, GetRandomLocation with the caller's
  random source), null, `IPathfinder::Load` fallback, and the waypoint pathfinder.
- `position.cpp`: every helper (distances, boxes, cylinders, headings, IsWithinCircularArc,
  IsWithinSquare, to_string).
- recastnavigation Detour (zlib licence, 1.6.0, the version upstream's vcpkg baseline pins; 32-bit
  refs): **a Rust port**, not a binding - dtNavMesh (init, addTile with all link building),
  dtNavMeshQuery (findNearestPoly, findPath, findStraightPath, closestPointOnPoly(Boundary),
  getPolyHeight, findRandomPointAroundCircle), dtNodePool/dtNodeQueue, DetourCommon. Node slots
  are reused between queries like the C++, so query order matters as it does there.
  Upstream used the EQEmu fork of recastnavigation (submodule, 710dabe) until c84df0d moved it to
  vcpkg 1.6.0. Against the fork, 1.6.0 rounds off-mesh-edge link bounds (`roundf`; 37 FindPath
  vectors changed: 32 FindPath + 5 FindRoute across 9 zones), takes the random point's height from closestPointOnPoly, and refuses a tile
  with more polys than maxPolys with a status. The fork's ref checks in the findPath neighbour
  loops (1.6.0: `getTileAndPolyByRefUnsafe`) stay, as a crash guard; valid refs behave the same.
- Not ported: USE_MAP_MMFS (`.mmf` cache, off by default, no files exist); `#path` debug commands
  (ShowPath/ShowNodes/NodeInfo spawn NPCs); Detour raycast, sliced pathfinding, tile removal/state,
  crowd, tile cache, the Recast builder.
- **Oracle**: `crates/eq-map/oracle/` (`oracle.cpp`, shim headers, `build.sh`) compiles the public
  upstream sources above with MSVC x64 (`/O2 /fp:precise`, the EQEmu GLM defines) plus Detour 1.6.0
  and zlib 1.3.1 (the vcpkg versions; `build.sh` names the checkouts),
  loads 33 zones from the local `maps/` folder and writes the vectors in `tests/vectors/`
  (gzip, 5 MB, reproducible byte for byte). Zones: V1 `warrens2`, `sky`, `frogequip`, `vequip`,
  `firiona_lit` (empty); cities `qeynos2 halas akanon cabeast felwithea poknowledge`; outdoor
  `commons nro lavastorm gfaydark`; dungeons `befallen blackburrow crushbone cazicthule soldungb
  unrest`; water-heavy `kedge cauldron lakerathe timorous oot cobaltscar`; V2 water `anguish arena
  bazaar buriedsea tutorialb`; `legacy/lavastorm` (V1 water). Every third zone sets an underworld
  and max_z. Vectors: mesh hash 33, FindBestZ 13200, FindClosestZ/FindCeiling/FindGround 3300
  each, LineIntersectsZone 5511, CheckLoS 5511, DoCollisionCheck 5478, NoZLeaps 1980, water loads
  33 + region queries 22400 (type + all six In* flags), navmesh loads 28, FindRoute 2800,
  FindPath 8400 (smooth/unsmoothed, step 10/25/100/random, random costs and offsets, flag sets),
  GetRandomLocation 2240, position.cpp 3000 x 28 results.
- **Float tolerance: none.** Every float matches bit for bit (positions, distances, normals, path
  nodes). This relies on the same `cosf`/`sinf`/`atan2f` as the MSVC build (Rust calls the same
  UCRT functions on Windows); on another libm, V2 placeable rotation and water box matrices could
  differ in the last bit. Not checked: the oracle runs on Windows only.
- Kept C++ behaviour: a navmesh tile Detour 1.6.0 refuses (more polys than the ref's poly bits hold, bad magic,
  occupied slot) is skipped by the loader, leaving a partial mesh; the Rust returns the same status and logs
  the dropped tile to stderr. FindBestZ changes the caller's `start.z`; FindClosestZ etc. return the
  C++ values on misses; LineIntersectsZoneNoZLeaps re-tests the whole line (done once here, same
  answer); FindRoute never clears `stuck`; FindPath passes AREA|ALL crossings (AREA wins);
  the waypoint route reads
  the teleport flag from `p[v + 1]`; IsWithinCircularArc's unsigned negation and 32-bit overflow;
  map V2 terrain dedup treats -0 and +0 as one key (std::map).
- Fixed vs C++ (crashes, hangs, out-of-bounds reads on corrupt input or extreme queries):
  - every loader bounds-checks: truncated/corrupt `.map`, `.wtr`, `.nav`, `.path` give `Err`
    (fuzzed: truncations, byte flips, recompressed payload corruption, real and synthetic files);
    caps: inflated buffer 1 GiB, navmesh tiles 2^22, tile counts 2^24;
  - navmesh tiles are validated (poly/detail/BV/off-mesh indices, poly counts vs maxPolys,
    coordinates finite and under 1e7 - NaN costs make findPath loop forever); a ref layout where
    tile+poly bits exceed 32 is refused (the C++ wraps and builds overlapping refs);
  - FindPath's straight-path arrays really hold 2048 (the C++ declares 256 and passes 2048: a
    stack overrun on long paths; the oracle is built with the same fix);
  - FindPath's step loop ends a segment when the step no longer advances (step_size <= 0 or huge
    coordinates loop forever in the C++); NoZLeaps returns false when a step cannot move (|x| >
    32768 with the 0.001 minimum step, or NaN: endless loop in the C++);
  - water V1 child indices outside the tree, empty trees and cycles give NORMAL;
  - findNearestPoly failing (non-finite input) gives ref 0 (the C++ reads an uninitialised ref);
  - tile loops in queries are limited to where tiles exist (same tiles; a corrupt tile size made
    the C++ loop 2^64 times).
- Waypoint pathfinder: not in the zone build (missing from zone/CMakeLists.txt, and it never
  implements FindPath). Ported with boost's A* (4-ary heap, relax rules) and the rtree nearest as
  a linear scan (ties to the lowest index); not oracle-tested (no boost here, no `.path` files).
  Its FindPath = FindRoute, GetRandomLocation takes a [0,1) float instead of random.Int.
- Not tested live: rust-zone uses it for NPC movement (FindBestZ, water, navmesh paths), which is not live-tested.

### Lua quests in the zone (`crates/zone/src/quest.rs`) - integration-tested with a fake client; one hail live-tested 2026-11-30

- **Lua gaps by use (lua/gaps-2)**: `Mob:SetSpecialAbility` / `SetSpecialAbilityParam` (the AI state and the type's `special_abilities` column stay in step), `ModSkillDmgTaken` (applied to melee damage as `GetSkillDmgTaken`'s script part; item/spell bonuses of that function are not ported), `TempName`, `SetBodyType` (no spawn-packet resend for types 11 / 65+), `ChangeSize`, `NPC:SaveGuardSpot`, `GetSp2`, `GetSpawnPointID`, `GetGuardPointX/Y/Z`, `GetRaceName` / `GetBaseRaceName` / `GetClassName` / `GetBaseRace` (`names.rs`, generated by `tools/gen_names.py`; class names are the level-0 names), `EntityList:MessageClose`, `FindDoor` / `GetDoorsByDoorID` and the `Lua_Door` getters, `SetLockPick`, `SetKeyItem`, `SetOpenType`, `ForceOpen` / `ForceClose` (including the alt modes), data buckets (`Get/Set/DeleteBucket` on a client's character or an NPC's type, `Get/Set/DeleteAccountBucket`, `eq.get_data/set_data/delete_data`, `Zone:Get/Set/DeleteBucket`, nested `a.b` keys as JSON, expiry strings; read and written straight in `data_buckets`, upstream's in-memory cache in front of it is not ported), quest globals (`Mob:GetGlobal/SetGlobal/DelGlobal/TarGlobal` on `quest_globals` with the option bits and `QGVarDuration`; `eq.set_global` / `delete_global` / `get_qglobals` on the same table, see the Lua quest section), `eq.get_zone()` and the `Zone` variables, entity variables (`Set/Get/Delete/ExistsEntityVariable`, dropped with the mob), `Client:IsTaskActive/IsTaskCompleted/IsTaskActivityActive/UpdateTaskActivity`. The door getters read the snapshot taken when the event was sent, like the mob getters.
Port of the call sites of `QuestParserCollection` (`client.cpp`, `client_packet.cpp`, `entity.cpp`, `attack.cpp`,
`QuestManager::Process`). Lua only (Perl is out of scope).
- **Threading**: the engine (a LuaJIT state behind `Rc`, not `Send`) runs on its own thread, one per booted zone
  (`Server::quests_start` in `zone_init_npcs`, dropped in `zone_destroy`). Each event is sent with a snapshot of the
  entities it can touch (name, hp, level, npc type id and name); the thread runs the scripts and answers with the
  event's return value and the list of `Action`s the script did (Say, Shout, Emote, Message, AddEXP, SummonItem), which the
  zone applies after the event (so a script never holds a borrow of the entity list, and a panic only turns quests off
  for that zone). `Server::quest_flush` runs the actions that need the database (items, experience) on the next async
  pass.
- **Paths**: `server.directories.quests` (default `quests/`) and `lua_modules` (default `lua_modules/`) under the server
  directory (`Config::quest_dir`, `lua_module_dir`; an absolute path is used as is). One quest dir (upstream lets
  `quest_directories` list several: only the single value is read).
- **Events wired**: EVENT_SAY (player scripts for any /say, then the targeted NPC when within `Range:Say` (2D) and not
  engaged: `Server::quest_say`, from `ChannelMessageReceived`), EVENT_SPAWN (`add_npc`, after the NPC is in the list),
  EVENT_DEATH (before the NPC dies, a non-zero return keeps it alive at 0 hp) and EVENT_DEATH_COMPLETE (after the corpse;
  `death.rs::npc_death`, `e.corpse`/`e.killed` set, the killer is `e.other`), EVENT_ENTER_ZONE (player scripts, end of
  `CompleteConnect`), EVENT_TIMER (`eq.set_timer`, checked every zone loop pass only while a timer exists; a mob's timers
  are dropped when it is removed or dies).
- **Bindings acting on the zone**: `Say`/`Emote` = `MessageCloseString` (200 units, type 10, GENERIC_SAY/GENERIC_EMOTE with the
  clean name), `Shout` = every client (type 262, GENERIC_SHOUT), `Client:Message(type, text)`, `AddEXP` through the kill
  experience path (`death.rs::apply_exp`, con 0xFF, then the GAIN_XP message and a character save), `SummonItem` through
  `summon_item` to the cursor.
- **Not ported / shortcuts**: `Chat:QuestDialogueUsesDialogueWindow` (no dialogue window in the quest path), `QuestSay`/`QuestJournalledSay`
  (not in the Lua layer, so no injection there), the `language` argument of `Say`/`Shout`, the zone-wide script variants (`EVENT_ENTER_ZONE`/`SPAWN_ZONE`/`DEATH_ZONE` for `zone_controller`), EVENT_DEATH/DEATH_COMPLETE
  for players and the death `spell_id` (always 0, melee only; the combat record fields `combat_start_time`/`combat_end_time`/
  `damage_received`/`healing_received` are 0), `AddEXP`'s conlevel/resexp arguments, encounter-owned timers. Ported since the first slice
  (see the Lua sections below): quest globals, proximity say, the other `eq.*` and class methods, `Lua_EntityList`, the `EVENT_TIMER`
  pause and resume calls, level-ups, `#reload quests` and the hot reload.
- **Tests**: `quest::tests` (no database: events, actions, errors, timers, death fields) and `itest_quests` (fake world + fake
  RoF2 client on scratch tables with original scripts in a temp dir: spawn event, repeating timer, enter zone, hail with
  `e.self:Say` + AddEXP + SummonItem, a Lua error, and EVENT_DEATH/DEATH_COMPLETE after a real kill).

### Lua quest engine, first slice (`crates/eq-quest-lua`) - upstream 1d9cb5c, unit-tested against a fake zone, wired into `crates/zone` (below); the second slice below added most of the events and API
`mlua` 0.10 with vendored LuaJIT (builds with MSVC; see "Building" below). The zone is behind the `QuestHost` trait
(entities are ids, `EntRef { id, kind }`), so the crate runs without a zone. Port of `lua_parser.cpp`,
`lua_parser_events.cpp`, parts of `lua_general.cpp`/`lua_mob/client/npc/entity`, and the Lua rules of
`quest_parser_collection.cpp` (Lua is the only interface, so "first interface with a file" is just the Lua file).
- **Discovery** (`GetQIByNPCQuest`, `...PlayerQuest`, `...GlobalNPCQuest`, `...GlobalPlayerQuest`, `...EncounterQuest`),
  per quest dir, exact order: NPC = `<zone>/v<ver>/{id,name,name_id}`, `<zone>/{id,name,name_id}`,
  `global/{id,name,name_id}`, then `<zone>/v<ver>/default`, `<zone>/default`, `global/default`; the name has
  backticks replaced by `-`; npc type 10 is `zone_controller`; no npc_types row means no script. Player =
  `<zone>/v<ver>/player`, `<zone>/player_v<ver>`, `<zone>/player`, `global/player` (only once the zone is loaded).
  `global/global_npc.lua`, `global/global_player.lua`. Encounter = `<zone>/v<ver>/encounters/<name>`,
  `<zone>/encounters/<name>`, `global/encounters/<name>`.
- **Loading**: lazy on first event, cached per NPC type / player / global (a failed lookup is cached for NPCs, global_npc
  and encounters until `reload_quests`; player scripts are searched again until one exists, as upstream). Each script runs
  in its own environment table (`__index = _G`) kept in the Lua registry under `npc_<type>`, `player`, `global_npc`,
  `global_player`, `encounter_<name>`; a script that fails to run is not marked loaded (no subs). Reload makes a fresh
  Lua state (`luaL_openlibs` equivalent, debug included, `math.randomseed(os.time())`), runs `global/script_init.lua`
  then the zone's `script_init_v<ver>.lua` (else `script_init.lua`) for every quest dir, and adds `lua_modules` dirs to
  `package.path`/`cpath`.
- **Dispatch** (`QuestParserCollection::EventNPC`/`EventPlayer`): local script, then global, then handlers registered by
  encounters (`npc_<type>` then `npc_-1`; `player`); all three always run, the first non-zero return wins. A Lua error is
  logged through `QuestHost::log_quest_error` and kept in a list capped at 30 (`World:MaximumQuestErrors`), the event
  returns 0 and the host keeps running.
- **Events** with the numeric `QuestEventID`s and the `Event.<name>` table: say (`self, other, message, language`),
  spawn (`self`), death and death_complete (`self, other, killer_id, damage, spell, skill_id, killed_entity_id,
  combat_start_time, combat_end_time, damage_received, healing_received`, plus `corpse` and `killed` when the host passes
  them), enter_zone (player, `self`), timer (`self, timer`; NPC and player), encounter_load/unload (`name`, `data`).
  The death `data` string is parsed like C++ (space separated, bad/missing fields 0).
- **Timers**: `eq.set_timer(name, ms[, mob])`, `eq.stop_timer(name[, mob])` (owner = the running quest's NPC/client/
  encounter; setting an existing name restarts it); `QuestEngine::process_timers()` is `QuestManager::Process` (list order,
  repeating). **Difference**: each timer fires at most once per `process_timers` call (upstream restarts the scan after
  every fire, which spins forever on a 0 ms timer).
- **Encounters**: `eq.load_encounter[_with_data]`, `eq.unload_encounter[_with_data]`, `eq.register_npc_event`,
  `eq.unregister_npc_event`, `eq.register_player_event`, `eq.unregister_player_event` (both overloads each).
- **Bindings**: Mob/NPC/Client objects (one userdata, `EntKind` decides): `GetName GetID GetHP GetLevel GetNPCTypeID Say
  Shout Emote Message` (any mob), `AddEXP(exp)` and `SummonItem(item[, charges[, aug1..aug5]])` (clients only; on others
  the luabind "nil value" error); a null object (`other` with no initiator) returns defaults. `Spell` (`.valid`, `.null`,
  `ID()`) for `e.spell`.
- **Not ported in this slice** (the second slice below binds many of them): every other event (trade, attack/combat/aggro, signal, hp, item/spell/bot/merc/zone scripts, the
  timer start/stop/pause events, ...), item/spell/bot/merc/zone script discovery, `load_order.txt` Lua mods and the
  mod hooks (`LuaMod`), `luabind` classes other than the six methods above (no `Lua_EntityList`, `Lua_Item`, ...), the other
  `eq.*` functions, `Lua_Encounter` (`e.encounter`, encounter-owned timers via `eq.set_timer(name, ms, encounter)`),
  quest globals/`QuestManager` state (`depop`, signals), `SANITIZE_LUA_LIBS`, `#questerrors` command, and the
  `IsResumedFromZoneSuspend` guard. `Say`/`Shout` with a language skip the channel-message path (the host decides).
- **Building**: LuaJIT builds through `cc`/`msvcbuild.bat`; a shell with `NoDefaultCurrentDirectoryInExePath=1` makes
  that batch file fail ("'minilua' is not recognized"), so unset it for the cargo command
  (`env -u NoDefaultCurrentDirectoryInExePath cargo build`). The test binary links with a harmless LNK4098 (LIBCMT) warning.
- **Tests** (`cargo test -p eq-quest-lua`, original scripts, fake zone): say with `findi`, discovery precedence file by
  file, global and encounter dispatch and return values, spawn/death tables, timers, reload, Lua errors (runtime, syntax,
  script_init) not crashing, error cap, player scripts and client methods, encounters.

### One process for world and zones (`crates/server`, `rust-server`) - a Rust-only improvement, not in upstream; host-tested, not live-tested

`rust-server` runs `rust-world`'s world, `rust-zone`'s zones and (by switch) the loginserver, ucs and
queryserv as threads of one process; details in `crates/server/README.md`. The separate programs are unchanged
and still work as processes of their own (`rust-login`, `rust-ucs` and `rust-queryserv` are a library plus a
thin `main` now).

| What | How |
|---|---|
| World | `rust_world::run_hosted` on its own thread; hands the host the sender of its event loop |
| Zone | `rust_zone::run_hosted`: one `Server` per thread with its own runtime, tick, database pool and UDP port. `zone/src/host.rs` holds what the host gives it (shutdown, world link, status, content cache) |
| World link | `server/src/link.rs`: two channels carrying servertalk frames; world gets the same `TcpOpen`/`TcpMsg`/`TcpClosed` events as from a socket (connection ids from `LOCAL_CONN_BASE`), so no world or zone handler changed. The handshake and `server.world.key` check are skipped: there is no socket to guard |
| Zones on demand | `server/src/zones.rs`: `spare_zones` sleeping zones (default 2), `max_zones` (default: the port range), `static_zones`. World picks a sleeping zone with its unchanged `zones_trigger_bootup`. A hosted zone ends its thread when its zone shuts down; it never sleeps again |
| Shared content | `ContentCache`: startup content (rules, variables, zone table, spells, combat tables, evolving item rows) and AA tables read once; spells, combat tables, evolving item rows and AA tables are shared behind `Arc`s, the small ones copied per zone. Valid while `CHECKSUM TABLE` of their tables is unchanged (asked at most every 2 s). `PooledItems`: one `ItemData` per item for all zones, emptied by `#reload items` |
| Save queue | `server/src/saves.rs` + `DbWriter::shared`: one write-behind queue for all zones on the host's thread, runtime and pool. Queued jobs outlive the zone that queued them (a panic), a character's jobs keep their order across zones, each zone times its own jobs. The host waits for the queue at shutdown |
| Character hand over | `zone/src/host.rs` `Handoffs`: the departing zone holds the character from world's yes to the zone change until its last save is queued (`client_destroy`); the arriving zone's zone-entry reads wait for that (10 s at most), then `flush` on the shared queue, then read. A zone's holds are dropped with its `Server` |
| login, ucs, queryserv | `server/src/services.rs`: each crate's `run_hosted` on its own thread and current-thread runtime, same sockets as a separate program. Switches `server.host.login` (default: `login.json` exists), `ucs`, `queryserv` (default on). Restarted after an end or a panic with a wait of 2 s doubling to 60 s |
| Logs | `eq-log` thread scope: each zone thread has its own platform, origination info, log file and gmsay handler; world's are the process-wide ones. One `logsys_categories` set for the process |
| Panic in a zone | caught at the thread boundary, logged (Crash), world connection closed, replacement started; start holdoff 250 ms doubling to 30 s for threads that end within 10 s |

Differences from separate processes, and limits:
- A fault that is not a Rust panic (LuaJIT crash, stack overflow, out of memory) ends every zone.
- A zone loop that makes no pass for 10 s is logged, not killed; a Lua script that never returns blocks its zone
  until the server restarts (no script interrupt yet).
- A pooled item stays as read until `#reload items` (the C++ shared memory file behaves the same; `rust-zone`
  as a process reads items fresh at each start).
- Within 2 s of another zone validating the shared content, a starting zone takes it without asking the
  database again, so an edit made in that window is seen by the next zone start instead.
- One database pool per zone for reads, as before; the metrics pages are per zone, as before, but
  `zone_db_queue` counts the shared queue (all zones).
- The loaded character is not moved between zones in memory: its data goes through the database, and the hand
  over only makes the next zone wait until it is all there.
- A hosted loginserver's failed health check does not exit (a stand-alone one does, as the C++).
- The services run on a current-thread runtime: a password hash (argon2/scrypt) holds the loginserver's other
  tasks for its duration, where the stand-alone program has more worker threads.
- **Tests**: `cargo test -p rust-server` (real world offline + real zone threads: link, boot, panic, static zones,
  ceiling, holdoff, shutdown; save queue after a zone panic; service restart and stop); `crates/zone`
  `host::tests`, `item_data::tests`, `writer::tests` and `client_process::handoff_tests` (cache, pool, shared
  queue, hand over on the real zone-change and client-removal paths; database parts with `EQEMU_SERVER_DIR`);
  `eq-log` thread scope test. Run by hand against a MariaDB with the generated schema and three zone rows: world,
  three zone threads, loginserver, ucs and queryserv up in one process, zones sharing content, world registered
  with the loginserver, ordered shutdown on SIGTERM. Not run with real PEQ data or a client.

### Hot reload (`crates/zone/src/hot_reload.rs`, `quest.rs`, `crates/eq-quest-lua`) - a Rust-only improvement, not in upstream

Nothing reloads unless a GM command, a world reload request or the opt-in script watcher asks; boot and every
other path are unchanged. No new rules. Design: three classes (scripts, content snapshot, spawned-entity data).

| What | How | Needs |
|---|---|---|
| Quest scripts (class B) | `#reload quests` (all scripts and a fresh Lua state in the running script thread; Lua timers, pending work and proximities survive), `#reload quests reset` (also drops the timers), `#reload quests hard` (the C++ way: the thread is stopped and started again, everything is lost), `... global` (every zone: zone -> world `ServerOP_ServerReloadRequest` -> all zones). `ServerOP_HotReloadQuests` is unchanged. | nothing |
| One script file | `eq_quest_lua::QuestEngine::reload_file`: only the packages loaded from that file are loaded again, in a fresh environment; timers, other scripts and the Lua globals stay. A script that fails to load keeps its previous version; the errors come back (GM chat for the commands, the quest log for the watcher). | nothing |
| Script watcher | config only: `server.zones.quest_watch: true` in `eqemu_config.json` (default off). The script thread polls the modification time of every script it has loaded twice a second and reloads the changed ones between events. | nothing |
| Database pool | config only: `server.database.pool_min` (default 10), `pool_max` (default 100) and `pool_idle_seconds` (default 120) in `eqemu_config.json`: the connections a process keeps, the most it opens, and how long an idle connection above the minimum is kept. The library default closes such a connection the moment it comes back, so every burst of parallel reads (a zone-in has about 11) connected and authenticated again: in a 3 minute 20 bot soak 315 "database connection took N ms to get" warnings became 0. A zone process of a big server wants `pool_max` well under MariaDB's `max_connections` divided by the number of processes. The zone socket also asks for a 4 MB UDP receive buffer. | nothing |
| Rules (class A) | `#reload rules [global]`: the zone's active rule set is read again (over `default`), then the formulas and the script thread's rule copy follow and the content generation goes up. All of it happens inside one handler, so a tick sees the old or the new rules, never a mix. | nothing (rules read once at boot into other state, e.g. network options, need a restart) |
| Spells (class A) | `#reload spells [global]`: `spells_new` is read off the zone loop in a background task; the finished set replaces `Server.spells` between two ticks (a load that comes back empty is refused, the old set stays). Buff ticks read the set each tick. The script thread gets the new valid-spell list. | nothing; a changed name or icon is not pushed to clients until they see the buff again |
| Items (class A) | `#reload items [global]`: the rows of the items this zone has cached are read off the loop; the ones whose data changed (byte compare) replace the cached copy, every carried, worn, banked or cursor item that uses it is re-pointed, bonuses are recalculated, and the changed worn/carried slots are resent (`OP_ItemPacket`). | nothing; items nobody has loaded yet are read fresh anyway |
| NPC types (class C) | `#reload npctypes [global]`: the zone's `npc_types` rows are read again into the spawn cache; a changed type is used from the next spawn. | standing NPCs keep what they spawned with (depop or `#repop`) |
| Status | `#reload status`: content generation, background loads running, watcher on/off | |

Reload types above 35 (spells 100, items 101, npctypes 102) are Rust-only `ServerReload::Request` types for `global`; a C++ zone ignores them. A rules, spells or items reload is not diffed against the database: it is a full replace, so a failed read of rules keeps what loaded.

Limits: Rust hooks (native code) are never reloaded. The three classes above are the Rust-only types; factions, loot,
merchants, zone points, doors, objects, ground spawns, traps, NPC spells, AA, tasks and the rest reload with the
`ServerReload` types of `gmcmd_rest32.rs`, and `#repop` reads spawns, grids and `npc_types` again. Blocked spells load
only while the zone has none, and an emptied merchant list is kept, both as the C++. A content flags reload (and static
zone data) reads the `default` rules, which become the active set, as `SetExpansionContext` does; the world process
does not reload its own content flags on it yet (the C++ world does, zonelist.cpp). What an owner types for each table:
[docs/modding.md](docs/modding.md). The watcher knows only scripts that are already loaded; a new script file, or one that shadows a lower
priority script, needs `#reload quests`. Lua globals of a reloaded script are lost (a new environment). `#reload quests` is the soft reload; the C++ behaviour
is `#reload quests hard`.

Found by the reload soak (25 bots with a reload of every type each 0.7 s for 4 minutes, scripts rewritten and broken
in turn; the findings count matched a run without reloads, no panic, no stuck zone, Lua state flat over 100 reloads):
a buff whose spell a `#reload spells` removed never ticked down or faded (it now fades at the next buff tic).
Known limits: a soft reload unloads encounters like the C++ `ReloadQuests` (a script loads them again with
`eq.load_encounter`); a rule override deleted from `rule_values` keeps its value until restart (rows are applied over
what is loaded, as `LoadRules`); items held by corpses, merchants, NPC loot and open trades keep the old item data until
they are loaded again; `reload_file` loads the script at once, outside an event, so a top-level statement that asks the
zone for entities sees none.

Fixed while wiring this: world's `ServerReload::Request` type numbers (`no_zone_boot_required`, the Opcodes, Rules and
Logs cases) were one too high for Logs and every type after it against upstream's `ServerReload::Type` (Rules was 25,
SkillCaps' number); they now follow the enum. The zone now reads `ServerOP_ServerReloadRequest` (0x4100) for Quests,
QuestsTimerReset and Rules; other types are still ignored.

### Servertalk and database fuzz (`crates/world/src/fuzz.rs`, `crates/zone/src/fuzz.rs`, both with `fuzz/db_fuzz.rs`) - test only

World: a fake zone x3, launcher, queryserv and ucs link and the loginserver link send every `ServerOP_*` (and random
numbers) with random bytes, wire-struct-sized payloads (sizes from the struct asserts, also one byte short or long)
and extreme values (`WFUZZ_ITERS`, `WFUZZ_SEEDS`); the zone: a fake world sends every opcode the zone matches on to
`world_handle_message` and runs the deferred work (`the_world_link_survives_hostile_input`). With `EQEMU_SERVER_DIR`
set, `the_database_handlers_survive_extreme_rows` and `world_handlers_survive_extreme_rows` run the same (and the
client opcode fuzz) against scratch copies (`zz_rustzone_fuzz<pid>_*`, `zz_rustworldfuzz<pid>_*`) of the merchant,
guild, bank, parcel, trader, task, adventure, instance, dz and shared task tables, filled with rows whose numbers sit at
the ends of their column types. A panic, a hang (30 s watchdog) or, without a database, coin/items created is a bug.
Found and fixed: a guild permission update with a rank above 8 (world message or client packet) overflowed a shift and
panicked (the bit is now 0 for such ranks, as the uint8 truncation of the C++ for rank 0); a `character_enabledtasks`
row above `i32::MAX` panicked the task load (it is skipped). World's dispatch took 300k hostile messages (offline
database, 60k with a scratch one) without a finding.

### Tools: eq-bot (`crates/eq-bot`) - test tooling, not a port of an upstream program
A headless RoF2 bot SDK (`Bot::connect(cfg).login(..).enter_world(..)`, events, model, actions) and the
`eq-bot-run` scenario runner (JSON report), for testing the Rust servers and later the C++ ones. It reuses
`eq-stream` for the client side of the stream and decodes server packets with its own readers over the
`eq-rof2` layouts (eq-rof2 only decodes client to server).
- Tested (2026-11-30): unit tests for the stream (acks, out of order, loss and resend, fragments), the
  readers, the model, the login crypto; `tests/full_flow.rs` (with `EQEMU_SERVER_DIR`) runs rust-login (the
  binary), rust-world and rust-zone on loopback with scratch `zz_rustzone_eqbot<pid>_*` tables: a bot logs
  in, creates a character, zones into a start zone and sees its NPC spawns, says, moves (the zone saves the
  new position), targets and camps; then the scenario runner passes against the same stack.
- Limits: straight-line movement, inventory decoded to a count; the soak and coverage tests drive spells, merchants, loot,
  groups, parcels and zone changes, and `full_flow` a two-bot player trade. No mail. See DIFF.md for the C++ comparison and
  its README.
- Changed outside the crate: the loginserver reads `RUST_LOGIN_TABLE_PREFIX` (a `zz_` prefix) to use scratch
  `login_*` tables; unset (the default) it uses the real tables as before.
- WP-BOT5 soak harness (`src/soak.rs`, `tests/soak.rs`, ignored tests, need `EQEMU_SERVER_DIR`; `cargo test -p eq-bot --test soak -- --ignored test_soak_5_bots_2_min`): N bots loop zone-in, walk, say, target, combat, loot, merchant, spell, group, neighbour zone, camp and relog. Harness bug fixed 2026-11-30: the zone port range was released and then reused by `bind(:0)` sockets (the world UDP socket), so the second zone could not bind and every relog (and the target step after it) stalled; the range now comes from below the OS ephemeral range. Not a server bug (5 bots x 2 min: 41 loops, 0 findings).
- Soak findings (2026-11-30, `tools/soak-runs`): every loop step checks a real server outcome counted from packets (OP_Death kills, OP_ExpUpdate, loot, buys and sells, buff, pet, combine messages, door move, group packets) and the report lists the counters, zone main-loop timing (`rust_zone::loop_stats`, off unless a test sets `Server::loop_stats`) and process memory; `crates/eq-bot/scripts/soak_scan.py` adds the [Error] / panic / `assert_scrubbed` scan of the server log. Server bug fixed: a depopped NPC that had a target (a pet dismissed in a fight) was never removed, because the process loop took the target branch before the `p_depop` check (test `a_depopped_pet_with_a_target_is_removed`). The loop now handles pending world messages before the tick's client packets (the C++ order). Kept C++ behavior: the same account entering a zone again kicks the old session, and the old session's destruction removes the new admission (`RemoveAuth(name, lskey)`), so a re-entry before the old stream is gone ends in "failed zone auth check"; "Ghosting client" (a zone entry while the old session still exists) is the same upstream line. Kept: experience goes to the top damage dealer, not the killer (`kills_without_xp`). Guild chat: the soak's first runs got "not in a guild" / no-access answers because its seed was wrong, not because guilds are missing (guilds are ported): the loader ignores guild ids from 50000 up, a member needs a rank from 1 to 8 and the guild needs `guild_permissions` rows. The seed now has guild 9001, rank 8 and permissions 19 and 20, and the step expects the echo (`guild_chat_echoed`). A merchant serves one customer at a time (MERCHANT_BUSY), as upstream.
- Coverage group 4 (`tests/coverage.rs`, `group4_*`): parcels (send, world delivery, retrieve), /petition (stored, one per account, GMs told; the RoF2 patch file maps the GM petition opcodes to 0x0000, so GM view/resolve cannot be driven by a RoF2 client), the GM client opcodes refused for a player, the guild bank in the guild hall (deposit, promote, permissions, withdraw) and barter (buy line, refused oversized sale, sale; this scenario is `#[ignore]`d for now: against current main the sale is answered but the buyer ends with no rations). `Stack::new_gm` makes a GM account (world reads the account status at login). World caches the zones that have GMs every 6 s, so a GM-only emote sent right after a GM zoned in is not delivered.
- WP-BOT3 differential harness (`crates/eq-bot/DIFF.md`, `tests/diff_cpp.rs`, needs `EQBOT_CPP_BIN`): the same scenario against vanilla
  1d9cb5c C++ world/zone/loginserver (built in scratch-upstream-build, test-only world UDP port patch) and the Rust servers; packets
  per opcode and DB rows diffed with masks, spawns compared by spawn point, plus inventory (move an item) and combat (kill an NPC) steps.
  After the triage: login, world, profile and inventory packets identical; spawns 168 identical / 4 RNG picks; max HP/mana/endurance,
  doors and ground spawns match since the vitals and doors ports; the remaining diffs are features not ported yet (equipment
  materials in spawns, hunger and thirst, zone-in extras), listed in DIFF.md.
  Triage fixed three rust-zone profile bugs (InnateSkills, tributes, expansions: `innates.rs`).
  Known flake: about one run in eight the C++ oracle fails its fight step on its own (the bot stops moving, cause open); that run checks the Rust side alone and warns (DIFF.md).
- Not live-tested against a real client.

### zone tradeskills (`crates/zone`: tradeskills.rs) - upstream 1d9cb5c, integration-tested with a fake client, not live-tested
Ported: `OP_TradeSkillCombine` (`Object::HandleCombine`: inventory containers by bag type and world containers through
`tradeskills::State::objects`, the transformation and detransformation molds, the class/race gates of alchemy, tinkering and poison,
`must_learn`, `skillneeded`, lore conflicts), `ZoneDatabase::GetTradeRecipe` (both forms, the same SQL, the augmented-component and
container-type checks), `Client::TradeskillExecute` (success chance formula incl. the trivial 95%+1%/40 rule, `nofail`, GM flag,
`Skills:TradeSkillClamp`, `TrivialTradeskillCombinesNoFail`, success/fail result items, quest recipes), `CheckIncreaseTradeskill` and
`CanIncreaseTradeskill` (two-stage skill-up with the `Character:TradeskillUp*` rules, the tradeskill-over-200 limit),
`Client::SetSkill` (row in `character_skills` and `OP_SkillUpdate`), `UpdateRecipeMadecount`, learned recipes (`char_recipe_list`;
`ScribeRecipes` runs from `OP_BookButton`, `LearnRecipe` from the Lua `Client:LearnRecipe`), `OP_RecipeAutoCombine`
(`HandleAutoCombine`), `OP_RecipesFavorite`, `OP_RecipesSearch` (same queries, content filter, skill-diff limit), `OP_RecipeDetails`.
The rolls draw in the C++ order from `zone->random` (the `Roll(aa_chance)` draw included); tests script them through
`Server::tradeskills.rng`. Pinned by unit tests for the chance and skill-up math (numbers from the C++ source) and by
`itest_tradeskills.rs` (success with skill-up, failure, unknown combination, search, details, auto-combine; rows in `zz_rusttrade_<pid>_*`).
Not ported (needs systems that are not ported yet): quest events (`EVENT_COMBINE*` are raised, see "Lua quest events, second audit"; `EVENT_SKILL_UP` is raised since 2026-12-03), group
messages (`has successfully fashioned`), task updates, the new-tradeskill-title notice, and the spell/AA/item
bonuses (`ReduceTradeskillFail`, `SalvageChance` (so the salvage roll never happens), `TradeSkillMastery`, item `skillmod`: all 0),
`Object::HandleAugmentation` (belongs to `OP_AugmentItem`), `OP_TradeSkillRecipeInspect`.
World containers (forge, oven, kiln, brew barrel, loom: the objects of the `object` table whose type is not "temporary") are ported
(`world_containers.rs`, `doors.rs`): at zone boot each such object gets a container instance (`ItemInstWorldContainer`, ten slots,
or its bag item) and its rows of `object_contents` (`LoadWorldContainer`); a click sends the action packet and, for the first
user, `OP_ClientReady` plus the contents as `ItemPacketWorldContainer` items in slots 4000-4009, and registers the container as the
client's `tradeskills.objects` entry (`m_tradeskill_object`); another client gets the "someone else is using that" answer; moving items
in and out saves `object_contents` (`SaveWorldContainer`); `OP_TradeSkillCombine` against slot 1000 then finds the container (type, items), the
result goes to the cursor and the container is emptied and its rows deleted; closing (`OP_ClickObjectAction`, a camp, zoning, another
click on another container) returns what is left to the client (`MoveItemToInventory`) and sends `OP_ClearObject`. Tests: unit tests
(`world_containers_tests.rs`), a fake-client combine in a world oven with a real recipe and the `object_contents` rows
(`itest_world_containers.rs`, scratch `zz_rusttrade_wc_*`). Kept C++ behaviour: opening it as a different client than the last one
runs `ClearByFlags(byFlagSet, byFlagSet)`, which falls through and deletes every item inside (so what a client leaves in a container when it
disconnects is gone for the next user, and the rows saved at load are cleared at the first click); the combine type of a world
container is `Object::m_type`. Fixed vs C++: the container is saved after `PopItem` and `Close` (the C++ leaves the rows of the popped items in
`object_contents`, so they come back after a zone restart: duplicated items). Not ported: `Object::Save()` after each put (it only rewrites
the unchanged object row), the objects of `#object` (see its commands).
Kept C++ behaviour: the combine consumes the container contents before the roll; `OP_RecipeAutoCombine` answers the alchemy/tinkering/poison
class gates with an empty `OP_TradeSkillCombine` and does not honour `replace_container`; `(must_learn & 0xf)` is checked as `== 1` in
`OP_TradeSkillCombine` and as non-zero in auto-combine; stage 2 of the skill-up is rolled even when stage 1 failed; the unsigned
`skill - trivial` wrap.
Fixed C++ bugs: the transformation mold reads the instance it just deleted (use-after-free; a copy is used); an empty transformation mold
logs `inst->GetItem()->ID` on a null instance (crash; skipped).

### zone vitals (`crates/zone`: bonuses.rs, vitals.rs, innates.rs) - upstream 1d9cb5c, not live-tested
Client HP, mana and endurance. Ported: `Mob::CalcItemBonuses`/`AddItemBonuses` (item stats, level requirements and recommended-level
scaling, augments, the `Character:Item*Cap` rules; item focus effects are in the spell slices; worn item spell effects are ported: `refresh_worn_fx`),
`CalcHeroicBonuses` (data-bucket scaling not ported), `CalcCurrentWeight`, `CalcSTR..CalcCHA` and `CalcMaxHP/Mana/Endurance` through
`eq-formulas` (its `BaseData` gained `hp_regen` and `end_regen`), `CalcHPRegen/ManaRegen/EnduranceRegen` and their caps,
`DoHPRegen/DoManaRegen/DoEnduranceRegen` on the 6 s tic, `CalcRestState`, `Increment/DecrementAggroCount` (computed from the NPC hate lists
once per NPC cycle), `SetHP/SetMana/SetEndurance`, `Mob::SendHPUpdate`, `CheckManaEndUpdate`, the logged-off replenishment and the saved
HP/mana/endurance/RestTimer, and `Client::SetLevel` (level update packet, points, CalcBonuses, HP/mana, who level) with the level-up check of
`SetEXP` used by the kill experience. Not ported: the AA bonuses that have no consumer in this port (`aa_bonuses.rs` lists them; tribute, leadership and the AA bonuses with a consumer are ported), guild events of SetLevel (the `OP_HPUpdate` copies for groups, raids and XTargets are ported).
Kept C++ behaviour: the zone-in profile keeps the saved `cur_hp` (only the mob's HP is clamped).
Pinned in `vitals_tests.rs` (numbers from the C++ source) and by the eq-bot diff harness against the vanilla C++ zone.

### zone player groups (`crates/zone`: groups.rs) - upstream 1d9cb5c, integration-tested
Player groups ported from upstream `zone/groups.cpp`, `zone/client_packet.cpp`, `world/zoneserver.cpp`, `zone/worldserver.cpp`, and `zone/exp.cpp`.
- Ported: Group creation, invite/accept/cancel (`OP_GroupInvite`, `OP_GroupInvite2`, `OP_GroupFollow`, `OP_GroupFollow2`, `OP_GroupCancelInvite`), disband and leave (`OP_GroupDisband`, `OP_GroupUpdate`), leader change (`GROUP_ACT_MAKE_LEADER`), leadership assignment, and disbanding when members fall below minimum or leader leaves.
- Persistence: `group_id` and `group_leaders` database tables updated via `eq-db-repos` queries.
- Servertalk / cross-zone: `ServerGroupIDReply_Struct`, `ServerGroupLeave_Struct`, `ServerGroupJoin_Struct`, `ServerForceGroupUpdate_Struct`, `ServerDisbandGroup_Struct`, `ServerGroupInvite_Struct`, `ServerGroupFollow_Struct`, `ServerGroupFollowAck_Struct`, `ServerGroupChannelMessage_Struct`, relayed through world servertalk to keep in-zone and out-of-zone group state synchronized.
- Group chat: `/gsay` (`CHAN_GROUP`) delivered to all local group members and broadcast across zones via world servertalk.
- Group combat and XP: group HP updates (`send_group_hp_update`) dispatched on client HP changes; group XP split on NPC kill (`Group::SplitExp`) calculated using con, group size, and level proportion, awarding split XP to group members in the same zone.
- Leadership AAs (group): see "Zone leadership AAs" below. Group dynamic zones: see "Zone instances and dynamic zones".
- Tests: `itest_groups.rs` integration test verifying two clients in a zone doing invite, accept, database persistence verification (`group_id`/`group_leaders`), `/gsay` delivery to both clients, NPC kill with split XP awarded and saved, and disband with database cleanup.

### zone small opcodes (`crates/zone/src/ops_ad.rs`) - upstream 1d9cb5c, unit-tested
`OP_Heartbeat`, `ClientTimeStamp`, `CrashDump`, `DumpName`, `OpenInventory`, `ItemViewUnknown`, `WorldUnknown001`, `0x0193`, `GuildPeace` and `GuildWar` are silent arms (upstream returns at once). `OP_ClearSurname` (`ChangeLastName("")`), `OP_SetRunMode` (`Client::runmode`; the endurance regen now uses `runmode && animation != 0 && no horse` as `client_mods.cpp`, not "moving"), `OP_ReloadUI` (guild ranks, members and rank names again), `OP_YellForHelp` (the client id to clients within 100), `OP_PickZone` (size check only), `OP_BookButton` (recipes of the book, one item used up, `OP_FinishWindow`) and `OP_FriendsWho` (`ServerOP_FriendsWho` to world). Not ported when the gap audit ran (it listed them as no-ops, but upstream does work), all ported since: `ChangePetName`, `TaskTimers`, `TradeSkillRecipeInspect`, `AggroMeterLockTarget`, `RemoveTrap` and `UpdateAura` (see "Zone auras, find path and pet rename" for the auras and the pet rename). `LDoNInspect` is ported (see "Client opcodes of the second audit's first packages").

### zone guild bank (`crates/zone/src/guild_bank.rs`) - upstream 1d9cb5c, unit- and integration-tested (scratch `guild_bank` table), not live-tested
`Handle_OP_GuildBank` (promote, view, deposit, permissions, withdraw, split, merge, the acks), `GuildBankManager` (load per guild from `guild_bank`, the RoF2 `OP_GuildBankItemList` window at zone-in and when a member joins a guild in the hall, `OP_GuildBank` item updates to every guild member in the zone). Only in zone 345 (the guild hall, as `GuildBanks` upstream); anywhere else every action is just acknowledged. 40 deposit and 200 main slots (RoF2).
- Kept C++: deposit rules (no-drop, attuned, non-empty bag, temporary, a lore item the bank holds are refused; the item stays on the cursor), the empty-hands and lore rules of a withdraw, the withdraw permission `GUILD_ACTION_BANK_WITHDRAW_ITEMS`, the item update sent to the guild carries the acting member's usable flag, one bank per guild held in memory (a second zone process of the same guild would not see changes).
- Fixed vs C++: (1) `IsGuildBanker` is true for every RoF2 client upstream (`a || b || RoF ? true : false`), so nothing but the withdraw rank was checked: here deposit, view, promote, split, merge and item permissions need `GUILD_ACTION_BANK_DEPOSIT_ITEMS`, `_VIEW_ITEMS`, `_PROMOTE_ITEMS` and `_CHANGE_ITEM_PERMISSIONS`, and a withdraw also honours the item's own permission (banker only = the leader or a member with the banker flag, single member = `who_for`, public, public if usable); (2) areas and slots are bounds checked (the C++ `operator[]` on a map creates rows); (3) a split must leave both halves positive (the C++ takes any quantity and could make a negative stack, a stack of nothing or more than there was); (4) a withdraw of a stack of 0 gives nothing; a stack withdraw is cut to what the row holds; (5) merge persists the merged row (the C++ skips it when the stack fills exactly, so the merged rows vanished at the next load) and never grows a stack past its size; split and merge run in one SQL transaction; (6) the database is written before memory and before the item moves, a failed write refuses the action and the item stays where it was; a withdraw removes the row before the item reaches the cursor (a crash between loses, never duplicates); (7) a permission value above 3 is ignored.
- Not ported: the player event log (`GUILD_BANK_*`), the pre-RoF `GuildBankClear` and per-item packets (RoF2 only), `OP_GuildBank` for clients before RoF.

### zone guild extras (`crates/zone/src/guild_ops.rs`) - upstream 1d9cb5c, unit- and integration-tested
`OP_GuildLeader` (same zone only; `SetGuildLeader` writes `guilds.leader`, makes the old leader an officer without the banker flag and the new one leader and banker, then the refreshes and a rank update to the guild), `OP_GuildStatus` (the string ids 12256 to 12260), `OP_GuildManageBanker` (only the leader changes banker flags, a member changes his own alt flag, others need `GUILD_ACTION_MEMBERS_CHANGE_ALT_FLAG_FOR_OTHER`; the own-name test is the C++ `strncasecmp(name, member, strlen(name))` prefix match, kept) and `OP_BankerChange` (carried and banked coin converted to the fewest coins at a banker within `USE_NPC_RANGE2`; C++ stores the converted platinum in an int32, here it is capped at `i32::MAX`; `POSSIBLE_HACK` player events are not ported). `ServerOP_GuildRankUpdate` now does what `EntityList::SendGuildMemberRankAltBanker` does: `OP_GuildMemberRankAltBanker` to every guild member in the zone, and the rank and guild-show appearance of the member. Kept C++: GuildLeader does not check that the new leader is in the guild.

### zone guilds (`crates/zone`: guilds.rs, `crates/world`: guilds.rs) - upstream 1d9cb5c, integration-tested
Guilds ported from upstream `common/guild_base.cpp`, `zone/guild.cpp`, `zone/guild_mgr.cpp`, `world/wguild_mgr.cpp`, and `zone/client_packet.cpp`.
- Ported: Guild loading (guilds, ranks, permissions from database repositories), `OP_GuildsList` (cereal binary wire serialization) sent at world/zone entry, PlayerProfile/spawn guild appearance updates (`guild_id`, `guildrank`, `guild_show`), `OP_GuildMemberList`, `OP_GuildMOTD`, and `OP_GuildUpdate` (rank permissions and rank names) at zone-in.
- Management & permissions: GM `#guild` command (`create`, `delete`, `info`, `list`, `set`, `setrank`, `setleader`, `help`) and client packet equivalents (`OP_GuildCreate`, `OP_GuildDelete`, `OP_GuildInvite`, `OP_GuildInviteAccept`, `OP_GuildPromote`, `OP_GuildDemote`, `OP_GuildRemove`, `OP_SetGuildMOTD`, `OP_GuildUpdate`). Upstream rank permission evaluation based on bitmask flags (`GUILD_ACTION_*`).
- Live test 3 fixes: `GuildPromoteStruct` had `target`/`name` and `rank`/`myrank` swapped against upstream (target at 0, name at 64, rank 128, myrank 132), so the client's promote asked for rank 0 and was refused as "no permission" even for the leader; `#guild create` sends `OP_GuildsList` to the new leader before the guild id appearance ("You have joined Unknown Guild"); a zone-in for a guild this zone has not cached reads it from the database before the MOTD (an unknown guild still says `ERROR GETTING MOTD!` as upstream). GM `#instance` (create/destroy/add/remove/list) and `#dz` (cache reload/destroy/list/listdb/lockouts remove/makeleader/unlock) are ported (saylinks are plain text; `#dz makeleader` acts on this zone and the database, no world request). An expiring expedition instance sends its members to the dynamic zone's safe return, else to the bind point, exactly as upstream: the safe return is only what a script set with `SetSafeReturn`.
- Cross-zone servertalk: Guild chat (`/gu`, `CHAN_GUILD`) relayed through world servertalk to members across zones; world member presence updates (`OP_GUILD_MEMBER_UPDATE`, `OP_REQUEST_ONLINE_GUILD_MEMBERS`, `OP_ONLINE_GUILD_MEMBERS_RESPONSE`); rank updates, member add/remove, motd refresh, and guild delete synchronization across zone servers.
- Guild halls: nothing upstream is left beyond `Client::SendToGuildHall` (`Server::send_to_guild_hall`), the guild bank and banker flag in zone 345 (zone guild bank), and the `GuildBanks` manager that only zone 345 creates; all are ported (checked 2026-12-03 against `GUILDHALL` uses in upstream zone/, world/ and common/). Guild tributes: see "Zone tribute and guild tribute".
- Tests: Unit tests for rank permission bit calculations and cereal wire serialization in `guilds.rs`. Integration test `itest_guilds.rs` with fake world and two fake RoF2 clients verifying GM guild creation, invite/accept handshake, `/gu` cross-zone chat heard by both, rank promotion, and member removal with database verification against scratch tables (`zz_*`).

### Player death, corpses, consent, drag, resurrection (`crates/zone`: `player_corpse.rs`, `respawn.rs`, `death.rs`, `corpse.rs`) - upstream 1d9cb5c, fake-client and unit tested, not live-tested

- `zone/attack.cpp` - `Client::Death`: the experience loss (`UseDeathExpLossMult` with the 11 percentages and
  `DeathExpLossMultiplier`, else `level * (level / 18.0) * 12000`; `DeathKeepLevel`; none outside
  `DeathExpLossLevel..=DeathExpLossMaxLevel`, for a GM, or when a client or a client's pet kills you) is applied with
  `SetEXP` (a level can drop; `death.rs::set_exp` is the tail of `AddEXP` split out), non-persistent buffs fade
  (`Spells:BuffsFadeOnDeath`), and a non-GM with `LeaveCorpses` at `DeathItemLossLevel` or more (or
  `LeaveNakedCorpses`) leaves a corpse. As in the C++ the corpse takes the dead player's entity id (the other clients
  know the player by it) and the player gets a fresh one at once (the C++ sets 0 and picks one in `ClearHover`);
  `death.rs::client_melee_death` returns the new id and `EntityList::rekey_client` does the move.
- `zone/corpse.cpp` - `Corpse::Corpse(Client*)` (coin unless `RespawnFromHover`, `LeaveCursorMoneyOnCorpse`, every
  possession slot 0..=33 and the 200 sub-slots of every bag, tints, auto-consent of guild and group, decay from
  `Character:CorpseDecayTime`, rez timer from `CorpseResTime`/`DuelCorpseResTime`, the removed slots deleted from
  `inventory` and the cursor saved), `MoveItemToCorpse`, `Save` (a new row and its items, or the row only),
  `Delete`, `Bury`, `Process` (owner-online check through world `ServerOP_IsOwnerOnline`, rez timer pause while the
  owner is offline, `CompleteResurrection`, decay: buried with `Zone:EnableShadowrest` else deleted),
  `LoadCharacterCorpse`/`ZoneDatabase::LoadCharacterCorpses` (at zone boot, unburied rows of this zone and instance, the
  decay time from the row's age), `Summon`, `CastRezz`, `SetRezTimer`, `AddConsentName`/`RemoveConsentName`.
- Looting (`corpse.rs`): a player corpse opens for its owner (`LootRequestType::SelfLoot`) and a GM; the coin goes to
  the player and the row, items leave the rows one by one (`DeleteItemOffCharacterCorpse`), a looted bag brings its
  content (`GetItem`'s bag data), an emptied corpse is deleted at `EndLoot`, the locked flag refuses non-admins.
  Consent does NOT let anyone loot (upstream: `CanPlayerLoot` is the PVP item rule); it lets the consented player
  summon and drag the corpse (`Corpse::Summon`), as in the C++.
- `zone/client_packet.cpp` - `OP_CorpseDrag`, `OP_CorpseDrop`, `Client::DragCorpses` (every Process), `OP_Consent`,
  `OP_ConsentDeny` (`ConsentCorpses`, the 2 s throttle timer starts closed as in the C++, `ServerOP_Consent` and
  `ServerOP_Consent_Response` through world), `OP_RezzAnswer`, `OP_RespawnWindow`; `client_process.cpp`
  `OPRezzAnswer` (marks the corpse rezzed, HP/mana/endurance, resurrection sickness through `land_spell`, the
  experience back with the C++'s `pending / 100 * base` integer math, `MovePC` to the corpse),
  `HandleRespawnFromHover`, `ClearHover`, `SendRespawnBinds` (the two default options, bind and resurrect) and the
  `RespawnFromHoverTimer` in `Process`.
- The rez hook for the spell code: `Server::cast_rezz(caster_id, corpse_entity_id, spell_id)` (`Corpse::CastRezz`) sends
  the offer through world as `ServerOP_RezzPlayer`; `corpse_by_name` finds the corpse entity of a name. A
  resurrection spell (SE_Revive 81 or SE_SummonToCorpse 332) cast at a player corpse now calls it (`spell_corpse.rs`:
  the cast path takes a player corpse as the target of such a spell, in range of the spell, and the landing
  sends the offer).
- Without a world link (tests) consent, the rez offer and the owner check are applied in this zone directly; the C++
  always goes through world.
- Not ported: the graveyard (the zone has none), `#corpse`
  commands, the corpse depop packets to other zones (`ServerOP_DepopAll*` are dropped), `UpdateCharacterCorpseConsent`
  for buried corpses, Become-NPC corpses, `Zone:LevelBasedEXPMods`, `Character:UnmemSpellsOnDeath`, group/raid
  `MemberZoned` on death, EVENT_DEATH on
  players, the corpse light, `AddRespawnOption` scripting, `SPELL_DIVINE_REZ` heals only by id (2738), spell
  `effectdescnum` (a rez spell is recognised by having `SE_Revive` 81, the data has no description number), the
  `RezzPlayerAccept` and `SummonToCorpse` paths, corpse appearance beyond worn materials and tints.
- Kept C++ behavior: the exp loss uses the level after `SetEXP` for `DeathItemLossLevel`; `UpdateCharacterCorpse` writes
  only the row, not the items; the first consent inside 2 s of login is refused; a resurrection with the corpse's
  experience under 100 divides before multiplying.
- Tests: `player_corpse.rs` unit tests (the loss rules and numbers, the rez percentage math, consent matching, the rez
  timer), `itest_player_corpse.rs`: with `EQEMU_SERVER_DIR` (scratch `zz_<pid>_` tables, loopback) a fake client dies to
  an NPC (corpse row with exp, coin and every item including a bag's content, the inventory and coin gone, the exp loss
  saved), is sent to the bind point, zones back, sees the corpse under its old id, loots all of it back (coin, items,
  bag content in `inventory`), and the emptied corpse's rows are deleted; a stored corpse loads at boot and decays into a
  buried row; without a database: consent and drag (a stranger is refused, deny takes it back, no loot for the
  consented), the hover window (respawn window packet, rez offer and answer with the experience back, the timer
  running out).

### zone doors, world objects and ground spawns (`crates/zone/src/doors.rs`) - upstream 1d9cb5c, not live-tested
Ported: `Zone::LoadZoneDoors`, `LoadZoneObjects` (static objects also become doors, as upstream), `LoadGroundSpawns` (50 rows, `max_allowed`
objects each, random position inside the box, respawn timers), `EntityList::MakeDoorSpawnPacket` / `SendZoneObjects` at
`OP_ReqClientSpawn`, doors and objects take entity ids like upstream, `Doors::Process` (close timers, `OP_MoveDoor` for type 40 and trigger
doors), `Doors::HandleClick` (open and close, GM, guild doors, key item in the inventory or on the cursor, lock pick on the cursor, trigger
doors, teleport doors through `OP_RequestClientZoneChange` and the existing `OP_ZoneChange` code), `Handle_OP_ClickDoor`,
`Object::HandleClick` (ground spawn pickup to the cursor with the lore check, the click broadcast, the respawn timer, temporary objects and their
decay; tradeskill containers: `OP_ClickObjectAction` open and close, one user at a time, the items inside and the combine, see "zone tradeskills"),
`Handle_OP_ClickObjectAction`, NPCs opening doors (`Mob::HandleDoorOpen`, `EntityList::OpenDoorsNear`).
Key ring: a door click with the right key adds it to the `keyring` table (unless the door has `nokeyring`; `Client::KeyRingAdd`: not twice, not item 0, "Added to keyring." or the item link with `World:UseItemLinksForKeyRing`), and a locked door with nothing held opens when its key is on the ring ("You got it open!"); the key ring is read from the table on each such click (no in-memory copy). Not ported: lock pick skill-ups and the pick timer, LDoN doors, quest events, player event logs, object
saving, door editing commands, the DROPPED_ITEM / POSSIBLE_HACK player events and EVENT_DROP_ITEM(_CLIENT), `#door`/`#object` dev tools, combining in containers.
Dropping an item on the ground: the RoF2 client sends `OP_GroundSpawn` (upstream registers `Handle_OP_CreateObject` for it) and `Client::DropItem(cursor)` pops the cursor item, runs `SendCursorBuffer` and `SaveCursor` (or clears the slot row), and `Object::Object(Client*, item)` makes a temporary object at the client's x/y/heading (z minus 0.625 of its size for RoF2, then FixZ on the map), named `<idfile>_ACTORDEF` (`IT63_ACTORDEF` without an idfile, the C++ suffix truncation kept), with the 5 minute decay timer; every client gets `OP_GroundSpawn`. A no-drop or attuned item (`CheckNoDrop`, unless `World:FVNoDropFlag` allows) is deleted from the inventory in memory only, as upstream does. Pickup is the existing temporary-object click. A dropped object holds no entity ids, so nothing is added to the removal scrub. Tests: `doors.rs` unit tests and the `itest_items` drop and pick-up rows. Live-tested: not yet.
Kept C++ behaviour: `FindBestZ` replaces a static object's z even when it finds nothing; a ground spawn is sent with object type 0.
Also fixed: the meditate and pick lock skill ids used by the vitals regen.
Pinned in `doors.rs` tests and by the eq-bot diff harness (doors and ground spawns identical to the vanilla C++ zone).

### zone opcodes a real client sends while playing (`crates/zone/src/live_opcodes.rs`, `upstream_opcodes.rs`) - upstream 1d9cb5c, unit-tested, not live-tested
What `Client::HandlePacket` does with each, ported: `OP_SetServerFilter` (`Client::ServerFilter`: the client's filter table; `MessageString` drops a hidden spell damage, melee crit
or spell crit message, the other `FilteredMessage*` calls are not made), `OP_TGB` (`OPTGB`, `Character:EnableTGB`), `OP_WearChange` (relayed to the other clients with the hero forge
model recomputed for the slot), `OP_PlayerStateAdd` / `Remove` (kept in the spawn's `PlayerState` and relayed), `OP_BoardBoat` / `OP_LeaveBoat` (the client's boat id; the movement of a controlled boat is in `OP_ClientUpdate`, see "Player state leftovers"), `OP_AutoAttack2` (nothing, as upstream),
`OP_MercenaryTimerRequest` (nothing without mercenaries), `OP_QueryUCSServerStatus` (`OP_SetChatServer` and `OP_SetChatServer2` with `server.ucs.host` / `port`, `server.world.shortname`
and the mail key, only while the UCS is up),
and, while connecting, `OP_SendTributes` / `OP_RequestGuildTributes` (the `tributes` and `tribute_levels` tables read once, one packet per tribute, the C++ byte order, and the guild
version's cut name and gaps kept; tribute itself is not ported). `OP_FloatListThing` goes to upstream's cheat manager (ported, see the batch 3 notes: the RoF2 client never sends the ghost list it feeds).
`upstream_opcodes.rs` lists the opcodes upstream has a handler for in each state: an opcode in neither list (OP_CharInventory, OP_Unknown, the connecting-only
OP_WorldObjectsSent and OP_SendExpZonein once connected, ...) is dropped by upstream without a word and is now logged only in the `PacketClientServer` category. A wire opcode the
patch file does not name (the 4-byte `OP_Unknown` sent at zone-in) is logged once with its number, to be identified.

### Client opcodes, wave 2 (`crates/zone`: ops_w3.rs, aggro_meter.rs) - upstream 1d9cb5c, unit-tested
`OP_Animation` (`DoAnim(action, speed)` for the client, the spawn id in the packet is not checked, as upstream), `OP_Damage` (the client's own damage packet is relayed to every other client; falling damage, type 0xFC, is not echoed to the sender), `OP_HideCorpse` (`Client::HideCorpseMode`: none re-sends every corpse as `OP_NewSpawn`, all / NPC only / all but group despawn the others' corpses for this client only; a player's own corpses are kept; "looted" is ignored; corpses that spawn later are not hidden, as upstream), `OP_RemoveTrap` (now the real handler, see "Zone auras, find path and pet rename"), `OP_TaskHistoryRequest` (`SendTaskHistory`: the completed task's activities, offset to the 50 most recent), `OP_TradeSkillRecipeInspect` (the recipe's first success item as an item link), `OP_VoiceMacroIn` (`VoiceMacroReceived` -> `ServerOP_VoiceMacro`; world's relay and `OP_VoiceMacroOut` were already there; rule `Chat:EnableVoiceMacros`; kept quirk: a race that is not a player race speaks with its base race value as it is, not as a race index), `OP_Death` (a client at 0 hit points is already dead here, so the packet only validates its size and skill like upstream and does nothing).
**Aggro meter** (`aggro_meter.rs`, `OP_AggroMeterLockTarget`, the once-a-second `ProcessAggroMeter`): the RoF2 target window's aggro bars: `OP_AggroMeterTargetInfo` (lock and target ids) and `OP_AggroMeterUpdate` (secondary, group or raid group members, extended targets; only what changed), rule `Character:EnableAggroMeter`. Deviation: the secondary (next on the hate list) is the entry with the most raw hate, without the smart aggro bonuses, sanctuary, mez and fear of `GetMobWithMostHateOnList`; bots are not in this port.
Still not ported: the mercenary opcodes (out of scope). `OP_UpdateAura`, trap removal, `OP_FindPersonRequest` and `OP_ChangePetName` are ported ("Zone auras, find path and pet rename").
**Task replay and request timers** (`task_timers.rs`, `OP_TaskTimers`; 276 of the 593 tasks of the local content have a replay timer): a solo task's `replay_timer_seconds` starts at its completion (`AddReplayTimer`: the old replay timer of the task or its group is replaced, "You have received a replay timer" line), its `request_timer_seconds` at its acceptance; `AcceptNewTask` refuses a task while a replay or request timer of the task or of its timer group runs ("This task can not be assigned to you because you must wait d:h:m", eqstr 8017 for a replay timer); `/tasktimers` (`OP_TaskTimers`, once a second at most) lists them (eqstr 8987, 8989). Rows are `character_task_timers`. Shared task timers are world's (still not recorded). Tested: the replay row after a completion (`itest_tasks`); the lockout and the listing have no test with a database yet.

### World dynamic zone process (`crates/world`: dz_process.rs, dz.rs; `crates/zone`: dz.rs) - upstream 1d9cb5c, unit-tested, database-tested
`DynamicZoneManager::Process` / `DynamicZone::Process` and `PurgeExpiredDynamicZones`, from the database since world keeps no dynamic zone cache. Every `DynamicZone:WorldProcessRate` (6 s): a dynamic zone with no members, or whose instance expired (or is gone), is deleted (lockouts, members, row) and every zone gets `ServerOP_DzDeleted` once no player is inside its instance (the zone's reload drops it from its cache); with no members and `DynamicZone:EmptyShutdownEnabled` the instance's duration is first cut to `EmptyShutdownDelaySeconds`; an expedition warns its members at 15, 5 and 1 minutes left (`ServerOP_DzExpireWarning`: the zones send `OP_DzExpeditionEndsWarning` and the "only N minutes remaining" line, 2 minute cooldown) and passes the lead to an online member when the leader is gone (`Expedition:ChooseLeaderCooldownTime`). Also: `ServerOP_DzSetSecondsRemaining` (only shortens; rewrites the instance duration and sends `DzDurationUpdate`, the zone of that instance resets its timer), `ServerOP_DzGetMemberStatuses` (replies from the character list: online, offline, in the dynamic zone; this zone port does not ask for it), `ServerOP_DzMakeLeader` (`is_success` is now set: only the current leader, only to a member; it was left as sent) and `DzMovePC` (only a member is moved). The boot purge runs before the instance purge. Not ported: world's cache and its cereal `ServerOP_DzCreated` / `DzGetBulkMemberStatuses`; the leader is checked once a pass (not on each member status change) and only passed to an online member (upstream falls back to any member); never-expiring dynamic zones follow their instance's `never_expires`.

### zone mounts (`crates/zone/src/horse.rs`) - upstream 1d9cb5c, unit-tested, not live-tested
SE_SummonHorse (spell effect 113) on a client: the `horses` row named by the spell's `teleport_zone` becomes a one hit point NPC type ("Unclaimed_Mount", abilities `19,1^20,1^24,1`,
race, gender, texture, mount speed; built once per spell) that spawns at the rider as `<Name>`s_Mount00`; the client mounts it by itself. A rider already on a mount gets "You are already on a
mount" (189); `Client::SetHorseId` removes the old horse; the horse buff fading, or the client leaving the zone, removes the NPC; `BuffFadeBySitModifier` fades the rider's `disallow_sit`
buffs. `Character:NoSkillsOnHorse` stops foraging. Not ported: `Character:PreventMountsFromZoning` and the outdoor check when the mount buff is restored at zone-in,
`Character:DismountWater`, the horse as the rider's pet (it has no owner here), and the no-bind-wound rule.

### zone fishing and foraging (`crates/zone/src/fishing.rs`) - upstream 1d9cb5c, unit-tested, not live-tested
`Handle_OP_Fishing` (an 11 s reuse time; `CanFish`: a pole in the primary hand and bait in the possessions, with `Watermap:CheckForWaterWhenFishing` the rod and line water walk), the
8 s fishing timer of `Client::Process` and `GoFish`: the skill roll (`Int(0,175) < skill`, bait skill added outside the worn slots, halved above 100), the zone's `fishing` table by weight
(`zoneid` or 0, `skill_level`, content filtered; an NPC that rises with `npc_chance`, only where the zone allows combat), the junk list when the table gives nothing
(`Character:UseNoJunkFishing` makes it a fresh fish), the bait used, "You caught ...", the lore check, the item on the cursor and the Fish task activity; a miss can lose the bait,
spill a beer or catch nothing; the pole breaks one time in 50; the Fishing skill-up. `Handle_OP_Forage` (a 50 s reuse time, `Character:NoSkillsOnHorse`) and `ForageItem`: `Int(0,199) <
skill`, `Zone:ForageChance` for the `forage` table (by weight, `level` <= skill) else the eight common foods (`Character:UseForageCommonFood`), the string by item type, the
Forage task activity, the Forage skill-up. Not ported: new tradeskill titles (`CheckItemDiscoverability` and the EVENT_FISH_* / EVENT_FORAGE_* events are ported), the second forage of
`ForageAdditionalItems` (bonuses are not computed) and the water gravity of a fished-up NPC.

### zone global loot (`crates/zone/src/loot.rs`) - upstream 1d9cb5c, unit-tested
`ZoneDatabase::LoadGlobalLoot` reads the enabled `global_loot` rows of the zone at boot (content filtered; the `zone` column is a `|` list of zone ids), `GlobalLootEntry::PassesRules`
checks an NPC (minimum and maximum level, race / class / body type lists with any-of, rare, raid and hot zone as must-be or must-not-be), and `NPC::CheckGlobalLootTables` adds every
passing table with `AddLootTable(table, is_global = true)` (no cash rolled, the coin stays) right after the NPC's own table at spawn, unless the type has `skip_global_loot`. The three
spawn paths (spawn2, quest spawns, `#spawn`) share it. Not ported: the trap spawns that call it (`#show zone_global_loot` and `npc_global_loot` are ported).

### zone guildmaster training (`crates/zone/src/gm_training.rs`) - upstream 1d9cb5c, unit-tested, not live-tested
`Handle_OP_GMTraining` + `Client::OPGMTraining`: for a trainer NPC (class 20..=35) of the client's class (`Character:AllowCrossClassTrainers`) within `USE_NPC_RANGE2`, the
server returns the 448 byte `GMTrainee_Struct` with, for every skill, the cap at `Character:MaxLevel` after the specialization rules (non gnomes get 0 for tinkering), the
upstream ending bytes, and the trainer's welcome speech (strings 1204-1207). `OP_GMTrainSkill` + `OPGMTrainSkill`: needs a training point; a language costs
`(skill - 10)^3 / 100` copper and goes up by one (saved to `character_languages`); a skill must be one the class can have at `MaxLevel` and have a cap at the current
level, a new one starts at the train level, `Skills:MaxTrainTradeskills` / `MaxTrainResearch` / `MaxTrainSpecializations` and the cap stop the training with "more skilled
than I" (12931) from the trainer, the specialization rule (one primary specialization over 50, the others held at 50) applies, the cost is the same cube formula, `OP_SkillUpdate`
and the SoF+ `OP_GMTrainSkillConfirm` go out and a point is spent. `OP_GMEndTraining` always answers `OP_GMEndTrainingResponse`, then the goodbye speech (1208-1211).
Kept C++ behaviour: `SkillCaps::GetSkillTrainLevel` finds the cap row of the maximum level and returns 1 (its loop never changes the key), so a new skill starts at 1.
Not ported: the pre-RoF2 berserker piercing swap (`GrantForage` is ported, see the effect completeness pass below). WP-13 added `RaiseSkillCap` (SE 247, per skill, best AA plus best buff) and the second specialization of `SecondaryForte` (SE 248, AA only) to `GetMaxSkillAfterSpecializationRules`.

### zone item use (`crates/zone/src/item_use.rs`) - upstream 1d9cb5c, unit-tested, not live-tested
`Handle_OP_ItemVerifyRequest` (the RoF2 right-click): `OP_ItemVerifyReply` {slot, 0, target} goes out first, as upstream does, so the client never
waits; then the checks (a missing item prints the red error and deletes the slot, an invalid or detrimental-out-of-combat spell, stun or a cast under
way re-enable the spell bar with `OP_ManaChange`, the slot must be equipment, general or a bag), an augment's click effect replacing the item's, the
out-of-charges (182) and level (136) messages, and the cast of the click effect. The click casts as `#castspell` does (the cast time, no mana); a charge
is used when it lands (`GetItemSlotToConsumeCharge`: not for MaxCharges -1 or an augment). `Handle_OP_Consume` + `Client::Consume`: food and drink add
`CastTime_ * 100` (half when force fed) to hunger or thirst, delete one item, tell nearby clients (strings 1091, 1093) and send `OP_Stamina`; the
"already full" answer is the same packet. The alcohol part of `Handle_OP_DeleteItem` is ported (the drinking message, the Alcohol Tolerance skill-up,
intoxication + `(270 - skill) * 0.111111108 + 10`, clamped 0..200). `Handle_OP_ConfirmDelete` does nothing, as upstream. `Handle_OP_ReadBook` +
`Client::ReadBook` (`books` row by name, the book type and `can_scribe` from `tradeskill_recipe.learned_by_item_id` for items in the possessions
and bags, `GarbleMessage` for a language the character does not know fully) then `OP_FinishWindow`.
Item clicks keep the item's (or its augment's) recast timer (`pTimerItemStart` + recast type, `-item id` for unlinked items; `character_item_recast`; `OP_ItemRecastDelay`), cast the item's `CastTime` (instant when 0) and break invisibility. Review fixes: `OP_Consume` checks the slot and that the item is food/drink, a no-drop item dropped on the ground is removed from the client and database, a lore duplicate is left on the ground, object clicks need a live, non-zoning client within 3D reach, GM training needs the money.
Not ported: bard item clicks that replace a song, spell scrolls and tomes read by
a click (`MemorizeSpellFromItem`, `TrainDiscipline`), charm (scaling) items, the pet target of a click, the EVENT_ITEM_CLICK, EVENT_ITEM_CLICK_CAST and
EVENT_READ_ITEM quest events, the cheat manager, and the player event logs (hunger and thirst tick down, see "Player state leftovers").

### zone GM commands (`crates/zone`: gmcmd.rs, gmcmd_cmds.rs, gmcmd_table.rs) - upstream 1d9cb5c, integration-tested with eq-bot
The `#` command dispatcher of `zone/command.cpp`: `Seperator` (quotes, 10 arguments of 100 bytes), the full `command_add` list with its
default status levels (generated into `gmcmd_table.rs`), `command_init` (the `command_settings` status levels and aliases, the
`command_subsettings` aliases such as `#level` -> `#set level`, new commands inserted and orphans deleted in `command_settings` like
upstream), `command_realdispatch` (refusal text for a status below the command or the sub command, `#help`, GM status 150+ commands logged),
`Client::SendGMCommand`, and the `#set`, `#show` and `#find` parents with their alias rewrite. Commands run from the say channel and, with
`Chat:AlwaysCaptureCommandText`, from every channel. Ported commands: `#zone`, `#goto` (position, target, player in this zone),
`#summon` (target, player in this zone), `#kill`, `#damage`, `#depop`, `#depopzone`, `#repop`, `#summonitem` and `#giveitem` (item ids and
item links), `#npctypespawn`, `#spawn`, `#reload rules|quests` (also `#rq`), `#help`; `#set` level, gm, invulnerable, hide_me, hp, hp_full,
mana_full, endurance_full, skill, exp, aa_exp (aa), time, weather; `#find` item, npctype, zone; `#show` stats, npc_stats, who.
More commands (`crates/zone/src/gmcmd_more.rs`, each with the upstream usage and answers): under `#set` gm_speed, flymode, aa_points, skill_all, skill_all_max, mana, endurance, language,
last_name and anon (the character-id form); under `#show` aa_points, distance, hatelist, inventory (the equip, gen, cursor, poss, bank, shbank, allbank, trade and all scopes; limbo,
tribute and world are not ported), buffs and skills (popup windows through `OP_OnLevelMessage`); under `#find` skill, language, spell and body_type; and `#givemoney`, `#takeplatinum`,
`#removeitem`, `#countitem`, `#emptyinventory`, `#save` (a client), `#nukebuffs`, `#npcsay`, `#npcshout`, `#npcemote`, `#stun`, `#attack`, `#killallnpcs`, `#loc` (the location and the best Z;
no LoS benchmark or water region line), `#scribespell`, `#unscribespell`, `#unmemspells`, `#hp`, `#mystats`, `#myskills` and `#movechar`. `#set gm_speed` and `flymode` write the account
row, `#set last_name` and `anon` the character row. Differences: `#killallnpcs` uses the port's `attack_allowed` (no PvP, so players' pets are spared) and the melee damage path with the Dragon Punch skill; `#movechar` refuses a character that is in this zone (upstream writes the row, and the next save overwrites it); `#givemoney` and `#takeplatinum` take each argument as a u32 like `ToUnsignedInt`; `#save` has no player corpse form.
Gap wave 2 (W2, `gmcmd_rest.rs`, `gmcmd_rest2.rs`): ported `#emote`, `#interrupt` (the message argument), `#aggrozone`, `#doanim` (names and ids, the `animation_names_map` table), `#dye` and `#undye` (`Client::DyeArmorBySlot`, `Undye`; the dye-item rule is honoured),
`#traindisc`, `#untraindisc`, `#untraindiscs`, `#resetdisc_timer` (`LearnDisciplines`, `UntrainDisc*`, `SaveDisciplines`, the discipline timers), `#exptoggle`, `#grantaa`, `#resetaa_timer`, `#clearxtargets` (with its reuse timer), `#illusion_block` (the help popup is sent as plain lines), `#petname`,
`#faction` (review, reset, view), `#faction_association`, `#zone_instance`, `#picklock`, `#disarmtrap`, `#sensetrap` (the checks of the command, then the LDoN chest handlers; the kept C++ quirk that `#sensetrap` goes on after "too far away" is kept), and the world and account commands `#kick`, `#ban`, `#ipban`, `#revoke`, `#suspend`, `#zoneshutdown`, `#zonebootup` (ServerOP packets built like the C++, account rows written directly).
Second W2 slice (`gmcmd_rest3.rs`): `#show` timers (popup), flags, xtargets (the slot list and `<n>` to set the maximum; the XTargetAutoMgr lines are not printed), content_flags, version and uptime (a ServerOP_Uptime to world), and `#set title` and `title_suffix` (the `titles` row is inserted when the owner has none; the world is not told to reload titles, this zone reads them on demand).
Third W2 slice (`gmcmd_rest4.rs`, `gmcmd_rest5.rs`): `#corpse` (delete, deletenpccorpses, deleteplayercorpses, listnpc, listplayer, lock, unlock, removecash, resetlooter, charid, depop and depopall with the bury flag; `inspectloot` and `moveallgraveyard` came with the twenty-ninth slice; lock and unlock only act on player corpses), `#roambox`, `#merchantshop`, `#makepet`, `#ai guard` and `#ai roambox` (consider, faction and spells answer "not ported yet"), `#peqzone` (the character's PEQ flags are read from `character_peqzone_flags` when asked; the invisibility test is left out), `#task` (assign, complete, update, reload, reloadall; show is in the fourteenth slice; uncomplete, purgetimers and sharedpurge came with the twenty-ninth slice; a reload reloads all tasks), `#nudge` (an NPC; a player target came with the twenty-ninth slice), `#enablerecipe`, `#disablerecipe` and `#acceptrules`.
Fourth W2 slice (`gmcmd_rest6.rs`): `#list` (npcs, players, corpses, doors, objects; bots are out of scope; the Goto and Kill saylinks are plain text), `#modifynpcstat` (the 46 stats of upstream's table, applied through the same `modify_stat` as the Lua `ModifyNPCStat`), `#npcloot` (`money` sets the coin, `remove` takes the first entry of an item or every distinct item; `add` and `show` are ported too (`show` in the twenty-ninth slice)), `#feature` and its `#size` alias (every change goes out with `SendIllusionPacket`; upstream sends the face-only ones with `SetFaceAppearance`).
Fifth W2 slice (`gmcmd_rest7.rs`): `#entityvariable` (clear, delete, set, view; on the target or the caller, kept in `quest_prox.npc_vars`, the store the cross zone and world wide messages write; the Lua host's own `entity_vars` map in `quest.rs` is a separate store and is not shared yet), `#zonevariable` (`quest_prox.zone_vars`, names sorted like upstream's `std::map`), `#show zone_variables` and `#show variable` (a row of the `variables` table). The GM command dispatchers now box each link of their chain (`Box::pin`): a debug build overflowed its stack with seven nested async dispatchers.
Sixth W2 slice (`gmcmd_rest8.rs`, `gmcmd_rest9.rs`): `#show spells` (the memorized spells or the learned disciplines, a popup table or lines when it is too long), `#show keyring` (item names; upstream's item links are plain text), `#set ooc_mute` (a `ServerOP_OOCMute` to world), `#wc` (a wear change to everybody; `SetMobTextureProfile` is not ported; fixed vs C++: a slot above the nine armor slots is refused instead of indexing the tint array out of range), `#fixmob` (all twelve types; the Barbarian, Erudite and elf face adjustments keep the upstream use of the tattoo, hair and beard values), `#summonburiedplayercorpse` and `#delpetition`.
Seventh W2 slice (`gmcmd_rest10.rs`): `#set bind_point` (the first bind, through the soulbinder's `set_bind_point`), `#set start_zone` (`binds[4]`, saved with the character) and `#worldwide` (cast, remove, message, move and moveinstance as cross-world messages to every status). `#set time_zone` and `#set date` are in the seventeenth slice.
Stack depth: the GM command handlers of `gmcmd_rest*.rs` are tried by a flat loop (`run_command_rest`, `run_sub_rest` in `gmcmd_rest.rs`), not by dispatchers that call the next one: nested dispatchers stacked their poll frames and overflowed a debug test thread. A test runs the deepest commands on a 1 MiB stack.
Eighth W2 slice (`gmcmd_rest11.rs` to `gmcmd_rest14.rs`): `#guild` (help, list, search and rename with upstream's answers; create, delete, info, set, setleader and setrank run the older handler of `chat.rs`, whose wording differs from upstream's; status, details and test came with the twenty-ninth slice), `#databuckets` (delete, edit and view on the `data_buckets` rows by key and character, NPC and bot ids; the expiry is seconds from now), `#rules` (current, listsets, reload, switch, load, store, reset, get, set, setdb, list and values; the category list is the stock `rule_defaults.rs` table; kept C++ quirks: `listsets` always ends with "There are 0 available Rule Sets." and `switch` prints its `{}` placeholders unfilled) and `#gmzone` (the instance of a zone kept in a data bucket per zone, identifier and version).
Ninth W2 slice (`gmcmd_rest15.rs`): `#chat` (a channel message from ZServer through the world server) and `#set god_mode` (the caller's account row and state, as upstream: it acts on the caller whatever the target is). After this slice (the count of that day; every one of them is ported since, but `#gearup` and the model download, see the slices below) about 45 of the 163 top-level GM commands and about 50 of the sub commands still answered "not ported yet" (door, object, advnpcspawn, tune, scale, push and the like); `#gearup` is intentionally not ported (it downloads SQL from GitHub at run time).
Tenth W2 slice (`gmcmd_rest16.rs`, `eq-log`): `#logs` (list with the plain-text levels, set for console, file, gmsay and discord, reload as a `ServerReload::Type::Logs` to every zone, which re-reads `logsys_categories`; `eq_log::Category::from_index` is new; fixed vs C++: a category id past the last one is refused, upstream indexes the settings array out of range), `#worldshutdown` (now, disable, timer and interval: a `ServerOP_ShutdownAll` to world plus the world wide message), `#shutdown confirm` (this zone ends the way a signal ends it), and `#hotfix`, `#load_shared_memory` and `#apply_shared_memory` (the port keeps no shared memory segment, so each reloads items and spells in every zone; `#hotfix` then says "Hotfix applied" to the guides).
Eleventh W2 slice (`gmcmd_rest17.rs`): `#set crystals` (ebon or radiant on the target, saved and sent) and `#show quest_globals` (the `quest_globals` rows visible to the target NPC, the caller and the zone, each name once; the C++ merges three caches).
Twelfth W2 slice (`gmcmd_rest18.rs`): `#path` (`#path show` removes the old "PathNode" NPCs and spawns one per route node from the caller to the target; the route is the navmesh route without upstream's smoothing and step size). `#push` and `#movement` came in the fifteenth slice (the NPC had no forced movement yet when this slice was written).
Thirteenth W2 slice (`gmcmd_rest19.rs`, `aa.rs`): `#set pvp` (the target's flag, the Discord or Order answer, the appearance and a save; the other player is told which way they now follow) and `#resetaa aa` (Client::ResetAA and its refund through the new `reset_aa`, which `OP_ResetAA` also uses after its own status check; `#resetaa leadership` came with the twenty-ninth slice). `#push` and `#movement` are in the fifteenth slice.
Fourteenth W2 slice (`gmcmd_rest20.rs`, W2b): `#dzkickplayers`, `#serverrules` (the `World:Rules` rule, else the `Rules` variable, one numbered line per `|` part), `#task show` (the saylinks are plain text), `#show emotes` (read from `npc_emotes` by the NPC's new `emoteid`), `#show currencies` (the popup table), `#show spawn_status`, `#set alternate_currency`, `#set adventure_points` and `#set pvp_points` (with `OP_PVPStats`). Upstream has no `#invis` command (`#hideme`, `#set hide_me`), so `#invis` stays unrecognized.
Fifteenth W2 slice (`gmcmd_rest21.rs`): `#push` (the caller's heading sets the NPC's forced delta and `ForcedMovement` 6, which the knockback port moves; the sine is exact, upstream uses a lookup table), `#movement` (packet, rotate, run, stop and walk on an NPC target through the movement manager; `stats` and `clear` are ported too (the movement manager keeps the update statistics)) and `#set animation` (through the same appearance path as `Mob:SetAppearance`).
Sixteenth W2 slice (`gmcmd_rest22.rs`): `#set motd`, `#set server_locked`, `#show ip_lookup` and `#show client_version_summary` (each sends its world packet; the answers come back from world as they already do), `#set auto_login` and `#show auto_login` (the `account.auto_login_charname` column, only with `World:EnableAutoLogin`). Not ported: the `old_command` entity variable that `#set server_locked` reads (it only matters for the old `#lock` and `#unlock` spellings). `#set haste` is in the eighteenth slice.
Seventeenth W2 slice (`gmcmd_rest23.rs`): `#show traps`, `#set date` (sends `ServerOP_SetWorldTime` to world, which syncs every zone; kept C++ quirk: the typed hour gets +1 and the echo prints that hour) and `#set time_zone` (the zone's timezone, saved to `zone.timezone` for the current version, and a time-of-day packet to everyone).
Eighteenth W2 slice (`gmcmd_gap_a.rs`, `gmcmd_gap_b.rs`, `gmcmd_sub_gap.rs`; tried after the other handlers, so a command ported twice runs the older handler): `#corpsefix` (EntityList::CorpseFix), `#flagedit`, `#petitems`, `#refreshgroup` (the group is read again from the database), `#dbspawn2` (ZoneDatabase::CreateSpawn2), `#delacct`, `#fleeinfo`, `#mysql`, `#npccast`, `#raidloot`, `#suspendmulti`, `#zsave` (Zone::SaveZoneCFG); `#set class_permanent`, `gender_permanent`, `gm_status`, `loginserver_info`, `password`, `race_permanent`; `#show aas`, `group_info`, `petition`, `petition_info`, `quest_errors`, `recipe`, `spells_list`, `zone_data`, `zone_loot` (item links through `item_link_loot`, upstream's `SayLinkLootItem`). Kept C++ quirks: `#suspendmulti` with 0 days writes status -1 with an end time of now while it says the suspension is lifted, and its loop ends at the first account kicked in this zone; `#set gm_status` counts an account that already has the status as a failure and looks the account up with an empty loginserver name. Differences: `#npccast` does not find a corpse as the spell's target; `#suspendmulti` escapes the names (upstream does not); saylinks are plain text. The tests run without a database, so the database paths are only covered on their failure branches. Three fixes came with this slice: `ServerOP_CameraShake` of `#camerashake` is `ServerCameraShake_Struct` (u32 duration, f32 intensity; it was two i64), `OP_VoiceMacroOut` is the 140 byte `VoiceMacroOut_Struct` (type at 64, voice at 72, macro number at 76; it was 76 bytes), and the zone time text follows `Strings::ZoneTime` (two digit hour, 12 for a multiple of 12, PM from hour 13).
Nineteenth W2 slice (`gmcmd_rest24.rs`, W2b): `#show peqzone_flags` and `#set haste` (the client keeps `extra_haste`, read at zone entry and saved to `character_data.extra_haste` with the Save flag; the haste formulas already add it; kept C++ quirk: the answer prints `%%`).
Twentieth W2 slice (`gmcmd_rest25.rs`): `#set hero_model` (OP_WearChange per slot; Fixed vs C++: no target no longer dereferences null; not ported: `SetMobTextureProfile`) and `#set temporary_name` (an NPC target through `TempName`; a player target too). The gap handlers of `gmcmd_gap_a/b` and `gmcmd_sub_gap` now run behind one small future (`run_command_gaps`, `run_sub_gaps`): awaited inline they overflowed the 512 KB test stack of `castspell_runs_on_a_512_kb_stack`. Intentionally not ported: the model download of `#door` and `#object` (`tool_game_objects.sql` from GitHub at run time, like `#gearup`). `#show npc_type`, `#show aggro`, `#randomfeatures` and `#augmentitem` followed in the twenty-first slice onwards; what is left is in "Still open after the W2c slices".
Twenty-first W2 slice (`gmcmd_rest26.rs`, W2c): `#show npc_type [ID]` and the full NPC form of `#show stats` / `#show npc_stats` (`Mob::ShowStats` of a NPC, upstream print order and formats; the to-hit, defense, offense, haste lines come from the formulas crate), `#show aggro [distance] [-v]` (`EntityList::DescribeAggro` over the NPC list), `#randomfeatures` (`Mob::RandomizeFeatures`: per-race ranges and the order of the random draws are the C++ ones, sent as an illusion), `#show zone_global_loot` and `#show npc_global_loot` (popup tables; `GlobalLootEntry` keeps `id` and `description`), `#augmentitem` (a no-op here; the sealer came with the twenty-sixth slice). Not ported inside the NPC stats: charmed stats block, proximity block, quest globals (prints Disabled), ammo file (prints IT10), charisma and stamina (0), the NPC's own pet line. Kept C++ quirk: the `Spawn | Raid` stats line passes a third format argument that fmt ignores.
Twenty-second W2 slice (`gmcmd_rest26.rs`, W2c): `#show zone_points` (virtual and client side zone points with the corner marker NPCs, race 2254; `NPC::SpawnNodeNPC` / `SpawnZonePointNodeNPC` as `spawn_node_npc`; the "Goto" saylinks are plain `#goto x y z` text), `#show proximity` (clears old marker NPCs; a NPC's proximity box is not ported, so nothing is drawn), `#set name` (`Client::ChangeFirstName`: 4-15 letters, no letter three times in a row, `name_filter`, taken character and pet names, then the rename, save, account `charname`, `OP_GMNameChange` to all; not ported: `SendRename`), `#set checksum` (copies the account CRCs into `variables`, reloads rules and variables globally), `#devtools` (menu with plain text links; the menu and window flags live on the client for the session, the `<account>-dev-tools-disabled` data bucket is not written), `#appearanceeffects` (set, remove, view, `OP_LevelAppearance`; the saved effect list is on `MobState`; not ported: re-sending saved effects to a client that zones in later), `#profanity` (add, clear, delete, list, reload over `profanity_list`, `ServerOP_RefreshCensorship` to the world; the zone reloads its list, see "World CLI, content routing, LSPX, profanity, garbling, raid notes"; Fixed vs C++: the word is escaped in the SQL). `#show server_info`, `#show network` and `#show network_stats` (operating system, CPU and stream manager statistics) came later. `#show zone_data` was already ported in `gmcmd_sub_gap.rs`.
Twenty-third W2 slice (`gmcmd_rest26.rs`, W2c): `#editmassrespawn` (the search is a `LIKE`, `=` for an exact name; apply updates `spawn2.respawntime` and repops the zone; Fixed vs C++: the search text is escaped and the update reads the ids through a derived table), `#spawneditmass` (`respawn_time` only, like upstream; kept C++ quirk: `GROUP BY npc_types.id` keeps one spawn2 row per NPC type), `#npceditmass` (the two columns are checked against `INFORMATION_SCHEMA` before they are pasted into the SQL; the value is escaped), `#lootsim` (rolls the table and the zone's global tables N times on a NPC of the type; the rolled count of an item is the number of loot entries it got; not ported: the loot log switch). The saylinks of these commands are plain text.
Twenty-fourth W2 slice (`gmcmd_rest26.rs`, W2c): `#bugs` (close, delete, review, search, view over `bug_reports`; plain text links), `#parcels` (`listdb`, `listmemory`, `add` with the money item 99990 and the stack and charge caps, the parcel event, `ServerOP_ParcelDelivery`; kept C++ quirk: `details` is in the usage and does nothing; Fixed vs C++: the "quantity too large" answer fills its placeholders), `#copycharacter` (`Database::CopyCharacter`: every row of the character tables, re-keyed to a new id in one transaction; Fixed vs C++: a NULL column is copied as NULL, upstream writes the text 'null', which a strict SQL mode refuses for `deleted_at`; and `mail.msgid` is an auto increment that upstream does not zero, so a copy of a character with mail died on the key, here it gets a new msgid; not covered by a test against a real database), `#evolve` (`item` and `target`; Fixed vs C++: an item without the evolve timer printed through `std::map::at` which throws, here `Timer | false`), `#interrogateinv` (`Client::InterrogateInventory`: the error rules by head slot and depth over worn, general, cursor, bank, shared bank, trade slots and the cursor queue; not ported: the world-container items of an open tradeskill object, tribute slots, the per-client interrogation flag, which always reads FALSE because the command never trips it).
Twenty-fifth W2 slice (`gmcmd_rest26.rs`, W2c): `#advnpcspawn` (addentry, addspawn, clearbox, deletespawn, editgroup, editrespawn, makegroup, makenpc, movespawn, setversion; kept C++ quirks: the sub command is matched by `find`, and the box edit answers to `editgroup` while the usage says `editbox`; Fixed vs C++: `addspawn` passes a null NPC upstream and reads its spawngroup id (a crash), here the spawngroup is argument 2 with a 1200 s respawn; the spawngroup name of `makegroup` is escaped; the id of a new spawngroup is read back by name) and `#invsnapshot` (help, gcount, gclear, capture, count, clear, list, parse, compare, restore over `inventory_snapshots`; kept C++ quirk: the two `compare` queries join on columns that do not exist, so they fail, are logged and list nothing; restore flushes the queued inventory writes, takes a pre-restore snapshot, replaces the `inventory` rows and world-kicks the client).
Twenty-sixth W2 slice (`gmcmd_rest26.rs`, `npc_scale.rs`, W2c): the augmentation sealer (`Object::HandleAugmentation`: a world container or a sealer bag of the inventory, insert and the solvent or distiller removal, the sealer cleared and the results pushed to the cursor; `#augmentitem` now calls it with the open tradeskill object as upstream; the four item quest events of the augment and unaugment paths are raised since WP-EV) and the NPC scale manager (`npc_scale_global_base` loaded once at zone boot, `ScaleNPC` when an NPC spawns, `GetNPCScalingType`, `GetClassLevelDamageMod`, the static and dynamic base scaling of an NPC type, `#scale`). The NPC type's combat data now carries stamina, charisma, hp regen, hp regen per second, spell scale and heal scale, `ModifyNPCStat` knows `sta`, `wis`, `cha`, `slow_mitigation`, `hp_regen`, `hp_regen_per_second`, `spellscale`, `healscale`, and `#show stats` prints them. Not ported: the `modify_stat_<name>` entity variables ScaleNPC leaves (only `ResetNPCScaling` reads them), `skip_auto_scale` (no column), the NPCScaling log lines.
Twenty-seventh W2 slice (`gmcmd_rest27.rs`, `gmcmd_rest28.rs`, `eq-stream`, W2c): `#show network`, `#show network_stats`, `#show server_info` and `#tune`. `eq_stream::Connection` now keeps the `ReliableStreamConnectionStats` counters (sent and received bytes, bytes before encode and after decode, min, max, last and rolling average ping, the sync packet counts of the stat request and response, resent packets, fragments and non-fragments, dropped datarate packets, the datarate budget left) and `Connection::stats()` returns them. `#show network` prints the manager options (the C++ defaults where this stream has no option: max connection count, simulated loss, tic rate), `#show network_stats` prints the C++ table; `#show server_info` prints the machine (architecture), system (OS family), process id and CPU count from std and `n/a` for what std cannot read (OS release and version, CPU model and speed, RSS and system uptime outside Linux `/proc`). Kept C++ quirk: the percent signs of the network stats are `%%` because the popup text is not a printf format. `#tune` (`stats`, `FindATK`, `FindAC`, `FindAccuracy`, `FindAvoidance`, A/D, interval, loop max, override, info level) runs the same Monte Carlo as upstream over the formulas crate (`avoid_damage`, `check_hit_chance`, `melee_mitigation`, damage table, the outgoing hit mods without critical hits), with the AC and accuracy overrides and additions applied to the defender's `ac_sum` and the attacker's to-hit. Kept C++ quirks: `Tuneoffense` never uses its ATK override and `Tunecompute_defense` never reads its avoidance override, so `FindATK` and `FindAvoidance` never change a result and run to their loop limit; the `Parse ended at AVOIDANCE ADJUSTMENT` line swaps the name and the percent. Fixed vs C++: the `SET NPC 'ATK'` line cast the defender to a NPC (a client: undefined), here it adds to the attacker's ATK. Not ported in tune: a client's heroic stat additions and shield equip damage mod, the strike-through roll, the NPC pet half-damage against clients.
Twenty-eighth W2 slice (`gmcmd_rest29.rs`, W2c): `#door` (create, model, opentype, setincline, setinclineinc, setinvertstate, edit with the move, heading and size steps and the four helper marker NPCs, drawbox, save, the model lists over `tool_game_objects`; the saylink menus are plain text `label (#cmd)`; the door a GM works on is kept per client in `Server::gm_tools`) and `#object` (add, delete, edit, icon, incline, model, move, rotate, save, size, solid_type, type, undo, the subcommand help; saving a locked static object turns it into a door as upstream), `#movement stats` and `#movement clear` (the counters of `deliver_updates`: updates sent, by heading, movement, position), and the faction standing line of `#show aggro -v` (from `npc_faction_entries`). Not ported: the `tool_game_objects` download (the commands print a note when the table is missing), the line-of-sight test of `Doors::IsDoorBetween` (only the drawbox corners), the `LoadZoneDoors` reload of `EntityList::CreateDoor`, the `#object` branches that read an unselected object from the database (upstream dereferences a null pointer there first). Kept C++ quirks: `#object add 0` becomes type 255 before its type 0 note is tested, `#object model` changes only a local copy (the object keeps its model). Fixed vs C++: a selected object that is no longer in the zone answers "You do not have a valid selected object." instead of dereferencing null; `#object undo` selects the reloaded object (upstream leaves the selection on the removed one).
Twenty-ninth W2 slice (`gmcmd_rest30.rs` to `gmcmd_rest33.rs`, W2d, the last sub commands): `#corpse inspectloot` and `#npcloot show` (`Corpse::QueryLoot` and `NPC::QueryLoot`: the loot lines with their saylink, the money line), `#corpse moveallgraveyard` (`EntityList::MovePlayerCorpsesToGraveyard`: the corpse is saved, its row goes to the zone's `graveyard` point or, in an instance without one, to the non-instanced zone; the instance shutdown uses the same function; `SendWorldSpawnPlayerCorpseInZone` is sent for each moved corpse, see WP-10), `#ai consider`, `#ai faction` and `#ai spells` (`NPC::AI_AddNPCSpells` is now `npc_load_spell_list`), `#task uncomplete` (rows and the in-memory list), `#task purgetimers`, `#task sharedpurge` (the `confirm` link is plain text, the purge itself is world's), `#guild status`, `#guild details` (the `guild_permissions` rows read for the function lines; kept C++ bug: the `{db_id}` header line prints its braces; not ported: `GetGuildListDirty`, always false) and `#guild test` (the C++ body is commented out), `#resetaa leadership`, `#nudge` of a player (a position update to every client, the mover included), `#grid show` and `#grid hide` (race 2254 marker NPCs named by `Strings::NumberToWords`, stacked nodes three units higher; the C++ keeps the grid in the entity variable `grid_id`, here `Server::gm_tools.grid_nodes`), `#npcedit alt_currency_id`, `featuresave` (the live gender, texture, helm texture and size; the face, hair and beard columns are the type's own, so they stay) and `setanimation` (the spawn2 rows of the group, the NPC's appearance), `#set zone` (clipping, color, header, locked, safe_coordinates, sky and underworld: the `NewZone_Struct` of the zone changes and goes to every client; `locked` is `ServerOP_LockZone` to world; kept C++ order: `header` sends the old struct before it reloads the config; not ported: `ZoneStore::LoadZones`), `#show zone_status` (`ServerOP_ZoneStatus` to world, which answers), `#show inventory` with every scope (limbo is the cursor queue behind the first item, slots 14000 and up, kept C++ quirk: those lines print the item id before the link; tribute; world is the open tradeskill container; fixed vs the earlier port: the empty answer is upstream's "No items found."), `#goto` of a player in another zone (`Client::GotoPlayer`: a character that logged in within ten minutes, from the database, the instance is joined) and `#summon` of one (`ServerOP_ZonePlayer` to world, "World server is currently disconnected." without a link), and `#reload` with every `ServerReload::Type` (the slug of each name, `#reload` lists them, "Attempting to reload [Name] locally from command [...]"; this zone reloads at once for a local request and asks world for a global one). What each type does here: AA data, content flags, base data, skill caps and the faction tables (one `CombatData` load), doors, objects, ground spawns and static zone data (`Zone::ReloadStaticData`: zone points, traps, ground spawns, objects, doors, the zone config), maps, merchants, NPC spells (every standing NPC's list again), tasks (the clients' states are saved and read again), traps, variables, world repop (quests and a repop), world repop with respawn (and the spawn timers), zone data (the zone table and the zone config) and zone points, alternate currencies, commands, level EXP mods, loot, NPC emotes, veteran rewards, and blocked spells (only in a zone that has none, as the C++). Nothing to reload (read from the database when used, compiled in, or no Perl): data bucket cache, DZ templates, opcodes, Perl export settings and titles. Not ported: the `<type> reloaded for <zone>.` emote to the GMs, the despawn packets of removed objects and traps, `SendAlternateAdvancementStats`. Live database checks (`itest_gm_edit.rs`, `zz_` scratch tables made `LIKE` the real ones; the real data is never written): `#copycharacter` copies a real character through every table of the character list (rows of each table equal, a second copy of the same name refused), `#npceditmass`, `#editmassrespawn`, `#spawneditmass`, `#dbspawn2`, `#advnpcspawn` (addentry, addspawn, clearbox, editgroup, deletespawn), `#door` create and save, `#object` add and save, and the three new `#npcedit` sub commands write the rows the C++ writes; none needed a fix. Kept C++ quirks found by those tests: `#npceditmass` lower cases the column value but not the search value (a capital in the search never matches); `#advnpcspawn editbox` only prints the usage (the code looks for `editgroup`); the first `#object save` of a new object with a free id says "has been saved" ("created" is only for a row saved without an id).
`#set temporary_name` renames a player too, as upstream (`Mob::TempName`: the mob name changes and goes to every client, the saved `pp.name` stays).
Still open after the W2d slice: `#gearup` (since ported in `gmcmd_gearup.rs`; only the runtime GitHub SQL download stays out) and the model download of `#door` and `#object` (left out on purpose).
Kept C++ quirks: `ZoneDatabase::EnableRecipe` and `DisableRecipe` return false after a good UPDATE, so `#enablerecipe` and `#disablerecipe` always say "failed to be enabled/disabled" while the row is changed; `#update` of `#task update` runs on the caller, not the target; `#sensetrap` carries on after "too far away"; `#roambox set` formats its numbers like `{:2f}` (six decimals). `#gearup` is intentionally not ported (it downloads SQL from GitHub at run time).
Differences: `#grantaa` keeps the upstream text without a space before "except for grant only AAs"; `#petname` always renames (upstream's "restore the original name" branch is unreachable because `arg[1]` is never null); learnable disciplines skip the `Spells:EnableSpellGlobals/Buckets` checks; `#faction review` shows the reset link as plain text; the `#faction reset` combat test counts NPCs that hold the player on their hate list. Still "not ported yet" after that round (all but `#gearup` and the model download are ported since, see the twenty-second to twenty-ninth slices): see `gap_W2_20261202.md` (builders such as `#door`, `#object`, `#advnpcspawn`, `#tune`, `#rules`, `#task`, `#guild`, `#corpse`, `#list`, `#peqzone`, `#push`, `#nudge`, most `#set`/`#show`/`#find` sub commands); `#gearup` downloads SQL from GitHub and is left out on purpose.
Not ported: see "Still open after the W2d slice" above for the commands. Also not ported: `#reload` of anything the zone cannot swap itself (the C++ asks the world server, here this zone reloads at once), 
the faction argument of `#npctypespawn`,
the gender autoselect of `#spawn`, saylinks in answers (plain text), `EVENT_COMMAND` and `EVENT_GM_COMMAND` quest events, `MovePC` details (pets following, dragged corpses,
traders), the hide-me respawn packet when un-hiding. `#kill` uses the spell damage path (no killer). The GM command player event log is ported (W5), and so are `#worldshutdown`, `#shutdown`, `#set time` to the world and the zone sharding in `MovePC`.
Fixed on the way: `STATIC_COMMAND_SUBSETTINGS` (`eq-db-repos`) now equals the 128 rows of upstream's `command_subsettings_repository.h`
(34 were missing, e.g. `#gm`, `#hideme`, `#invul`, and several aliases differed, e.g. `#heal`).
Tested: unit tests (parser, status refusal, help, alias without a settings row) and the eq-bot full flow with a player account (refused:
`#kill`, `#summonitem`, `#repop`, `#level`; `#help` and unknown commands answer) and a GM account (status 255: about 25 commands).

### Zone GM client opcodes (`gm_opcodes.rs`)

Upstream: `client_packet.cpp` `Handle_OP_GMToggle`, `GMHideMe`, `GMLastName`, `GMEmoteZone`, `GMKick`, `GMKill`, `GMGoto`,
`GMSummon` (`client_process.cpp` `OPGMSummon`), `GMFind`, `GMServers`, `GMBecomeNPC`, `GMDelCorpse`, `GMSearchCorpse`,
`GMNameChange`, `GMZoneRequest`, `GMZoneRequest2`; `worldserver.cpp` `ServerOP_ZonePlayer`, `ServerOP_KillPlayer`,
`ServerOP_GMGoto`.
- Every opcode that changes anything first checks `GetGM()`: a player is told "Your account has been reported for hacking."
  and nothing happens (the POSSIBLE_HACK player event is not written). A wrong packet size is ignored even from a GM.
  `OP_GMSummon` needs status 80 for a mob or player (a corpse may be summoned by anyone, the corpse decides) and
  `OP_GMServers` is world's to refuse, as upstream. Deviations: `OP_GMSearchCorpse` also needs a GM (upstream lists any
  corpse for anyone who sends it), and the name change token form of `OP_GMNameChange` (`AltChangeName_Struct`) answers
  "ineligible" (`ChangeFirstName` and the `name_change_allowed` bucket are not ported).
- /toggle (tells), /hideme (`set_hide_me`: the `hideme` account column, the spawn removed or shown to players of a lower
  status), /lastname (`change_last_name` to everyone), /emote (the zone, `^` splits lines), /kick and /kill of a player here
  (the packet goes to them), of an NPC (killed), or by world (`ServerOP_KickPlayer`, `ServerOP_KillPlayer`), /goto a mob here
  or by world (`ServerOP_GMGoto`), /find, /servers (`ServerOP_ZoneStatus`), /becomenpc (the flag and level are kept in
  `Client::become_npc`; the upstream rules it turns on are not ported), /delcorpse, /searchcorpse (a popup, up to ten
  corpses), /name (`character_data`, `name_filter`), /zone (`GMZoneRequest`: the safe point; `GMZoneRequest2`: zones to it).
- World to zone: `ServerOP_ZonePlayer` (a summon or goto of a player here, instance assignment not ported), `ServerOP_KillPlayer`
  (a rank under the victim's does not kill) and `ServerOP_GMGoto` (answered with a ZonePlayer).
- Tests: unit tests in `gm_opcodes.rs`: a player is refused every opcode, wrong sizes, and what a GM can do.

### Zone petitions (`petitions.rs`)

Upstream: `client_packet.cpp` `Handle_OP_Petition*`, `zone/petitions.cpp`, `EntityList::SendPetitionToAdmins`,
`worldserver.cpp` `ServerOP_Petition`.
- /petition (needs the world link; one per account; the row is keyed by the character id; the "has made a petition" emote goes
  to status 80 and up), PetitionBug (declined), PetitionQue and PetitionRefresh (no-ops, as upstream).
- CheckIn (urgency 0-2, last GM, GM text), Checkout (the `Petition_Struct` goes to the GM), UnCheckout and Resolve need a GM;
  Delete is for the petition's owner or a GM. Upstream checks nothing; a player gets "Your account has been reported for hacking."
  Unknown petition numbers and wrong sizes are ignored (upstream dereferences a null on CheckIn).
- The `petitions` table is the list: no per-zone copy, so there is nothing to re-read on `ServerOP_Petition` (the zone logs it);
  after every change the GMs here get `OP_PetitionUpdate` and world gets a `ServerOP_Petition`.
- Structs are laid out for an 8 byte `time_t` (`Petition_Struct` 2232, `PetitionUpdate_Struct` 192).
- Tests: unit tests in `petitions.rs` (a player refused every GM op, sizes, unknown petitions, the admin update).

### Lua quest API, second slice (`crates/eq-quest-lua`: api.rs, `crates/zone`: quest_api.rs, trade.rs) - upstream 1d9cb5c, unit- and integration-tested with original scripts
Chosen by counting calls in a large set of existing quest scripts (counts only, nothing copied). **Events** now bound with
their upstream argument tables: trade (`e.trade.item1..4`, `platinum/gold/silver/copper`, `self`, `other`), attack, combat (`e.joined`), aggro, slay,
npc_slay, waypoint_arrive/depart (`e.wp`), signal, hp (`hp_event`/`inc_hp_event`), enter/exit, click_door (`e.door:GetDoorID()`), loot (`e.item`,
`e.corpse`), zone, level_up, killed_merit, cast_on (`spell`, `caster_id`, `caster_level`, `target_id`), task_* (names and ids only); every id equals
`QuestEventID`. **Raised by the zone**: trade (new minimal NPC give window), combat and aggro (the NPC's first hate: joined only; leaving combat is not
raised), slay (an NPC killed a player), signal (`eq.signal`, `NPC:SignalNPC`), hp (`eq.set_next_hp_event`, checked after damage like
`Mob::SendHPUpdate`), waypoint_arrive (when an NPC reaches a grid point; it also fires for the first point after a spawn), click_door, level_up
(kill experience). Bound but not raised yet: npc_slay, waypoint_depart, loot, zone, killed_merit, cast_on (attack, enter/exit with the proximities and the task events are raised since).
**Methods** (`Ent` userdata, snapshot reads, queued writes): GetX/Y/Z/Heading, GetCleanName, ID, GetMaxHP, GetHPRatio, GetRace/Class/Gender/BodyType/
Size, GetTarget, GetOwner, GetHateTop/GetHateRandom (rotates with the clock, no RNG), CountHateList, WipeHateList, AddToHateList, CalculateDistance,
IsClient/IsNPC/IsCorpse/IsPet/IsEngaged, CastToClient/NPC/Mob, GetGrid, GetSpawnPoint*, Depop, SetHP, SetLevel, GMMove/MoveTo (teleports), SignalNPC;
CastSpell and Faction are applied through the zone (`quest_cast_spell`, `set_faction_level2`); Client: HasItem, GetGM, CharacterID, AccountID, MovePC, GiveCash, QuestReward (numbers or
table); Ding and GotoBind do nothing. **`eq.*`**: spawn2 and unique_spawn (npc type, place and grid, walked when non-zero / positive for unique_spawn; `guard` is unused upstream too. The NPC is made after the event under an entity id reserved when the script calls (`EntityList::reserve_spawn`, which `get_free_id` skips), so the script gets that NPC back and what it tells it applies once it exists; unique_spawn hands back the NPC of the type that is there or already promised. Deviations: reads on the new NPC before the event ends see an empty mob, and an unknown npc type still hands the script an id (upstream: nil); the zone-suspend skip is not ported),
depop, depop_all, depop_with_timer, signal (`QuestManager::signalwith`: a signal timer, the wait in ms or none,
checked each `QuestManager::Process` pass, which then signals every NPC of the type as `EntityList::SignalMobsByNPCID`; deviation, as for
`NPC:SignalNPC` here: the event runs at once instead of through the NPC's `signal_q`, one per `NPC::Process`), ChooseRandom (clock based), get_entity_list (GetNPCByID, GetMob(id | name) and GetMobID as
`EntityList::GetMob`: NPCs and clients, then corpses, names case-blind; GetMobByNpcTypeID,
IsMobSpawnedByNpcTypeID, GetNPCByNPCTypeID, GetClientByID/Name, GetNPCList, GetClientList, GetRandomClient), say_link and silent_say_link
(`Saylink::Create` / `Silent`: the phrase's `saylink` row, inserted when missing, and the RoF2 link with item 0xFFFFF and the row id in
augment 1, or 2 when silent; an empty link name is the phrase. Phrase ids are cached per saylink table like `g_cached_saylinks`; with no zone
to ask, as in unit tests, the script gets the link name), set_global/delete_global/get_qglobals and target_global (`quest_globals`: ids from the running quest's owner npc type, initiating client's character or minus the npc type, and zone, widened by the option bits; `QGVarDuration` expiry; get_qglobals merges the npc's, the character's and the zone's rows, later winning a name, as `QGlobalCache::GetQGlobals`. Shortcut: every call reads or writes the table, upstream's per-mob/zone caches and the ServerOP_QGlobalUpdate/Delete broadcasts they need are not ported, so a change made in another zone is seen at once where upstream could serve a stale cache), zone_emote and world_emote (this zone),
set_next_hp_event, set_next_inc_hp_event, get_zone_short_name/id/instance_id/instance_version/long_name, get_rule, debug, seconds, commify, split,
stop_all_timers, has_timer, attack, move_to (teleport), is_npc_spawned. **Saylink injection** (`InjectSaylinksIfNotExist`, `saylink_inject.rs`): `[text]` becomes a saylink in `Mob:Say(msg)` (`Chat:AutoInjectSaylinksToSay`; `Say(msg, language)` is a channel message upstream and is not injected) and in `Mob:Message`/`Client:Message` and `EntityList:MessageClose` (`Chat:AutoInjectSaylinksToClientMessage`); not in Shout, Emote, MessageGroup or the other entity-list messages, as upstream. C++ quirks kept: an unclosed `[` drops the text after it, a space touching a bracket and a `[`/existing link inside the brackets end the attempt, empty `[]` is left alone. `ItemInst`: GetID, GetCharges, GetName, IsStackable, GetItem, GetAugment (`ItemInstance::GetAugment`: the socket's item for a common item, else null), `valid`, `null`.
**Client:HasSkill** (`Client::HasSkill`: a skill value above 0 and `CanHaveSkill`, a cap above 0 for the class at `Character:MaxLevel`;
the pre-RoF2 berserker piercing swap does not apply to RoF2 clients). **EVENT_TICK, Corpse:Delete** (eq-quest-lua lib.rs / api.rs, zone spell_effects.rs / quest.rs / npc.rs): every NPC has the 6 s `tic_timer` of NPC::Process; when it fires and `HasQuestSub(npc_type, EVENT_TICK)` (asked once per NPC type per quest engine, so a reload asks again) the NPC gets `event_tick` (id 80, no extra fields). `Corpse:Delete()` is `Corpse::Delete`: a player corpse's rows go and the corpse depops on its next Process, an NPC corpse just depops. **Corpses for scripts** (eq-quest-lua api.rs / host.rs, zone quest_api.rs): the event snapshot carries the zone's corpses (name, position, player or NPC, the owner's character id); `EntityList:GetCorpseList` (corpse_list), `GetCorpseByID(id)` (corpse_list only, a null corpse otherwise), `GetMobList` (mob_list: NPCs and clients, ordered by entity id here, unordered upstream), `Entity:IsPlayerCorpse` / `IsNPCCorpse`. **eq.handin** (eq-quest-lua handin.rs / api.rs): `QuestManager::handin(required)` is the running NPC's `CheckHandin(initiator, {}, required, {})` on the bucket FinishTrade started before EVENT_TRADE (so a second call cannot take the same item again; outside a trade nothing was handed in and it is false); false without an owner NPC or an initiator; a non-table argument is false here (upstream's luabind iteration of it is undefined). **Buried player corpses** (eq-quest-lua api.rs, zone data_bucket.rs / player_corpse.rs): `eq.get_player_corpse_count(char_id)` / `get_player_buried_corpse_count(char_id)` count the rows (0 for char id 0); `eq.bury_player_corpse(char_id)` is `QuestManager::buryplayercorpse`: GetFirstCorpseID (the oldest unburied by time of death) and BuryCharacterCorpse on the quest thread, true when there was one, then after the event the corpse in this zone is saved and depopped, or, when it is elsewhere and the character's client is here, ServerOP_DepopPlayerCorpse goes to world (upstream dereferences a null client when the character is not in the zone either; nothing is sent then here; this zone ignores that packet from world, as it did before); `eq.summon_buried_player_corpse(char_id, x, y, z, h)` is `SummonBuriedCharacterCorpses`: the oldest buried row is loaded at the position with a fresh `Character:CorpseDecayTime` decay, sent as OP_NewSpawn and unburied into this zone (returns nothing, as the Lua wrapper drops the result). The summon is covered by the engine test only (no database-backed test). **LDoN and raid lookups** (eq-quest-lua api.rs, zone quest.rs / quest_api.rs): `Client:GetLDoNWins` / `GetLDoNLosses` (the five themes summed as uint32, read back as int), `GetLDoNWinsTheme` / `GetLDoNLossesTheme` / `GetLDoNPointsTheme(theme)` (0 outside GUK..TAK) read the live profile on the zone thread; `Client:UpdateLDoNPoints(theme, points)` and `eq.add_ldon_points(theme, points)` run the ported `Client::UpdateLDoNPoints`, `eq.add_ldon_win` / `add_ldon_loss` / `remove_ldon_win` / `remove_ldon_loss(theme)` the ported `UpdateLDoNWinLoss`, the eq.* forms on the initiator only, all after the event (a read later in the same event sees the old values); `EntityList:GetRaidByClient(client)` is the client's raid or a null raid. **Mob:CheckLoS / CheckLoSToLoc** (eq-quest-lua api.rs, zone quest_prox.rs): `Mob::CheckLosFN` on the zone thread, the watcher's eyes at z + size/2 * 0.9 and the target's at z + size/2 * 0.5 (a size of 0 counts as 6), `CheckLoSToLoc(x, y, z[, mob_size = 6])`; false without a zone map (LOS_DEFAULT_CAN_SEE is not defined upstream) or with a null/missing mob; `SetLastLosState` is not ported. `RandomRoam` and `get_inventory_slot_id` are not upstream Lua. **eq.popup, NPC:ClearItemList** (eq-quest-lua api.rs, zone quest_api.rs / gmcmd_more.rs): `eq.popup(title, text[, popup_id[, buttons[, duration]]])` is `QuestManager::popup` → `Client::SendPopupToClient` to the initiator only (no initiator, or one that is not a client: nothing), "Yes"/"No" buttons, NegativeID 0, a duration in seconds turned to ms (uint32, wrapping as the C++) or 0xFFFFFFFF for none, a title over 127 or text over 4095 bytes dropped; `NPC:ClearItemList` is the upstream Lua name of `ClearLootItems`. `IsDoorOpen` is not an upstream Lua call. **Client:SetSkill / AddMoneyToPP / TakeMoneyFromPP, Mob:FaceTarget** (eq-quest-lua api.rs, zone quest_api.rs / quest_mob_ops.rs / quest.rs): `SetSkill(skill, value)` is `Client::SetSkill` (value cast to uint16, a skill above HIGHEST_SKILL = 77 dropped; a negative id, which indexes before the skill array in the C++, is dropped too); `AddMoneyToPP(c, s, g, p[, update_client = false])` adds each denomination only while it grows and stays positive (as the C++), with OP_MoneyUpdate only when asked; `TakeMoneyFromPP(copper[, update_client = false])` answers from the live purse on the zone thread, less any take this event already queued, and the take (the C++ breakdown, then SaveCurrency) runs after the event, so an `AddMoneyToPP` earlier in the same event is not yet counted; `FaceTarget([mob])` turns an NPC (not a boat) toward the mob or its target by RotateTo, running when engaged or running, else walking; a client turning itself is not ported. RecalcWeight is not ported. **Client inventory, faction and corpses** (eq-quest-lua api.rs, zone quest.rs / faction.rs / data_bucket.rs): `Inventory:GetItem(slot[, bag])` reads the
live inventory on the zone thread (`CalcSlotId(slot, bag)` for the bag form) with the item's augments; `Client:GetFactionLevel(char_id, npc_id, race,
class, deity, faction, npc)` is `Client::GetFactionLevel` with the script's char id, race, class and deity (as upstream; `npc_id` unused there too), the
client's faction values and the NPC (may be nil; a pet of a client cons amiably to the character id given); `Client:HasItemOnCorpse(item_id)` is
`Client::HasItemOnCorpse`'s query (the character's corpses, the item or any of `aug_1..aug_6`). Deviation: none of these answer outside an event
(GetItem null, GetFactionLevel indifferent). Not ported: `Client:SummonFixedItem` (not in upstream C++, Perl or Lua).
**NPC give window** (trade.rs): OP_TradeRequest to an NPC (not fighting, body type not 11) is acked; items put in trade slots 3000-3003 and same-type coin from
the inventory (OP_MoveCoin) wait; OP_TradeAcceptClick pops them, sends OP_FinishTrade and raises EVENT_TRADE; OP_CancelTrade returns items and coin.
`e.trade` has item1-item4 by trade slot (an empty slot is a null `ItemInst`, `.valid` false) and the filled ones again as item5+, as upstream.
**Hand-ins** (eq-quest-lua handin.rs, zone trade.rs; upstream npc.cpp CheckHandin / ReturnHandinItems, trading.cpp FinishTrade): the NPC's hand-in bucket
starts with the trade, `NPC:CheckHandin(client, handin, required, items)` takes what a quest requires (items by id and count, stacks by charges; coin must
match exactly), `NPC:ReturnHandinItems(client)` gives back the rest onto the cursor and the coin into the purse with "I have no need for this <name>, you
can have it back.", and FinishTrade returns whatever no script returned when `Items:AlwaysReturnHandins` is on (default; also for an NPC with no
EVENT_TRADE and with no quest engine). An item summoned (`SummonItem`) or coin given (`GiveCash`, `QuestReward`) during the event counts as returned by
the script, as upstream, and suppresses that half of the return. The popped item instances wait in `Server::handin_items` until the flush.
Deviations: a required item id is not checked against the item table (upstream drops unknown ids; here the hand-in fails); items QuestReward gives are not
recorded as returned (upstream only records SummonItem's fallback); a hand-in refused for its coin keeps its items (upstream counts them as taken); the external-return record is taken when the script calls, not when the item lands.
Multi-quest NPCs are ported (W4c, see the Lua section). Not ported: guildmaster discipline tomes, the NPC_HANDIN player
event, pets taking items, task hand-ins, coin conversion between types.
**Not bound when this slice landed** (top of the usage list; all of them are bound now except `CastedSpellFinished` and Perl): data buckets, proximities, task calls,
`ModifyNPCStat`, `SetSpecialAbility`, `ModSkillDmgTaken`, `FindDoor`, `MovePCInstance`, timer pause/resume, `eq.get_zone`, `get_initiator`, `get_owner`, `spawn_condition`.
(Bound since: `eq.spawn_condition`, `eq.get_spawn_condition` (the saved `spawn_condition_values` value, else the condition's default, else 0, read from the database for the zone itself too) and `eq.toggle_spawn_event` (`SpawnConditionManager::ToggleEvent`: an event of this zone changes in memory and is saved, another zone's through its row and ServerOP_SpawnEvent).)
Coverage of the converted quests' most used names (bound by name / share of call sites): events top 20 17/20 (99%), top 40 26/40 (98%); `eq.*` top 20 18/20
(97%), top 40 25/40 (92%); methods top 20 17/20 (94%), top 40 32/40 (92%). Lua string helpers like `findi` are excluded: scripts define them.

### zone player to player trades (`crates/zone`: trade_pc.rs, trade.rs) - upstream 1d9cb5c, unit-tested, fake-client tested (itest_trade), eq-bot two-bot scenario in full_flow, not live-tested with a real client

Ported: `Handle_OP_TradeRequest` / `OP_TradeRequestAck` / `OP_TradeBusy` between two players (`Trade::Start` on both sides when the second answers), the
`Trade` object (`TradeState`: partner, state None/Trading/Accepted/Completing, coin), `Trade::AddEntity` (a cursor item or part of a stack into trade
slots 3000-3007; the other player is sent it with `ItemPacketTradeView`, bags with what is in them; any add or coin move resets both accepts),
`OPMoveCoin` into the window (the partner gets the two chat lines and `OP_TradeCoins`), `Handle_OP_TradeAcceptClick` (the accept is forwarded; when
both have accepted: `CheckTradeLoreConflict` both ways with the `PlayerTradingLoreFeedback` lines, `CheckTradeNonDroppable` both ways (the "Hacking
activity" line), then `FinishTrade` both ways: bags first, stacks into the receiver's partial stacks, window stacks merged, everything else into
`FindFreeSlotForTradeItem`; an item that is no drop (unless `World:FVNoDropFlag` / `Character:MinStatusForNoDropExemptions` allow) or that does not fit
goes back onto the giver's cursor; the coin changes sides; `OP_FinishTrade` to both), `Handle_OP_CancelTrade`, the cleanup of a disconnect, a zone
change and a death, the no drop hack check of `SwapItem` for a move into a trade slot (the player is kicked and the item deleted), and the
`PlayerTradeEventLog` as the hook `ZoneHooks::player_trade` (stock: nothing). The NPC give window now takes real item moves too (before, a move into a
trade slot was returned to the cursor and only the tests could fill the window).
Fixed vs C++ (money and item integrity): the whole completion is one step of the single zone thread, and it is refused (every item and coin goes
back to its owner) when the window changed after the partner was shown it, when a purse would overflow (`AddMoneyToPP` drops the coin), or when
an inventory was never read; a cancel returns both sides at once (the C++ returns the canceller's side and waits for the other client to send its
own cancel); a trade request ack only opens a trade the other player asked for, and not when either is in a trade already (the second `Trade::Start`
zeroes the coin of the first), and a second NPC trade request returns the open one first; moves out of or inside the trade slots and bags, and
`OP_DeleteItem` of a trade slot, are refused while trading with a player (the partner is never told of them); a partial stack moved onto a full
window stack keeps what did not fit on the cursor (the C++ deletes the wrong count when the moved count is less than the cursor stack); the
partner is sent a bag's contents (the C++ reads them from slots the bag is not in yet); a trade request to oneself, to a dead or zoning player is
ignored; `OP_MoveCoin` out of the window and an amount over the purse are the C++ (nothing moves, the amount is cut to what the purse has).
`OPMoveCoin` is the whole C++ move between the cursor, the purse, the bank and the trade (or parcel) window, with the coin type conversion, then
`SaveCurrency` and `OP_MoneyUpdate`; the RoF2 client takes coin onto the cursor first and drops it on the NPC from there, which the first port (purse to
window only) ignored, so a coin hand-in never reached the NPC. Not ported: the shared bank platinum bucket. `UpdateTasksOnDeliver` runs before EVENT_TRADE
(coin for the GiveCash activities, every item for the Deliver ones, `CanUpdate` filters); an NPC without EVENT_TRADE keeps the items a task took, a quest NPC
still sees the whole hand-in (`RemoveTaskDeliveredItems` is not exposed to scripts). The alt currency merchant list and purchase load the list's items first
(an empty merchant list otherwise: the item source holds only what was read).
Kept C++ behavior: no distance check between the two players (the client enforces it), the coin in the window lives only in memory (a zone crash with
a window open loses it) and the items of a crash come back at the next login (`BulkSendInventoryItems`), a no drop item inside a bag is only caught
at accept, the `TransferOwnership` of an evolving item moves its `character_evolving_items` row to the receiver (the receiver's in-memory copy keeps the old character id, as the C++ changes the giver's instance only), lore is checked for the top item and the bag slots only (not augments).
Not ported: the QueryServ / player event rows of `PlayerTradeEventLog`, bot trades, quest events for player trades (upstream has none).

### Lua spell scripts (`crates/eq-quest-lua`: lib.rs, api.rs, bindings.rs; `crates/zone`: quest.rs, spell_effects.rs, buffs.rs) - upstream 1d9cb5c, unit-tested, not live-tested
- **Discovery** (`GetQIBySpellQuest`, per quest dir, exact order): `<zone>/v<ver>/spells/<id>`, `<zone>/spells/<id>`, `global/spells/<id>`, `<zone>/spells/default`, `global/spells/default`. Loaded on first use as package `spell_<id>`; a spell with no script is cached as failed until the quests reload (`_spell_quest_status`).
- **`SpellHasQuestSub`**: an encounter registration for `spell_<id>` or `spell_-1` with the raw event id (kept: `HasEncounterSub` does not convert the event, so a registration of `Event.spell_effect` does not count for the NPC event), else the script has the Lua function. **`EventSpell`**: the encounter-registered handlers (`spell_<id>`, then `spell_-1`), then the script; the script's non-zero return wins. `eq.register_spell_event` / `unregister_spell_event` (both overloads) are bound.
- **Events**: EVENT_SPELL_EFFECT_CLIENT / _NPC (`event_spell_effect`) in `Mob::SpellEffect` (the zone's `land_spell_with`, after the buff is added and the action packet sent, before the spell's effects); a non-zero return recalculates the bonuses and skips the effects, as upstream. EVENT_SPELL_EFFECT_BUFF_TIC_CLIENT / _NPC (`event_spell_buff_tic`) in `Mob::DoBuffTic` (`process_spell_ticks`): a non-zero return skips that tic's effects, the buff still counts down. EVENT_SPELL_FADE (`event_spell_fade`) in `Mob::BuffFadeBySlot` (`fade_spell_buff`) after the client's fade packet; a non-zero return ends the fade there, so the buff stays in its slot (kept from the C++). The `Event` table names only the client ids (`spell_effect`, `spell_buff_tic`, `spell_fade`), the NPC ids run the same Lua function (`ConvertLuaEvent`).
- **Event table** (`handle_spell_event`): `self` (the spell), `target` (the client or NPC; a null mob when neither), `spell_id`, `caster_id` (0 when the caster is gone), `tics_remaining` (0 for a non-buff), `caster_level`, `buff_slot` (-2 for a non-buff), `spell`. A client target is the running quest's owner and initiator. Upstream sets no `e.caster`; neither does the port.
- **Live zone reads**: a script call that must read the live zone now asks the zone thread while it waits for the event (`ThreadHost::ask`, answered in `Quests::call_on`) instead of reading the snapshot: `Client:GetInventory():HasItem(item[, quantity[, where]])` (InventoryProfile::HasItem), `GetBindX/Y/Z/Heading/ZoneID([index])`, `eq.get_zone_safe_x/y/z/heading(zone[, version])`, `eq.get_zone_id_by_name`, `eq.get_zone_long_name_by_id` ("UNKNOWN" for an unknown zone, `ZoneLongName(id, true)`).
- **Also bound for the spell scripts in use**: `Client:Popup(title, text[, popup_id[, negative_id[, buttons[, duration[, button0, button1[, sound]]]]]])` (SendFullPopup; the 5-argument form is popup id, negative id and the button type, as upstream, so a script passing a duration fifth gets it as the button type), `Client:SendMarqueeMessage` / `Marquee` (both forms; the short one is priority 510, fade in 0, fade out 3000, duration 3000), the `valid` / `null` properties of Mob/Client/NPC objects, groups and inventories, and `Client:GetGroup()` of an ungrouped client returns a null group (it returned nil before, so `group.valid` raised an error).
- **Not ported**: the bot events, `EVENT_SPELL_BLOCKED` (`EVENT_SPELL_EFFECT_TRANSLOCATE_COMPLETE` is raised, see "Lua quest events, second audit"). Each landing of a spell, buff tic and fade asks the script thread whether the spell has a handler (one channel round trip; the snapshot is only built when it has one).
- **Fixed vs C++**: `GetBindX(index)` and friends with an index past the 5 binds answer 0 (upstream reads past `m_pp.binds`).
- **Tests**: `eq-quest-lua` `spell_scripts_discovery_fields_returns_and_encounters` (zone over global, `default.lua`, every field, NPC/client conversion, return values, an encounter's `register_spell_event` for spell -1) and `inventory_binds_popup_marquee_zone_store_and_null_group`; `rust-zone` `a_global_spell_script_runs_on_landing_and_moves_the_client` (a spell landing on a client runs `global/spells/<id>.lua`, which reads the inventory and the zone store through the zone thread, sends `MovePC` and skips the heal by returning 1; a fade stopped by its script keeps the buff).

### Lua item scripts and scaling items (`crates/eq-quest-lua`: lib.rs, api.rs; `crates/zone`: item_scripts.rs, item_instance.rs) - upstream 1d9cb5c, unit-tested, not live-tested

- **Event table**: the `Event` table has all 144 non-bot events of `event_codes.h` with the upstream ids (it had 51), so scripts can name and register any of them; the zone fires the ones this and the sections above list.
- **Item scripts**: `QuestParserCollection::ItemHasQuestSub` / `EventItem` (`GetQIByItemQuest`): the script is `script_<ScriptFileID>`, else the charm file name, else the item id, searched as `<zone>/v<ver>/items/<script>`, `<zone>/items/<script>`, `global/items/<script>`, `<zone>/items/default`, `global/items/default` (`.lua`), loaded as package `item_<id>` (the file chosen by the first instance seen, cached per item id as upstream), plus handlers registered for `item_<id>` / `item_-1` by encounters. `e.self` is the `ItemInst`, `e.owner` the client (also the running quest's owner and initiator), `slot_id` for the click and equip events, `timer` for the timer ones. `ItemInst:GetExp/SetExp/AddExp/SetScale(f)` (`SetExp((int)(f*10000+.5))`).
- **Scaling items** (an item with a charm file id): `ItemInstance::Initialize` / `ScaleItem` are ported (`ItemInstance::scale_item`: the item data becomes a copy with the stats times `exp/10000` and no charm file, `unscaled_item()` is the database item), so a new scaling item has every stat 0 until a script gives it a factor (kept: an item whose script is missing stays at 0). `Client::CalcItemScale` runs at zone-in and every 6 s (`charm_update_timer`): `EVENT_SCALE_CALC` for every scaling item and augment in the equipment, general, general bag and tribute slots (the ammo slot skipped, a trader's satchel skipped); a changed factor rescales the item, resends it (`ItemPacketCharmUpdate`) and recalculates the bonuses. `Client::DoItemEnterZone` at zone-in: `EVENT_ITEM_ENTER_ZONE` for every item and augment, `EVENT_EQUIP_ITEM` (slot id) for the equipped ones. Covered by `eq-quest-lua` `item_scripts_discovery_scale_calc_and_fields` and `rust-zone` `a_scaling_item_takes_the_factor_of_its_script`; the 51 converted `global/items/*.lua` scripts (anguish / TOV charms) use only `SetScale`, `GetPR`.. and `eq.get_zone_id`.
- **Fired from item_use.rs**: `EVENT_ITEM_CLICK` (every right click) and `EVENT_ITEM_CLICK_CAST` (non-zero return stops the cast), through the same engine path (`slot_id`).
- **Not ported**: the other item events (`EVENT_TIMER` of item timers, `EVENT_WEAPON_PROC` item form (the item `EVENT_LOOT` is raised with `e.corpse`), the augment events, `EVENT_DESTROY_ITEM`, `EVENT_READ_ITEM`...; `EVENT_DROP_ITEM` is raised since W4b), `Client::SendItemScale`, `ItemInst:SetScaling` and about 45 `Lua_ItemInst` methods (the evolve getters, custom data, `IsType` and others: none has a call site in the server quests).

### Lua quest events, second audit (`crates/eq-quest-lua`: lib.rs; `crates/zone`: corpse.rs, fishing.rs, tradeskills.rs, doors.rs, spells.rs, spell_effects.rs, zoning.rs, player_skills.rs, death.rs, zone_npcs.rs) - upstream 1d9cb5c, unit-tested

Fired now (all were in the `Event` table or missing from it and never raised): `EVENT_KILLED_MERIT` (every member of the credited client's raid, else group, else the client, in this zone, `e.other` the member, data "killed", before `EVENT_DEATH_COMPLETE`), `EVENT_LOOT` (the player script with `e.item` and `e.corpse`, data "item charges corpse_name corpse_id", then the item's own `items/<id>.lua`; a non-zero return echoes `OP_LootItem` with auto_loot -1 and leaves the item on the corpse), `EVENT_WAYPOINT_DEPART` (kept difference: raised after the next waypoint was picked, upstream runs it first, so a script that changes the grid acts one waypoint late), `EVENT_CAST_ON` (target client's player script or target NPC's script, from `land_spell_with`; the C++ raises it before the target checks, here after the resist roll), `EVENT_CAST` (the caster's, at the head of `spell_finished`; the C++ raises it in `CastedSpellFinished` before the spell finishes), `EVENT_ZONE` (a non-zero return cancels the zoning; the fields `from_zone_id`... `instance_version`), `EVENT_SPELL_EFFECT_TRANSLOCATE_COMPLETE` (a non-zero return keeps the client where it is), `EVENT_PLAYER_PICKUP` (a ground object's item: a non-zero return sends the click with drop id 0 and keeps the object; the zone script `EventZone` form is not ported), `EVENT_COMBINE` (container slot; 1 stops it), `EVENT_COMBINE_VALIDATE` ("check_zone <zone id>", the recipe id; non-zero refuses the combine with the C++ emote), `EVENT_COMBINE_SUCCESS` / `_FAILURE` (recipe name and id, also from auto-combine), `EVENT_FISH_START`, `EVENT_FISH_SUCCESS`, `EVENT_FISH_FAILURE`, `EVENT_FORAGE_SUCCESS`, `EVENT_FORAGE_FAILURE` (`e.item` for the successes), `EVENT_CONNECT` (zone entry of an in-game character: last login, seconds since it, first login), `EVENT_DISCONNECT` (`OnDisconnect`), `EVENT_CONSIDER` (1 ends the consider), `EVENT_EXP_GAIN` (a kill's experience and `#set exp`; other experience sources do not raise it), `EVENT_LEVEL_DOWN` / `EVENT_LEVEL_UP` of `#set exp`, `EVENT_MEMORIZE_SPELL` / `UNMEMORIZE_SPELL` / `SCRIBE_SPELL` (`Client::MemorizeSpell`) and `EVENT_UNSCRIBE_SPELL` (a spell deleted from the book), `EVENT_SKILL_UP` / `EVENT_LANGUAGE_SKILL_UP` (a skill or language gained by the usual roll; the tradeskill form reports 0 for `is_tradeskill`), `EVENT_EQUIP_ITEM` / `EVENT_UNEQUIP_ITEM` (the item script, slot id) and `EVENT_EQUIP_ITEM_CLIENT` / `EVENT_UNEQUIP_ITEM_CLIENT` (the player script: `item_id`, `item_quantity`, `slot_id`, `item`) of a whole-item swap in `SwapItem` (a stack merge does not raise them here; the C++ does). The player event fields `levels_gained`, `levels_lost`, `exp_gained`, `container_slot`, `recipe_id`/`recipe_name`, the cast fields (`spell`, `caster_id`, `caster_level`, `target_id`, `target`) and the zone fields are set (`EVENT_LEVEL_UP` was raised before without `levels_gained`).
**More methods** (same audit): `Mob:SetInvisible(state)` (0 clears it; else the non-buff invisibility and the recalculated level), `Mob:IsInvisible(other)` (false without a mob, as the C++ default argument), `Mob:BuffFadeByEffect(effect[, slot])`, `Client:SetGM(on)` (the flag, the GM inventory, the message and the appearance; the save waits for the next autosave), `Client:IsDead/IsLD/IsInAGuild/IsDueling/IsEXPEnabled/IsAutoAttackEnabled/IsStanding/IsCrouching/GuildRank`, `EntityList:GetDoorsList()`, `Mob:Heal()` (SetHP to the maximum), `Mob:CopyHateList(npc)`, `Group:GetHighestLevel/GetAverageLevel/TeleportGroup`, `Raid:IsRaidMember/GetHighestLevel/GetClientByIndex/TeleportRaid/TeleportGroup`, and the `Zone` getters (`GetSafeX..`, `IsCity`, `CanBind`, `GetMinimumLevel`, `GetNote`, ... 49 of the 111, the rest are timers, setters and map/weather probes). `StatBonuses` is bound (see "Lua (W4b batch 1)").
**Zone scripts** (`eq-quest-lua` zone_events.rs, `crates/zone` quest.rs): `<zone>/v<ver>/zone.lua`, `<zone>/zone_v<ver>.lua`, `<zone>/zone.lua`, `global/zone.lua` and `global/global_zone.lua` load as the packages `zone` and `global_zone` (a missing one is remembered until a reload); `e.self` is the zone object. Raised: `EVENT_ENTER_ZONE`, `EVENT_SPAWN_ZONE`, `EVENT_DESPAWN_ZONE` (with the NPC's own `EVENT_DESPAWN`), `EVENT_DEATH_ZONE` (the death fields, `e.corpse`, `e.killed`), `EVENT_LOOT_ZONE` (non-zero stops the loot), `EVENT_PLAYER_PICKUP`, `EVENT_POPUP_RESPONSE`, `EVENT_CLICK_DOOR` (non-zero ends the click). Not raised for the zone script: `EVENT_CLICK_OBJECT`, `EVENT_SIGNAL`, `EVENT_TIMER` and the timer start/stop events (the zone has no quest timers), the zone-controller NPC forms (`DispatchZoneControllerEvent`). **Item and spell getters**: `ItemInst:GetItem()` is the item (`Lua_Item`: 172 getters generated from `lua_item.cpp` over `ItemData`, e.g. `Name`, `AC`, `Click_Effect`, `Worn_Type`; `Fulfilment` and the three `AugSlot*` getters are not bound), `GetItem(slot)` stays the augment; `Spell` getters (`CastTime`, `Base(i)`, `Mana`, `Classes(i)`, ... 49 of 80, listed in quest_spell_fields.rs with the ones whose column `SpellData` does not keep). Tests: `item_getters_read_through_the_host`, `spell_getters_read_through_the_host`, `the_getters_read_the_item_data`, `the_zone_script_hears_popups_despawns_and_deaths`.
**Variables** (`crates/zone` quest.rs, `eq-quest-lua` data_api.rs): the Lua `Mob:Set/Get/Delete/EntityVariableExists` and `Zone:Set/Get/Delete/VariableExists/ClearVariables/GetVariables` use the zone's own stores, `quest_prox.npc_vars` and `quest_prox.zone_vars` (the ones the cross zone and world wide messages and the `#entityvariable` / `#zonevariable` GM commands use); there was a second, Lua-only entity-variable store, so a cross zone `SetEntityVariable` and the GM command were invisible to scripts. A script's writes are applied when the event ends (a read in the same event sees them first), a removed entity loses its variables. Test: `quest_prox` `scripts_share_the_entity_and_zone_variable_stores_with_the_server`.
**Lua methods bound in the same audit** (`eq-quest-lua` api.rs / bindings.rs, `crates/zone` quest_mob_ops.rs / quest_api.rs): `NPC:AddAISpell(priority, spell, type, mana_cost, recast_delay, resist_adjust[, min_hp, max_hp])` (`AddSpellToNPCList`: an invalid spell is ignored, the entry goes to the end of the list unsorted as upstream, a list that was empty starts its cast timer at a random 0 to 300 ms) and `RemoveAISpell(spell)`; `NPC:SetWaypointPause()`; `NPC:SetNPCAggro(on)` (the NPC's own `npc_aggro` flag, read by the NPC-to-NPC scan and the target check); `Mob:IsRooted / IsStunned / IsFeared / IsMezzed / IsSilenced / IsAmnesiad / DivineAura / IsEnraged` (the snapshot's `state` bits taken when the event was sent; `IsFeared` is the flee state, spell fear is ported since, with the spell effect waves); `Client:GetWeight / Hungry / Thirsty` (`Hungry` and `Thirsty` are false for a GM or without `Character:EnableFoodRequirement`, else at or below 3000); `Client:TaskSelector(tasks[, ignore_cooldown])` (the client is its own mob, a non-table argument does nothing, 40 entries at most). Still unbound by weight: `GetHateDamageTop`, `DamageAreaClients`, `HealDamage`, `Damage`, `SetDisableMelee`, `GetItemStat`, `EntityList:GetObjectList/GetSpawnList`, `DoesAnyMemberHaveExpeditionLockout`, `ClearCompassMark`, `PushItemOnCursor`, `SetFactionLevel2`, `Expedition:GetZoneName/RemoveLockout`, `Spawn:SetNPCPointer`, `Spell:ResistDiff`, `eq.spawn_from_spawn2` and the classes `Item` / `Zones` fields / `StatBonuses` / `Buff` / `Database` (no script of the server's quest set calls them).
Kept C++ behavior: a lore-conflicting catch raises no `EVENT_FISH_SUCCESS` (the C++ reads the freed item there).
Not fired yet (in the `Event` table, nothing raises them): `EVENT_GROUP_CHANGE`, `EVENT_CAST_BEGIN`, `EVENT_TARGET_CHANGE`, `EVENT_HATE_LIST`, the merchant, augment, drop/destroy item, timer start / stop / pause / resume, entity-variable, charm, pet command, damage given / taken, command, GM command, use skill, warp, respawn, enter / leave area, payload, `EVENT_ITEM_CLICK_CLIENT` and the other `*_CLIENT` item forms, `EVENT_DISCOVER_ITEM`, `EVENT_READ_ITEM`, `EVENT_SPELL_BLOCKED`, `EVENT_WEAPON_PROC`. None of them has a handler in the server's quest set (`gap_W4_20261202.md` in the UAT results lists the counts).
Tests: `eq-quest-lua` `player_events_with_item_and_recipe_fields`, `item_scripts_*`; `rust-zone` `fishing_and_foraging_raise_the_player_events`, `cast_on_reaches_a_player_script_and_an_npc_script`, `leaving_a_waypoint_is_noted_for_the_depart_event`. The loot, killed-merit, pickup, combine, zone and translocate raising sites are compile-checked and share the engine path those tests cover; they have no fake-client test.

### Lua constant tables, `DoAnim`, `create_ground_object` (`crates/eq-quest-lua`: constants.rs, api.rs; `crates/zone`: quest_api.rs)
The constant tables of `lua_general.cpp` exist as globals, generated from the upstream headers (1d9cb5c): `MT` (message types), `Class`, `Faction`, `Slot`,
`Appearance`, `Material`, `ClientVersion`, `Skill`, `BT` (body types), `Filter`, `Zone` and `Language` (the C++ `enum_("constants")` blocks; the slot values are the
emu inventory layout). `Mob:DoAnim(anim[, speed[, ackreq[, filter]]])` and `eq.do_anim` send `OP_Animation` to the clients near the mob (speed 0 is 10, the
100 ms animation throttle of `Mob::DoAnim` applies; the ack request and the filter are ignored). `eq.create_ground_object(item, x, y, z, heading[, decay_ms])` makes a
temporary object with the item (its max charges, decay 5 minutes by default, none for 0, FixZ on the map) and sends it to every client; it returns 0 instead of the
entity id (the zone makes the object after the script returns). Not ported: `eq.create_ground_object_from_model`, `eq.create_door`.

### zone pets (`crates/zone`: pets.rs; tests pets.rs unit tests, itest_pets.rs) - upstream 1d9cb5c, fake-client tested, not live-tested
Client-owned pets ported from `zone/pets.cpp`, the SummonPet / Familiar / SummonBSTPet part of `zone/spell_effects.cpp`, `Handle_OP_PetCommands` and the pet rows of `Client::Save` / `Handle_Connect_OP_ZoneEntry`, and the pet branches of `mob_ai.cpp` and `attack.cpp`. A pet is an `Npc` with `Npc::pet` set (the owner link, order and command flags); `Server::pet_of(owner)` is `Mob::GetPet()`.
- Ported: `MakePoweredPet` (pets-table lookup `GetPoweredPetEntry`, the NPC type copy, petpower -1 stat scaling with `Pets:PetPowerLevelCap`, the six naming modes and `GetRandPetName`, a vanity name from `character_pet_name`, Beastlord pet appearance from `pets_beastlord_data`, monster-summoning appearance, the base pet items from nested `pets_equipmentset`s, owner +2/+2 spawn position, a `PetType::TargetLock` pet locked to the owner's target or unsummoned, the immediate spawn packet); SE_SummonPet / SE_SummonBSTPet / SE_Familiar (one pet only: `ONLY_ONE_PET`; the UF-and-later pet button reset; `SpellData::teleport_zone` added); every `OP_PetCommands` command as a state machine in `PetState::command` (attack, qattack with the `Aggro:PetAttackRange` / `Pets:AttackCommandRange` checks, back off, health report, get lost, guard, follow, taunt on/off/toggle, guard me, sit / sit down / stand up with the previous-order rule, stop, hold, greater hold, spell hold, focus, feign, regroup, leader, the familiar and target-lock and animation-pet restrictions) with the owner's `OP_PetCommandState` buttons and the eqstr replies; `OP_PetBuffWindow` (on summon, restore, `/pet health` and zone-in); the pet AI (follows the owner: walk at 20+ units, run at 35+; guard order returns to the guard spot; sit and feign appearances; stopped / regrouping pets do not fight); a pet fights NPCs: NPC-vs-NPC melee (`single_swing` / `npc_melee_tick` / hate lists now take NPC ids), the target hates the pet's owner too (`AddToHateList` "if other is a pet"), a pet never aggros on clients by itself, a hit on the owner sends an idle pet into battle (`Mob::Damage`, not for held / ghold / stopped pets, with `PET_ATTACKING`), `Aggro:InitialAggroBonus` on first hate; pet kills and damage credit the owning client (`GetUltimateOwner`: XP, group XP split, corpse loot rights); a dead pet leaves no corpse and awards nothing; a pet depops when its owner dies, camps or leaves the zone; pet persistence: `Client::Save` writes the current pet (`character_pet_info` pet 0: name, power, spell, HP, size, taunting; `character_pet_buffs`; `character_pet_inventory`), zone-in restores it (`NPC:PetZoneWithOwner`: `MakePoweredPet` from the saved row, `SetPetState` buffs without duplicates / charm / rune / illusion / negate and equipment honouring `Pets:CanTakeNoDrop`, saved HP, taunting).
- Differences kept on purpose: the pet row of a pet that was not made by a spell is not written (`spell_id` 0: charmed and swarm pets are not saved, as upstream `SpellID` 0). A pet's NPC `Mana` is not tracked (saved as 0). The saved taunting flag is applied on every zone-in (the C++ skips it when `ingame` was already set). `IsAttackAllowed` is simplified to: a living, targetable NPC that is not the owner or one of the owner's pets (no PVP pets). A client pet never rolls `TryCriticalHit` (its `TryPetCriticalHit` is not ported).
- Pet kinds and pet AAs (`pet_kinds.rs`, `pets.rs`, tests `pets::tests`, `pet_kinds::tests`, `spell_effects` charm test, `itest_pet_kinds.rs`): **AA pet commands**: `aabonuses.PetCommands` is read from the owner's AA ranks (SE_AddPetCommand 267: base nonzero, limit = the command; SE_FeignedMinion 281: the Feign command and `FeignedMinionChance` = the highest base), so hold, ghold, spell hold, focus, feign, regroup and every animation-pet command work with the AA and not without. **Pet bonuses**: `focusPetPower` (SE_PetPowerIncrease 167, `FocusKind::PetPower`) gives petpower -1 its value (items, buffs and AAs as for any focus), Elemental Durability / SE_PetMaxHP 213 (AA ranks and buffs of the owner) raises the pet's max HP, SE_PetFlurry 280 (owner) and SE_PC_Pet_Rampage 464 (buffs on the pet: chance, damage modifier) give the pet a flurry / rampage in its special round. **Suspended minions**: SE_SuspendPet 151 (`Client::SuspendMinion`: a pet at peace is put away with its name, HP, size, power and, for value 1, buffs and items; with no pet the suspended one comes back; the C++ messages for a second pet, a fighting pet, a pet that has aggro and a non-summoned pet) and the `pet = 1` rows of `character_pet_info` / `_buffs` / `_inventory` are written and read; the minion survives a zone only with SE_ZoneSuspendMinion 308 (AA or buff), else it is dropped at zone-in like upstream. **Charmed pets**: SE_Charm 22 (`pet_kinds.rs`): the target restrictions (a client, a pet, a caster that has a pet: `ONLY_ONE_PET`), charm immunity, the spell's level limit with `Spells:CharmAggroOverLevel`; the landing wipes the NPC's hate and everyone's hate of it, makes it the caster's `PetType::Charmed` pet (follow order, buttons, OP_Charm, pet buff window, the Pet appearance), shortens the buff by the resist result plus CHA / 25 unless the spell has a fixed duration and caps it at `Character:MaxCharmDurationForPlayerCharacter`; every buff tick is `PassCharismaCheck` (`Spells:CharmBreakCheckChance`, the charm-tick resist, Total Domination SE_CharmBreakChance 243); the fade (`BuffFadeByEffect(Charm)`: the buff ends, the owner dies, camps or leaves) returns the NPC to the world: its guard spot is restored, it and everyone who hated it hate the former owner (a tick break leaves it with no hate), OP_Charm command 0. **Swarm / temporary pets**: SE_TemporaryPets 152 (`Mob::TemporaryPets`: the pets-table entry with focus pet power, the count (capped at 12) and duration from the effect plus SE_SwarmPetDuration 398, the offsets around the owner, hate 1000 on the target, the target takes 1 hate of the owner); `Mob:TypesTemporaryPets(type_id, target, name, duration, follow, stick)` of the Lua API makes one pet of an NPC type the same way; they follow the owner, fight what they hate, credit the owner, are not the owner's `GetPet()` (`Server::pet_of` skips them) and depop when their timer ends or their owner leaves the zone (`DestroyTempPets`; a dead owner keeps them). **Pet HoTT and regen**: `OP_PetHoTT` and the MyPetTarget XTarget slot follow the pet's target (checked every NPC pass); a hurt pet regenerates on the 6 s tick (level / 5 out of combat, 3 more sitting, `OP_MobHealth` to its targeters; the NPC type's `hp_regen_rate` is not loaded, so it counts as 0).
- Not ported: NPC / bot / merc owners (a swarm of an NPC owner is a plain NPC with the swarm link), charming a client, the item bonuses of PetMaxHP / PetFlurry / HPRegen from the owner's items (AAs and buffs are summed; the pet's own worn items are in "Rule-backed features" below), the pet's own rampage modifier taking the larger of the ability and the buff, pet assist caps, pet-on-owner-buffs (`SendPetBuffsToClient` only shows buffs the NPC already has), `Pet::CheckSpellLevelRestriction`, vanity-name rename commands. Done since this list was written (2026-12-03 to 04): `Spells:SwarmPetTargetLock` and `Pets:UnTargetableSwarmPet`, charm stat overrides (`NPC::ModifyStatsOnCharm`, `Spells:CharmDisablesSpecialAbilities`), EVENT_CHARM_START / END, `Spells:PreventFactionWarOnCharmBreak`, SE 465 and 466, `Pets:PetsRequireLoS` with `DoLosChecks`, NPC hit point regeneration and `NPC:OOCRegen`, `Pets:AlwaysAllowPetRename`. Fixed vs C++: the swarm offsets table is indexed one past its end for a count of 12 (memory safety), the count is capped by the table. Kept C++ behavior: a swarm pet cast on its own caster has no one to hate, a failed charm level check still puts hate on the caster, a fighting pet with aggro prints SUSPEND_MINION_HAS_AGGRO and is not suspended.
- Pet spell casting (NPC spell AI slice): a pet's `npc_spells_id` list loads when it spawns (`AI_AddNPCSpells` from `MakePoweredPet`) and runs through the NPC spell AI (engaged: nukes / debuffs on its target, idle: self heal / buff); mana as for NPCs; a pet on `nocast` (spell hold) or `stop` does not cast, a regrouping pet only idle-casts; a buff landing on or fading from a client's pet sends the owner `OP_PetBuffWindow` (`SendPetBuffsToClient`). `/pet spell hold` sets `PetState::nocast` through the pet AA command bonus (`aabonuses.PetCommands`, ported with the pet kinds). Not ported: `Pet::CheckSpellLevelRestriction`; a pet's saved mana is not restored (a restored pet spawns with full mana).
- Tests: `PetState::command` state machine (sit toggling and previous-order memory, guard / follow, taunt toggle and button, back off, stop / regroup / hold / ghold / spellhold / focus / feign with and without the AA, familiar / target-lock / animation / feared restrictions, attack wake-up), naming (all six modes, truncation lengths, random-name exclusions), stat scaling; `itest_pets.rs` fake RoF2 client against scratch `zz_<pid>_` copies of the pet tables: casts a pet spell (pet spawns as `<owner>`s_pet` next to the owner, button reset, buff window), `/pet leader` names the owner, `/pet taunt` button, `/pet attack` makes the pet damage an NPC, back off, camp saves `character_pet_info`, zone-in restores the pet, `/pet get lost` depops it and the next save clears the row; a second test has the pet kill a level 5 NPC and checks the death packet source, the owner's `OP_ExpUpdate` and the corpse.

### Zone spells, slice 2: NPC spellcasting (`crates/zone`: npc_spells.rs) - upstream 1d9cb5c, unit-tested
NPCs with an `npc_spells_id` load their list (npc_spells, one parent list deep, npc_spells_entries filtered by level and content, the
resist adjustment defaulting to the spell's `resist_difficulty`, priority-0 fix-up, sorted by priority) when they spawn
(`AI_AddNPCSpells`, with the `Spells:AI_*` rule defaults for the casting variables). Each loop pass the AI runs `AI_EngagedCastCheck` /
`AI_PursueCastCheck` / `AI_IdleCastCheck` on its autocast timer: `AICastSpell` with upstream's chances and gates per spell type (heal, root,
buff, in-combat buff, escape, slow/debuff, nuke, dispel, mez, charm, pet, lifetap, snare, DoT; the `min_hp`/`max_hp` window, the 0-2 s random
delay, `recast_delay` and the spell's own recast, "don't heal/buff/dot/root/snare me before" gates, `CanBuffStack` as a dry run of the buff
comparison, line of sight for detrimental casts). A cast sends `OP_BeginCast`, takes the cast time and lands through `land_spell` with the
list entry's resist adjustment (`ResistSpell` of eq-formulas); a stun or a target that left cancels it. `QueueCloseClients` now takes an NPC
sender. NPC spell AI completion: NPC mana (`NPC::CalcMaxMana`: the type's `mana`, else (INT or WIS / 2 + 1) * level for an INT / WIS
caster class, 0 for other classes; spawns full; `npc_types.mana_regen_rate` added every 6 s, plus 2 with `NPC:UseMeditateBasedManaRegen`),
`AICastSpell`'s mana gate (`mana_cost <= mana || mana == max_mana`, the `-1` / `-2` cost values, `GetManaRatio() >= 10` for nukes, slows and
debuffs), the mana paid when the spell lands (an NPC at full mana that cannot afford a spell casts it free, as `CastSpell` does), `IsNoCast`
(a pet on spell hold), `cast_only_option` (a rooted NPC out of melee range skips the chance roll), the escape type's zero distance and
`NPC:NPCGateNearBind` / `NPCGateDistanceBind`, buffs also check line of sight, no healing or buffing a player's pet, the pet type only for an NPC
that has no pet; `AICheckCloseBeneficialSpells` (engaged: `engaged_beneficial_other_chance` heal; idle: 33 percent heal / buff; NPCs of this zone within
`MobAISpellRange` 100 that are in line of sight and whose `GetReverseFactionCon` toward the caster is Ally or Warmly; not for `NoBuffHealFriends`
or a caster with no primary faction; others are only healed unless `NPC:BuffFriends`); `m_dont_heal_me_before` and the other four gates now live on
the target (`Server::ai_gates`, shared by every caster: two healers do not heal the same ally twice); `AI_AddNPCSpellsEffects`
(`npc_spells_effects` + parent list by level; applied as buff bonuses for the effects the buff bonus code knows: stats 1-10, max HP 69, mana 97,
mana regen 15, speed 3, root 99); engaged versus pursue is now the combat (melee) range test, a casting NPC that is not a bard stops moving;
interrupts: `Mob::InterruptSpell` for NPCs (a spell stun, a stunned NPC, `SE_InterruptCasting` 193 from a direct spell against a spell that is not
uninterruptible, with the message to nearby clients) restarts the autocast timer at `fail_recast`.
Kept / not ported: the Cure and Resurrect spell types do not exist in this upstream's `AICastSpell` (they are bot / merc only), so there is nothing to
port; the 400 ms initial `m_dont_buff_me_before` of a new NPC is not kept (the id is not known when the list is built); the dispel type does not check
`CountDispellableBuffs`; the mez target is a random hate list entry (not `GetTargetForMez`); the sitting regen bonus and the meditate-skill term of
`UseMeditateBasedManaRegen` (an NPC's meditate skill is its class cap) are ported since WP-LE2; the mana cost focus (`GetActSpellCost`) is not applied to an NPC cast; the failed-stun
"extra interrupt roll" (80 percent) of melee stuns, and mez and charm interrupts, are not ported (melee stuns cancel the cast through the stun timer
as before); spell-list procs are as before.

### Zone spells, slice 2b: target selection (`crates/zone`: spell_targets.rs) - upstream 1d9cb5c, unit-tested
One `spell_aim` + `spell_target_list` for client and NPC casters (`DetermineSpellTargets`, `AESpell`, `BeamDirectional`, `ConeDirectional`):
single-target types (self, target, optional, tap, pet, pet master, targets target, group client and pet), area around the caster or the target
(`aoe_range`, `min_range`, `aemaxtargets`, nearest first, `pcnpc_only_flag`, line of sight unless `npc_no_los`), the caster NPC's hate list
(and the hate list type with an area), groups (members and their pets, `GroupNoPets`, range limited by `aoe_range`; the caster alone when
ungrouped), cones (`ConeStartAngle`..`ConeStopAngle` relative to the caster's heading, wrapped) and beams (in front, `range` long, `aoe_range`
wide). Clients and their pets are one side, other NPCs the other: detrimental spells hit the other side, beneficial ones the own side.
`finish_client_spell` and the NPC cast use it. Not ported: raid spell targets (see zone raids), TGB, Project Illusion, body-type checks of the undead/summoned/plant/
dragon/giant types, faction checks for NPC-against-NPC areas, aura/trap exclusions, `CalcSpellPowerDistanceMod`.

### Zone spells, slice 2c: bard songs (`crates/zone`: bard.rs) - upstream 1d9cb5c, unit-tested
A bard can sing songs (instrument and singing skill spells) from a gem: no concentration loss or movement interrupt, "you miss a note" (string
180) instead of the fizzle, `IsPulsingBardSong` songs (no mana cost, no recast, not 0xFFFF duration, no summon) pulse every 6 s through
`land_spell` on the target they were started on, a new song ends the pulse of the one before it (twisting; the earlier buff fades by itself),
and a vanished target (scrubbed in `clear_combat_target`), an interrupt, or a failed pulse ends it ("Your song ends abruptly.").
`Mob::GetInstrumentMod` for the worn instruments: item `BardType`/`BardValue` (singing, brass, stringed, percussion, wind or all) per
`ItemBonuses::bard`, needing the skill except for singing, capped by the spell's `songcap` (`Character:UseSpellFileSongCap`) or
`Character:BaseInstrumentSoftCap`; it scales effect values, the buff's `instrument_mod` and the action packet. Not ported: spell and AA
instrument mods (SPA 179, 260, 118 Amplification, 261 song cap, 413 base effects focus), song skill ups, the divine aura/fear/charm cases of a
pulse, bard songs cast from items.

### Zone spells, slice 2d: runes, damage shields, item focus effects (`crates/zone`: spell_mods.rs) - upstream 1d9cb5c, unit-tested
SE_Rune (55) and SE_AbsorbMagicAtt (78) buffs start with their value in `melee_rune` / `magic_rune` and soak melee / spell damage in slot order
(`RuneAbsorb`, in `apply_damage` before the damage is applied); an emptied buff fades. SE_DamageShield (59) buffs and the worn items' damage shield
hurt the melee attacker after a hit that did not kill (`Mob::DamageShield`; the damage goes through the spell damage path, no packet). Item focus
effects: the worn items' `Focus.Effect` spells give SE_ImprovedDamage (124, 461) and SE_ImprovedHeal (125) to direct casts, SE_IncreaseSpellHaste
(127), SE_IncreaseSpellDuration (128), SE_IncreaseRange (129) and SE_ReduceManaCost (132) through the `focus` inputs of the caster's formula `Mob`
(`spell_mob_for`), with the limit effects 134-144 (include-lists any-of, exclude-lists none-of), the best item winning, base/limit ranges random.
Not ported in this slice and ported in slice 3: spell and AA focus effects, focus of augments, critical spells, rune and damage shield messages and
packets. Still not ported: `numhits` types other than the proc and negate ones (see the wave 2 sections for the focus kinds ported since), and the 0 percent focus for NPC casters.

### Zone spell focus effects, wave 2 (`crates/zone`: spell_mods.rs, spell_crit.rs, spells.rs) - upstream 1d9cb5c, unit-tested
`GetFocusEffect` / `CalcFocusEffect` / `CalcAAFocus` now cover (item, augment, buff and AA, as in slice 3) these kinds besides the old six: SE 286 / 462 /
508 flat spell damage, 302 / 507 percent damage, 303 critical-only flat damage, 296 / 483 vulnerability and 297 / 484 incoming flat damage (read on
the *target*, an NPC's buffs count for them), 392 / 396 flat heal, 393 / 395 incoming heal percent and 394 incoming flat heal, 130 hate (applied in
`check_aggro_amount` for a caster not yet on the hate list), 131 reagent (a chance to keep the reagents of a cast), 357 mute (a chance to be silenced
for one cast), 335 block next spell (the caster's buff swallows its next spell, the buff loses a hit), 399 twincast (a client cast lands once more for
free; the spell must not hold SE 39), 133 stun time, 310 recast reduction (spells over 1 s that are not item clicks), 287 duration by tics, 500 / 501 cast
time, 126 / 510 resist focus (caster / target), 413 base effects (`HasBaseEffectFocus` now set) and the limit effects 403 / 404 (spell class and
subclass, `spell_class` / `spell_subclass` of `SpellData`). The spell versions roll between base and limit
(`GetFocusRandomEffectivenessValue`) for the kinds C++ lists, the AA versions take the base; a focusing buff with a hit count loses one hit per focused
call (`NumHit::MatchingSpells`, not for DoT ticks). The damage and heal formulas (`GetActSpellDamage`, `GetActDoTDamage`, `GetActSpellHealing`) take the
new terms in C++ order, with and without a critical. NPC casters and targets now get the buff foci (`Spells:NPC_UseFocusFromSpells`; item foci for
NPCs `Spells:NPC_UseFocusFromItems` stay unported).
Item clicks (`CastingState::item_cast_slot`, set while a click's cast finishes): SE 415 `FFItemClass` includes / excludes clicks by ItemType and
SubType (the slot mask `max_value` is not read), and the haste / cast time / recast foci need it on a click, as in C++. Limits 479 / 480 (value min /
max), 485 / 486 (caster class, same caster; the target-side foci are told who cast the spell, a buff keeps its caster), 490 / 491 (recast), 492 / 493
(endurance), 495 (duration max). Passive AA bonuses (`aa_bonuses.rs`): about 80 `ApplyAABonuses` cases (stats, resists, HP / mana / endurance, regens,
avoidance, riposte / dodge / parry, flurry, strike through, skill indexed hit / crit / damage modifiers, slay undead, finishing blow, SE resist chances ...)
fill the client's `aabonuses` for the fields the formulas read; the others stay on-demand reads of the ranks.
Wave 3 (worker W1d): SE 481 `Fc_Cast_Spell_On_Land` (a landing spell makes the target's buff cast its limit spell: a helpful one on itself, a harmful one at
its own target; every such buff loses a hit even when the chance roll fails: `cast_spell_on_land_spells`, `Server::cast_spell_on_land` after the effects of
`land_spell_full`), SE 389 / 390 timer refresh and lockout (a client's memorized spells the casting spell's own limits allow: the recast is cleared, or set to the
effect's milliseconds, not for the spell being cast; the mana is sent again as `SetMana(GetMana())` does), SE 511 `Ff_FocusTimerMin` (per focus spell, an AA rank
by its negative id; `CastingState::focus_timers`, set when the focus applies, the second `LiveLikeFocusEffects` roll sees the running timer as in C++), SE 420 /
421 (numhits percent / flat of a buff the caster lands, `init_buff_runes`) and the limits 422 / 423 (minimum numhits, numhits type), the heal aggro (`CheckHealAggroAmount`,
`EntityList::AddHealAggro`: a helpful spell puts 2/3 of the needed heal, 9 for a buff, 10 for a HoT, twice a rune on the NPCs fighting the target, half of the time,
a quarter for a stunned or mezzed one; the hate focus and `Aggro:SpellAggroMod` scale it).
Kept C++ quirk, not ported: SE 383 `SympatheticProc` returns the *limit value* of the focus effect as `focus_spell` and `TrySympatheticProc` then reads the limit
value of a 383 effect *in that spell*; no spell of the peq database chains like that (445 of 445 limit spells hold no 383), so the effect can never fire and is left
out. SE 428 (`LimitToSkill`) is ported with the procs (`procs.rs`).
AA bonuses: every `ApplyAABonuses` case whose `StatBonuses` field exists is folded. The others (about 40 ids: the combat specials 258 / 252 / 253 / 283 / 347 / 217 / 439,
`DelayDeath` 328, 266, 224, stun resists 195 / 293, mystical attune 327, salvage / forage / projectile, run speed ...) have no
consumer in the port yet, so a field would be dead data; the ones that matter are read straight from the ranks (`aa_effect_sum`: crits, pet effects, bind wound,
damage shields). The list with weights is in `gap_W1d_*.md` (results dir).
Not ported (still): the innate vulnerability of `Vulnerability_Mod`, `Ff_Same_Caster` / `Ff_CasterClass` limits, the numhits packet update, `spellSlotRefresh` of SE 389 (a profile field only); the linked spell reuse timers are ported since WP-LE2. (SE 118 amplification, the focus timers 389 / 390 / 511 and the use limits 420 - 423 were ported in W1d - W1f.)

### Zone spells, slice 3: spell effects (`crates/zone`: spell_mods.rs, procs.rs, spell_crit.rs) - upstream 1d9cb5c, unit-tested
Focus effects (`Mob::GetFocusEffect` / `CalcFocusEffect` / `CalcAAFocus`): the worn items' focus spells and those of their augments, the caster's buff
spells and the AA ranks' focus effects add up (item + spell + AA, each the best of its kind); `Spells:LiveLikeFocusEffects` picks the best of the damage /
heal / mana cost foci without rolling and rolls the winner once; the limit effects 134-144 and 348 / 385 / 391 / 411 / 412 / 414 (maximum level with its
per-level reduction `lvlModifier`, resist, target, effect, spell type, spell, minimum duration, instant, minimum level, cast time, mana, spell group, class,
race, casting skill), `not_focusable` spells (unless SE 460), bard songs take only the duration focus, the "your item feels alive with power" messages.
`SpellData` now carries `limit_value` (base2), `not_focusable`, `feedbackable`, `no_heal_damage_item_mod`.
Damage shields (`Mob::DamageShield`): run before the hit applies (a killing hit too, not for archery / throwing), spell DS from buffs, AA DS added, a worn
DS only counted with a DS spell, the attacker's mitigation (amount, percent, SE 467 / 468 and `ItemBonuses::ds_mitigation`), a positive shield heals the
attacker, reverse DS (SE 121 on the attacker), spell damage shield feedback of `feedbackable` spells (SE 157), the `OP_Damage` shield packet (type from the
spell's resist type) and the "was hit by non-melee" message.
Runes (`ReduceDamage`, `AffectMagicalDamage`): SE_NegateAttacks (hits from the effect value), the melee / spell threshold guards (451 / 452), the
mitigation runes (162 / 161 / 450: percent, per-hit cap = limit value, pool = max value), the plain runes (55, 78: one rune per hit at the lowest buff
slot, spells meet 55 then 78, DoTs only the DoT rune), item and AA spell / DoT shielding, `DMG_RUNE` (-6) for a melee hit taken whole, the
"Spellshield absorbed" message. DoT ticks and damage shield hits are told apart now (`apply_shield_damage`).
Procs (procs.rs): weapon and augment combat procs with the dex-based chance (`Combat:AdjustProcPerMinute`...), `Combat:OneProcPerWeapon`, the level
check ("Your will is not sufficient to command this weapon."), buff procs (SE 85 / 419 melee, 201 ranged), defensive procs (SE 323, agility chance and the
level gap penalty), a beneficial proc spell lands on the one who procs; a client tries them on every attack tick of a hand, an NPC after a landed hit.
Criticals (spell_crit.rs): direct damage (`GetActSpellDamage`: SE 294 / 155 and the largest limit value as ratio, the Wizard innate critical, item spell
damage by cast time), DoT ticks (`GetActDoTDamage`: SE 273 / 375, double), heals and HoTs (`GetActSpellHealing`: SE 274 / 319, Cleric innate focus, item
heal amount, SE 120 heal rate), with "You deliver a critical blast!" / "You perform an exceptional heal!" and the bystanders' lines.
Not ported when this slice landed (hate, reagent, twincast, the `focusFc*` flat and percent focuses and the focus timers came with the wave 2 slices): `numhits`, the `damageshieldtypes` table, off-hand DS mitigation, `ProcChanceSPA`,
twinproc, skill damage amounts (`Spells:AllowExtraDmgSkill`), vulnerability, Frenzied Devastation, harm touch criticals, the critical decay effects, the
crit message filters, item worn spell effects (`itembonuses.SpellDamageShield`, `CriticalSpellChance` from items). NegateAttacks counts its hits on the
buff row (`numhits`); the offensive and defensive proc numhits are counted in the combat slice 3 (the other numhits types are not). Entity ids: none of this holds an entity id (procs are read from buffs when tried), so
nothing is added to the removal scrub / `assert_scrubbed`.

### Zone spell effects, wave 2 (`crates/zone`: spell_bonuses.rs, spell_triggers.rs, spell_cures.rs, spell_dispel.rs, spell_illusion.rs, spell_summon_item.rs, spell_hate.rs) - upstream 1d9cb5c, unit-tested

The gap list with every spell effect id weighted by its use in `spells_new` is kept by the worker in `gap_W1_*.md` (results dir); this section lists what a slice ported.

| Upstream | Port |
|---|---|
| `bonuses.cpp` - `Mob::ApplySpellsBonuses` (buff effects, `npc_spells_effects` rows) | `spell_bonuses.rs`, folded into `Buffs::stats` (the formulas' `spellbonuses`) for: attack speed 11 / 98 / 119 / 371 (haste, slow with the NPC's `slow_mitigation`, `SlowImmunity`), AC 1 / 416, ATK, stats 4-10 (CHA only with a non-zero base) and All Stats 159, the five resists 46-50, Resist All 111, Corruption 370 (NPC resists add the buff bonus, a client's resists are not computed anywhere in this port), the stat cap raise 262, Total HP 69, mana pool 97, endurance pool 190, max HP percent 214, HP / mana / endurance percent caps 408-410 (stored, not applied), regeneration (a positive SE 0 buff: `HPRegen`, SE 189: `EnduranceRegen`; both now read by `Client::CalcHPRegen` / `CalcEnduranceRegen`), the combat chances 169 (per skill) / 171 / 172 / 173 / 174 / 175 / 176 / 177 / 364 / 188 / 320 / 222 / 405, spell and fear resist chances 180 / 181, Fearless 102, hit chance 184 and accuracy 216 per skill, critical damage 330 / 496, strike through 196 / 292, slay undead 219, finishing blow 278 / 440, illusion persistence 238, spell effect resist pairs 378, Frenzied Devastation 212, archery 110. Kept C++ quirks: Dodge / Parry / DualWield / DoubleAttack / TripleAttack apply the "best wins" test after the "worst wins" one, Accuracy always writes the all-skills slot, a negative skill limit other than -1 is skipped (the C++ indexes before the array: memory safety). Not carried (no field or consumer yet): the other ~300 effects of the list. |
| `spell_effects.cpp` - `SpellEffect` SE_ApplyEffect 374, SE_SpellTrigger 340, SE_Chance_Best_in_Spell_Grp 469, SE_Trigger_Best_in_Spell_Grp 470; `mob.cpp` - `TrySpellTrigger`; `spells.cpp` - `GetHighestScribedSpellinSpellGroup` | `spell_triggers.rs`: the chance roll, the shared 1-100 roll of triggers adding up to 100 (one cast per spell: `spell_trigger_cast_complete`), the trigger's spell cast on the target through `spell_finished`, the best scribed rank of a spell group for a client caster (nothing happens without one). Not ported: SE_Trigger_Spell_Non_Item 475 (needs the item-click flag of the cast). |
| `spell_effects.cpp` - SE_PoisonCounter 36, DiseaseCounter 35, CurseCounter 116, CorruptionCounter 369; `Mob::CastOnCurer` / `CastOnCure` (386 / 387); `DoBuffTic` SE_CastOnFadeEffect 289 / NPC 377 / Always 373; `Mob::TryFadeEffect`; `AddBuff` counters | `spell_cures.rs`: a buff lands with `CalculateCounters` (the first non-zero of poison, disease, curse, corruption), a cure spell pays counters off in slot order ("You have cured your target of X!", the cured buff fades, its cast-on-curer / cast-on-cure spells), the cast-on-fade spells fire on the last tic, a rune, absorb or hit count that is used up fades through `try_fade_effect` (SE 373 / 333 cast their spell, one spell pass later because the fade code is not async). |
| `spell_effects.cpp` - SE_CancelMagic 27, DispelDetrimental 154, DispelBeneficial 209, Purify 291; `DispelMagic`, `TryDispel` | `spell_dispel.rs`: `Dispell Immunity` NPCs ("Your target looks unaffected."), the `nodispell` flag (0 = dispellable), the 32 + level-difference chance, one buff per dispel, Purify up to its count of the first slots (not charm, fear, the resurrection / revival sicknesses). The caster level bonuses of `GetCasterLevel` are not carried. |
| `spell_effects.cpp` - SE_Illusion 58 / IllusionCopy 156, `ApplySpellEffectIllusion`, `BuffFadeBySlot` | `spell_illusion.rs`: racial illusions with their gender, texture, helm and size rules, Elemental / Drakkin special cases (the Drakkin heritage goes into the packet only, `SetFaceAppearance` is not ported), the two gender-change spells that copy the caster's target, illusion persistence (a buff of the caster's own illusion with the bonus or `Spells:IllusionsAlwaysPersist`), `GetIllusionBlock`, the wear changes (clients only), the fade back to the base look. |
| `spell_effects.cpp` - SE_SummonItem 32, SummonItemIntoBag 109 | `spell_summon_item.rs`: the item (stackable: formula value up to the stack, charged: its charges, else 1) lands on the cursor after the spell's effects, a second item pushes the first, a bag takes the SummonItemIntoBag items (red messages for no bag / no room, lore conflicts say PICK_LORE). |
| `aggro.cpp` - `CheckAggroAmount`; `spells.cpp` - `SpellOnTarget` hate | `spell_hate.rs`: the hate of a detrimental spell on an NPC from its effects (damage, slows, stuns, mez, charm, fear, root, stat / resist debuffs, dispels, instant hate, mana drains), `hate_added` override, `bonus_hate`, the bard cap, pet and spell aggro rules, a negative result lowers the hate to at least 1, Harmony spells add none. Replaces the flat `bonus_hate + 1` of the first spell slice. The hate focus (SE 130) is applied (see "Spell focus effects, wave 2"). The heal aggro is ported (see "Spell focus effects, wave 2", wave 3). |
| `spell_effects.cpp` - `BuffFadeBySlot` | the "Your X spell has worn off of Y." message to the caster (or the master of a pet caster) of a buff that fades, not for bard songs or the buffed mob itself. |
| `aggro.cpp` / `spells.cpp` - `IsImmuneToSpell` | `spell_immunity.rs`: mesmerize (immune NPCs, the spell's maximum level, NPC casters ignore it with `Spells:NPCIgnoreBaseImmunity`), slow immunity, fear (immunity, a client cannot fear a client unless GM, the spell's maximum level), snare / root immunity, lifetap and sacrifice on self; the caster's message and the hate of the attempt (`CheckAggroAmount`, or 1 for a level limit). Charm stays in `charm_allowed`. Not ported: the Lua hook, the Warcry fear immunity. |
| `spell_effects.cpp` - SE_Mez 31, Silence 96, Amnesia 191, DivineAura 40; `Mob::Mesmerize` | `Buffs::{mezzed, silenced, amnesiac, divine_aura}` follow the buffs (set by `recalculate_buffs`, gone with the fade). A mezzed mob counts as stunned everywhere the port checks the stun (casting, item clicks, special attacks, melee, NPC spells and walking; the mez ends the cast and the walk); a silenced mob casts no spell (a client gets SILENCED_STRING, an NPC's spell AI waits); Divine Aura takes all damage. Not ported: the amnesia (discipline) block, blind, fear (the AI flee and the client's fear run), the divine aura's attack ban, the mez animation. |
| `spell_effects.cpp` - SE_Hate 192, SE_WipeHateList 63 | `spell_hate.rs`: a positive hate value adds the caster's hate (not a feigned client's), a negative one lowers it to at least 1, once for an instant spell and every tic of a buff; memory blur rolls the base value (the `IncreaseChanceMemwipe` bonus is not carried) and wipes the hate list with the "Your mind fogs" message; a mezzed target keeps its list through the mez spell's own blur. |
| `attack.cpp` - `CommonOutgoingHitSuccess` (`GetMeleeDamageMod_SE`, `GetMeleeMinDamageMod_SE`, `GetSkillDmgAmt`, `ApplyMeleeDamageMods`), `GetSkillDmgTaken` | the melee resolver (`combat.rs` `resolve_with`) applies SE 185 / 459 / 482 (damage percent per skill and all skills, at least -100, a warrior defender -5, a client's SE 168 melee mitigation), SE 186 (a minimum hit of a percent of the base damage), SE 220 / 418 (flat damage added after the crit), and the defender's SE 197 skill damage taken next to the script modifier. Item and AA parts of these are the bonus structs' (`ItemBonuses` does not fill them yet). Not ported: the positional (front / back) modifiers, the archery halving and bonuses, Backstab / Frenzy minimum caps, assassinate and headshot. |
| `spell_effects.cpp` - SE_SkillAttack 193 | `spell_effects.rs`: the caster's special attack with the spell's skill and the base value as weapon damage (`do_special_attack_damage`, hate included; skill 67 is Offense). Not ported: the limit value's chance-to-hit bonus, the focus (`Spells:AllowFocusOnSkillDamageSpells`), the throwing / archery variants (they use the melee path), the reuse time. |
| `spell_effects.cpp` - SE_CurrentEndurance 189 / Once 198, SE_Levitate 57, SE_ModelSize 89 / ChangeHeight 298 | `spell_misc.rs`: a client's endurance changes on landing (the buff's regen is the bonus), levitate sends the fly mode to everybody and ends with the last levitate buff, model size changes the size by the percent within two steps of the base size or sets the limit value; `change_size` is `Mob::ChangeSize`. A size change is not undone when the buff fades (as upstream). |
| `spell_effects.cpp` - SE_InterruptCasting 343, SE_NecPet 71 | Fixed vs the first spell slice: the interrupt effect was bound to id 193 (SkillAttack), so a skill attack spell tried to interrupt its target; it is 343 now, rolled once on landing (not for buffs) and on every tic of a buff against a cast that is not castable while stunned. SE 71 summons its pet like 33 / 106 / 108. |
| `spell_effects.cpp` - SE_Fear 23, SE_Blind 20; `BuffFadeBySlot`; `Mob::IsFeared` | `spell_fear.rs`: with `Combat:EnableFearPathing` an NPC runs from fear point to fear point (the AI's `currently_fleeing` path, fear run speed, until the last fear or blind buff fades), otherwise a stun for the buff's tics; a client's fear buff is cut to `Character:MaxFearDurationForPlayerCharacter` tics; blind makes an NPC run about, a beneficial instant blind spell cures blind buffs with a `TryDispel` roll. The client's fear run is ported (`client_fear.rs`, W1e): `Client::AI_Start` freezes the client (Animation 102, *LD*), the movement engine walks a stand-in `Npc` (`Client::fear_run`) from fear point to fear point at the fear speed with the client's position following, a rooted client stops, a casting one waits; position updates, casts, item clicks, auto attack toggles, animations and chat (non-GM) are refused while it runs (`IsAIControlled`: NOT_IN_CONTROL / "You try to speak but can't move your mouth!"); the fear buff's tic rolls `Spells:FearBreakCheckChance` against a charisma resist check and fades on a pass (`DoBuffTic` SE_Fear); `AI_Stop` (the last fear fading) sends PLAYER_REGAIN, OP_Charm owner 0, Animation 100 and clears *LD*. Deviations: control returns when the last fear buff fades (upstream: when any one fades), the target and a sitting posture are not restored, `Character:ProcessFearedProximity` and a charmed client's attack AI are not ported (no client charm). Not ported: the fear and mez checks of NPC aggro scans. |
| `attack.cpp` / `mob.cpp` - `MeleeLifeTap`, SE_MeleeLifetap 178 / Vampirism 45, SE_Flurry 279, SE_ProcChance 200, SE_ChangeAggro 114, SE_HundredHands 182 | the swing delivers heal (or hurt) the attacker by the percent of the damage (`melee_life_tap`), a client's triple attack may flurry into two more swings ("You unleash a flurry of attacks."), the weapon proc chance adds the buffs' ProcChanceSPA, the hate modifier scales a caster's or attacker's hate once on the NPC's list, Hundred Hands stretches (or shrinks) a client's and an NPC's attack delay (`Spells:Jun182014HundredHandsRevamp` picks the formula). Only the spell part of these bonuses is carried (items and AAs keep their own paths). |
| `effects.cpp` - `GetActSpellDamage`, `GetActDoTDamage`, `GetActSpellHealing`; `spell_effects.cpp` - `CalcFocusEffect` | the caster's `focusFc*` foci join the damage and healing of a client's spell (`FocusKind::Fc*`, from worn items, buffs and AAs like the other foci): SE 286 / 462 / 508 flat damage and 303 flat damage scaled by the critical ratio, SE 302 / 507 percent damage (507 also heals), SE 396 flat healing before the critical and 392 / 508 after it; DoT ticks take them too. Not ported when this row was written: the target's incoming foci (SE 296 / 483, 297 / 484, 393 / 394 / 395), SE 130, 287, 310, 339 / 383 / 481, 399, 413, the NPC spell damage and heal foci and the skill damage amount of `Spells:AllowExtraDmgSkill`; all of them landed in the focus waves below, the spell damage pass and the effect completeness pass (the ledger reads 0 `missing` effect ids). |

### Zone spell effects, non-focus remainder (`crates/zone`: spell_rest.rs, spell_invis.rs, spell_bonuses.rs) - upstream 1d9cb5c, unit-tested

| Upstream | Port |
|---|---|
| `bonuses.cpp` - `ApplySpellsBonuses` SE_ChangeFrenzyRad 30, SE_Harmony 86; `mob.h` `GetAggroRange` / `GetAssistRange`; `Mob::HarmonySpellLevelCheck`; `SpellOnTarget` | the smallest range of the buffs wins (a target above the spell's max level takes none); the NPC's aggro scan, the faction assist call, the leash and the scan range read `Npc::aggro_range` / `assist_range` (the buff's range replaces the type's). A client's Harmony / Change Frenzy Radius / Lull spell does not land ("Your target looks unaffected.") on a target above its max level or immune to pacify. Not ported: the same check at cast time (`DoCastingChecksOnTarget` does not exist here). |
| `spells.cpp` - the reflect block of `SpellOnTarget`; `bonuses.cpp` SE_Reflect 158; `effects.cpp` - `GetActReflectedSpellDamage` | `spell_rest.rs`: a reflectable (`spells_new.reflectable`) detrimental spell cast on a mob with a reflect chance (the buff's, the best chance wins with its resist modifier and effectiveness) is sent back at the caster as the reflector's spell, once (`land_spell_full` carries the reflect effectiveness), per `Spells:ReflectType` and the reflect messages (`Spells:ReflectMessagesClose`), the reflector's `NumHit::ReflectSpell` counted; the damage is the spell's base value times the effectiveness plus the item spell damage. Not ported: the AA and item reflect bonuses, the NPC spell focus / spell scale and the skill damage amount of the reflected damage. |
| `spell_effects.cpp` - SE_SpinTarget 64, SE_SetBodyType 367, `Mob::SetBodyType`; `CastOnNumHitFade` | spin stuns for its effect value (`IMMUNE_STUN` shouted to the caster for a stun-immune target or one above the max level, an NPC caster ignores the level with `Spells:NPCIgnoreBaseImmunity`); SetBodyType sets the body type for the buff and the fade puts `orig_bodytype` back (the Lua `SetBodyType(.., true)` overwrites it), a change to or from body type 11 or 65+ sends the NPC's despawn and spawn again; a spent hit count (`CheckNumHitsRemaining`, spell and type counts) casts the SE_CastonNumHitFade spells on the mob (the cast waits for the next spell pass like the other fade casts) and now also tries `TryFadeEffect` first. |
| `bonuses.cpp` SE_Invisibility 12 / 2 (314), SE_InvisVsUndead 28 / 2 (315), SE_InvisVsAnimals 29 / ImprovedInvisAnimals 316, SE_SeeInvis 13, SE_NegateIfCombat 94; `Mob::CalcInvisibleLevel`, `CalcSeeInvisibleLevel`, `SetInvisible`, `IsInvisible`, `BreakInvisibleSpells`, `BuffFadeByEffect`, `CommonBreakInvisible(FromCombat)`, `GetSeeInvisibleLevelFromNPCStat`, `DoBuffTic` | `spell_invis.rs`: the levels follow the buffs at every `recalculate_buffs` (levels capped at 254, undead not), a change of the invisibility level is sent as the invisibility appearance, the spawn packet's `invis` shows invisibility (and a client's hide); an NPC's `see_invis` / `see_invis_undead` columns become levels at spawn (the percent roll of the column); `is_invisible` (level versus the other's see level, undead and animal variants by the other's body type, hide versus `see_hide`) keeps NPCs from aggroing on an invisible client or NPC, makes the faction consider indifferent, and refuses a `OP_TargetCommand` on it. `BreakInvisibleSpells` runs on the client's cast, on a hit or a ranged or thrown attack (`CommonBreakInvisibleFromCombat`, which also ends a negate-if-combat buff, as does a cast), on a trap, a trade request, an item click and every detrimental spell landing on the mob; the buff tic of an invisibility spell (not a bard song) may cut the buff to three tics (`2 - 2 * (divination + 3 * level) / 650` percent) and warns "You feel yourself starting to appear." in the last tics. Not ported: sneaking (`BehindMob`) and Shroud of Stealth in `IsInvisible`, `BreakCharmPetIfConditionsMet`, the item and AA parts of `SeeInvis`, the GM invisibility flag, `#invis`, the invisible-only entity list filters (`EntityList` track, `/who`), eq-bot has no scenario for it. |
| `bonuses.cpp` SE_Stamina 24; `client_process.cpp` - `Client::DoEnduranceUpkeep` | `spell_invis.rs`: a buff with `endurance_upkeep` (Defensive and the other disciplines) sets the upkeep flag; once a second the client pays the upkeep of every such buff less the Stamina reduction (a buff paid up to the reduction is free), a buff it cannot pay for fades, and the flag clears with no such buff left. `TryTriggerOnCastRequirement` is not ported. |
| `bonuses.cpp` SE_SkillProcAttempt 427 / SE_SkillProcSuccess 429; `attack.cpp` - `TrySkillProc`, `GetSkillProcChances`, `HasSkillProcs` | `spell_rest.rs` `try_skill_proc`: a buff's two lists of up to four spells (`MAX_SKILL_PROCS`); each spell names the proc spell (base value) and its percent (limit value) and, with SE_LimitToSkill, its skill; one proc per try with the weapon speed (or the reuse time) chance, `OffensiveSpellProcs` counted. Tried from `try_spell_proc` (attempt and success) and once more on a landed client hit (success: the C++ rolls it twice, kept). Not ported: the item and AA lists, the defensive skill procs (block / parry / riposte / dodge), the ranged attack calls, the special attack calls, and the `LimitToSkill[skill]` bonus gate (W1b's SE 428 bonus: the proc spell's own limit decides here). |
| `bonuses.cpp` - `Mob::NegateSpellEffectBonuses`, SE_NegateSpellEffect 382 | `spell_bonuses.rs` `negate_spell_bonus`: a buff with 382 clears the spell bonus of the effect its limit value names (the carried effects: regen, haste, stats, resists, the avoidance and attack chances, the skill arrays, reflect, the ranges, the skill procs, mana regen, movement speed, fear, blind, divine aura) when its base value negates spell bonuses (0 all, 1 spell, 3 spell and item, 5 spell and AA). Kept: the two ranges are cleared to 0, not -1. Not ported: the item and AA bonus negation (those bonuses are not kept per source here). |
| `client_mods.cpp` - `Client::CalcMR`, `CalcFR`, `CalcCR`, `CalcDR`, `CalcPR`, `CalcCorrup`, `GetMaxMR` ... ; SE_RaiseStatCap 262 (resist caps) | `eq-formulas` `stats::calc_resist` (`Formulas::calc_resist`, a fork may override): the racial base (the Drakkin heritage), the class and level additions, the item, spell and AA bonuses, at least 1, at most `GetMaxResist` plus the cap mods (SE_RaiseStatCap 262 limits 7-12 from buffs and AAs, `mr_cap_mod` ...); `client_mob` fills `mr` .. `corrup` of a client, so a player's spell resists (and the spell resist bonuses of its buffs) count now; before only NPCs had resists. |
| `bonuses.cpp` - `AddItemBonuses` (`Worn.Effect` of type `ItemEffectWorn`) -> `ApplySpellsBonuses` into the item bonuses | `bonuses.rs` collects the worn effect spells of the equipment (and augments, tribute and guild tribute items), `Server::refresh_worn_fx` resolves their effects (`CalcSpellEffectValue` at the worn level) once a second and at every cast, `client_mob` folds them into the item bonuses with `apply_spell_bonus` (the effects `spell_bonuses::handles` knows). The reflect of an item and an AA (`aa_bonuses.rs` SE 158, SeeInvis 13) is tried after the buff's. Not ported: `Spells:AdditiveBonusWornType` (worn effects that add), the worn effects that need the buff walk's state (movement speed, mana regen), the NPC's worn effects. |
| `spell_effects.cpp` - SE_PercentalHeal 147, SE_CompleteHeal 101, SE_AddHatePct 455, DoBuffTic SE_AddHateOverTimePct 456 and SE_DistanceRemoval 441, `Mob::ResourceTap` (SE_ResourceTap 457); `bonuses.cpp` SE_PercentXPIncrease 337 | `spell_rest.rs`: a percent of the target's maximum hit points (cut by the max value, damage when negative) or 7500 times the effect value heals with the caster's healing / damage focus and criticals; the caster's hate on an NPC target changes by the percent (at least 1), once for the instant spell and every tic for the over-time one; a buff with distance removal fades on a tic once the target is further than the base value (int-truncated coordinates) from where it was hit; a damage spell (the instant one and every DoT tic) gives back a part per thousand of its damage as hit points (or damage when the base value is negative), mana or endurance by the limit value, at most the max value; the best percent exp increase buff sets the client's `XPRate` of the exp formulas. Not ported: `TryTriggerOnCastRequirement`. |
| `spell_effects.cpp` - SE_Leap 384, SE_ShadowStep 42; `bonuses.cpp` SE_AdditionalAura 353 / SE_IncreaseTrapCount 352 (buffs, worn effects) | `spell_rest.rs` `leap_effect`: levitation ends, a caster in sight of its own target jumps next to the effect's target (10 to 75 units away, the base value from it, the ground z of the map, a client by `move_pc`, an NPC by a GM move; the C++ divides by a zero distance, here nothing happens); an NPC under shadow step is sent home (`Mob::Gate`; the client does the rest). The aura and trap slots of `aura.rs` count the buffs' and the worn effects' best value besides the AA ones. `aura.rs` (SE_PersistentEffect 351) is another worker's. |
| `spell_effects.cpp` - `Mob::TryDivineSave`, `Mob::TryDeathSave`, `Mob::HasDied` / `GetDelayDeath`; `bonuses.cpp` SE_DivineSave 232, SE_DeathSave 150, SE_DelayDeath 328 | `spell_rest.rs` and the client branch of `death.rs` `apply_damage`: a killing blow on a client rolls the summed chance of the AA, item and buff divine saves, leaves 1 hit point, fades the divine save buffs, casts their trigger spells and Touch of the Divine (4789) on it and the client lives; a hit that takes a client under 16% of its hit points (from 16% or more) spends a Death Pact / Divine Intervention buff, which heals 300 (or `Spells:DivineInterventionHeal` for type 2, plus the later expansions' bonus heal above its level) on a charisma chance (`Spells:DeathSaveCharismaMod`, at most 95%) and says so close by; the client's death line is -11 less the delay death bonuses (buffs, AAs). Not ported: the same for NPCs, Unfailing Divinity (277: nothing sets `ExtraDIChance`). `TrySpellOnDeath` is ported (see the kill and death procs row). |
| `spells.cpp` - `Mob::CheckSpellStacking` (`StackingCheck`) buff stacking prevention, SE_AStacker .. SE_DStacker 446 - 449 | `buffs.rs` `stacker_blocks`: a buff of a B stacker keeps an A stacker spell out (C keeps B, D keeps C) until its last tic, unless it carries a cast-on-fade effect; kept: the same kind is compared by effect id, not by value, so it only blocks for a stacker value of 446 and up. SE_ManaAbsorbPercentDamage 329 was already ported in `spell_mods.rs`. Not ported: SE_ImprovedTaunt 444 (its hate modifier sits in each `AddToHateList` call site here), the off-hand damage shield mitigation 305. |
| spell and melee push; SE_GravityEffect 424; `Mob::ProcessForcedMovement`; SE_ProcOnKillShot 360, SE_ProcOnSpellKillShot 365, SE_SpellOnDeath 361 (W1e) | `forced_movement.rs`, `spell_kill.rs`, `combat.rs` `melee_push`, `spell_effects.rs`: SE 424 is a no-op in upstream too (its case only breaks). A spell's `pushback` / `pushup` ride in the action packet (`force`, `hit_pitch`: a client is moved by its own client); an NPC is shoved only with `Spells:NPCSpellPush` (default false): `m_Delta` and `ForcedMovement` 6. A melee hit with `Combat:MeleePush` (default on, chance `MeleePushChance` for NPC targets, always for clients, not when rooted) sends the skill's force in OP_Damage (bash and backstab 0.3, kick 0.2, intimidation 2.5 ...) and an NPC target is pushed (force x 0.1, `ForcedMovement` 3 once per 500 ms; none for NPC to NPC without `Combat:NPCtoNPCPush`); the pushed NPC moves on its movement timer, sliding along walls it would hit (eight points 3 units around it). Kill shots: a killer rolls the spell it was killed by (365), then the AA, item and buff lists (360: spell, chance, minimum kill level; the AA form uses level - 15 of the owner) and casts the spell on itself; death spells (361) fire on the dying client or NPC before the death, and `Spells:BuffsFadeOnDeath` fades its buffs. Kept: a buff stores its death spell as (limit, base), an AA or item as (base, limit). Not ported: `IsPermaRooted` / `IsPseudoRooted` (a rooted-for-good NPC is pushed), the extra `TrySpellOnKill` of the upstream XP code for a grouped or raiding killer and its gray con exception (a solo killer gets it), the resist difficulty argument of the kill spells. |
| SE_Taunt 199, SE_AETaunt 206, SE_ManaDrainWithDmg 401, SE_EndDrainWithDmg 402, SE_ManaBurn 350, SE_HealGroupFromMana 400, SE_BalanceHP 153, SE_BalanceMana 187 (W1e) | `spell_tail.rs`: Taunt makes the caster taunt the NPC target (`Mob::Taunt` from a spell: base = chance bonus, limit = bonus hate), AE Taunt taunts every attackable NPC in sight within 40 units (or the spell's max) and 10 of height (`EntityList::AETaunt`, also usable by the Lua `Client:AETaunt`); the drains take the target's mana or endurance (base, or all of it) and, kept C++ quirk, pass `base / -10 * limit` (negative) to `Damage`, which raises the target's hit points by that; Mana Burn burns the caster's mana (up to base) into limit x mana / 10 damage (detrimental) or healing; Heal Group from Mana does the same into the caster's group members within range (200 when 0, split evenly; the caster alone when ungrouped); Balance HP / Mana set every group member within range to the same loss (average of the missing amounts, limited, plus the base percent penalty, at least 1 left). SE_Destroy 41 depops an NPC of level 52 or less (a higher one: the caster reads "Your target is too high level to be affected by this spell."; upstream sends it to the target, which is an NPC), SE_TossUp 84 damages an NPC by |value|, SE_CallPet 103 (cast on the owner) moves the pet to it and stops its walk when it has no target. Not ported: the raid forms (a raider acts as ungrouped), NPC mana (an NPC has none here). Still not ported in the landing path (see `gap_W1e`): Revive 81, Doppelganger 300, Fading Memories 194, Army of the Dead 306 / Wake the Dead 299, AE Melee 211, Rampage 205 (needs `EntityList::AEAttack`), AddFaction 19 (needs the spell faction bonus map), the corpse summons 91 / 332 / 338 / 388, Locate Corpse 77, Bind Sight 73, the LDoN chest effects 164 - 166, MassGroupBuff 203, Sentinel / Sense* / Identify. |
| SE_Revive 81, SE_SummonToCorpse 332, SE_SummonCorpse 91, SE_SummonCorpseZone 388, SE_SummonAndResAllCorpses 338, SE_LocateCorpse 77, SE_SenseDead 52 / SenseSummoned 53 / SenseAnimals 54, SE_Sentinel 76 (W1f) | `spell_corpse.rs`: a rez spell is aimed at a player corpse and lands on it (`Corpse::CastRezz`); SummonCorpse brings the target's corpse (a client in the caster's group, or the caster) to the caster when its level is under the spell's value (`Corpse::Summon(client, spell = true)`: no consent, no distance); SummonCorpseZone and SummonAndResAllCorpses use `Client::SummonAllCorpses` (the character's corpses of every zone come to the client's feet, unburied; the second one also rezzes them at 100% and gives the experience back); LocateCorpse (and the Sense effects for the closest NPC of a body type, client pets left out) turn the caster toward the closest corpse and send the target command; Sentinel only tells the caster. Kept C++ quirks: SummonCorpse checks that the target is a member of ITS OWN group (always true), so any client the caster targets can be summoned; a non-client target is "Target player not found" (upstream casts it without a check). Not ported: the raid forms of the group checks (a raider acts as ungrouped), the buff tick form of LocateCorpse (`DoBuffTic`), the server-side target of LocateCorpse (the client gets the target command only). |
| SE_Rampage 205, SE_AEMelee 211, SE_FadingMemories 194, SE_AddFaction 19, SE_BindSight 73, SE_MassGroupBuff 203 (W1f) | `spell_melee.rs`: Rampage is `EntityList::AEAttack` (every attackable NPC within 40 or the spell's range gets `base` attack rounds, at most `limit` NPCs; a client that is not a monk or ranger runs `DoAttackRounds`, see `client_attack_rounds`); AEMelee starts the Rampage timer for value x 10 s (a "live bug" kept) and the client melee tick does an `AEAttack` of 40 with each primary round while it runs; Fading Memories rolls `base` percent, drops the target from every NPC hate and rampage list (level limit by `Spells:UseFadingMemoriesMaxLevel`, memory fade immune NPCs excepted), clears the zone's feign memory and turns it invisible (messages as upstream; a non-client target removes the CASTER, kept); AddFaction stores the one alliance bonus (`current_alliance_faction`) that the client's faction level and `GetModCharacterFactionLevel` add; BindSight points the caster at the mob and lets the target check measure from it, the fade clears it; Mass Group Buff sets the flag (message and all) and the next group buff of a spell with `can_mgb` hits the clients and client pets within its area range of the caster for twice the mana (`EntityList::MassGroupBuff`). Not ported: the Shroud of Stealth hide of Fading Memories, horses are not skipped by AEAttack, the extra attack chance bonuses on the secondary slam. |
| SE_Doppelganger 300, SE_WakeTheDead 299, SE_ArmyOfTheDead 306 (W1f) | `spell_pets.rs`: Doppelganger makes `base` copies of the caster (the pets table entry of the spell names the template; level, race, gender, size, AC, strength, dexterity, agility, resists, looks and weapon models of the caster) for `max` seconds around the caster, sent after the spell's target; WakeTheDead / ArmyOfTheDead make `1` / `base` animated corpses from the closest corpses (any kind, 250 units, none used twice) of the caster's target, with the class table of `Mob::WakeTheDead` (spell list, special abilities, hit point and damage factors) on npc type 500; the target hates the caster for the spells. Kept: the corpse is not used up. Not ported: stamina and charisma of the doppelganger (no NPC type column), the armor tint table beyond the nine slots. |
| SE_AppraiseLDonChest 164, SE_DisarmLDoNTrap 165, SE_UnlockLDoNChest 166 (W1f) | `ldon.rs`: the packet handlers' bodies are `HandleLDoNSenseTraps / Disarm / PickLock(chest, skill, type)`; the spell calls them with the spell's max value as the skill and the cursed type for a `ST_LDoNChest_Cursed` spell, the magical type for a target spell (a chest of the other kind says it cannot be done). |
| SE_SpellCritChance 170, SE_SpellProcChance 250, SE_ExtraAttackChance 266 / 498 / 499, SE_Amplification 118, SE_AllInstrumentMod 179 (with 260 AddSingingMod, 261 SongModCap), SE_TriggerMeleeThreshold 453, SE_TriggerSpellThreshold 454, SE_ReduceSkillTimer 227 (W1f) | consumers: 170 adds to the spell critical chance next to 294; 250 is the `TrySpellProc` chance bonus (the buff procs used ProcChanceSPA 200 before, which belongs to the weapon procs: `TryWeaponProc` now adds it, the AA, buff and worn effect bonuses together); 266 / 498 / 499 give a double attack a chance of extra swings (`ExtraAttackChance` two handed primary, `Primary` one handed, `Secondary` off hand); 118, 179, 260 and 261 are in `GetInstrumentMod` with the AA and buff mods per instrument, the song cap and the base effects focus (an AA click effect is not told apart: it gets the mod); 453 / 454 fade a buff whose limit one hit beats and cast its spell (`TryTriggerThreshHold`; a spell's damage now also goes through `ReduceAllDamage` as upstream); 227 takes seconds off the reuse of hide, feign death, mend, disarm traps, sense traps and the combat abilities (`GetSkillReuseTime`: the best buff and worn effect for the skill named by the limit, plus the AAs; mend has no floor upstream, it is 0 here). SE_Metabolism 233 is ported (see "Player state leftovers"). Not ported: SE_ReduceSkill 122 (nothing reads it upstream either), SE_SympatheticProc 383 (see above). |
| `Mob::PassCastRestriction` (the SpellRestriction ids), a spell's `cast_restriction`, the limit value of SE_CurrentHP / SE_CurrentHPOnce, SE_TriggerOnReqTarget 442 and SE_TriggerOnReqCaster 443 with `Mob::TryTriggerOnCastRequirement` (W1f) | `spell_restriction.rs`: the whole switch (body types, races, classes, hit point / mana / endurance bands, levels, buffs, pets on the hate list, the ranges 221-240 / 501-519 / 600-634 / 10000-11000, and the ids upstream lets pass unchecked: stances, expansions, achievements) with the single condition cases generated from the C++ and the block cases written out. A client's cast (`handle_cast_spell`) is stopped when its target fails `cast_restriction` ("Your target does not meet the spell requirements."), and SE_CurrentHP (landing and tic) / SE_CurrentHPOnce with a restriction in the limit value do nothing to a target that fails it; a buff with 442 / 443 casts its spell on its owner and fades once the owner passes the restriction, tried after a hit, and after a cast that cost mana. Kept C++ quirks: `IS_NOT_ANIMAL_OR_HUMANOID` passes everything, `IS_LEVEL_ABOVE_34` tests `< 34`, `IS_GIANT` says giants. Fixed vs C++: the endurance conditions of a non client read as 0 (upstream casts an NPC to a client). The caster requirement, the per id texts and the NPC casters' checks are ported (see "Player state leftovers"). Not ported: `TryTriggerOnCastRequirement` from the mana and endurance losses of the absorb effects, the endurance upkeep and mana drains, stances (`IN_*_STANCE` pass), raid boss / `IsEngaged` for a client (false). |
| SE_SummonPC 82 (Call of the Hero), SE_StopRain 93, SE_FleshToBone 207, SE_GroupFearImmunity 204 with the Warcry fear immunity, SE_HPToMana 324, SE_EyeOfZomm 67 (W1f) | `spell_last.rs`: Call of the Hero moves a client in the caster's group or raid group to the caster (`SummonPC` zone mode, "You have been summoned!"), clearing the target's aggro when the caster is `Spells:CallOfTheHeroAggroClearDist` or more away (0: always); a refused summon says "You must first target a group member."; an NPC caster in melee range does nothing with `Combat:SummonMeleeRange` off; an NPC target says "This spell can only be cast on players."; Stop Rain ends the weather at once and tells the clients; Flesh to Bone turns the stack of meat, flesh or parts on the cursor into as many bone chips (13073); Group Fear Immunity starts the Warcry timer (base x 10 s) of the caster's group or raid group, and a fear spell on a client with that timer running is refused ("Your are immune to fear."); HPToMana buffs pay a cast's mana cost in hit points (the ratio of the buff, the lowest wins) and the mana stays (`DoHPToManaCovert`). Also: the group checks of SummonCorpse / SummonCorpseZone use the caster's raid group as upstream. SE_EyeOfZomm 67 makes the temporary pet "Eye_of_<caster>" (the spell's pets entry, buff duration x 6 seconds), the client's position updates for it move it (`controlled_mob`, as `Handle_OP_ClientUpdate` does), and the buff's fade lets it go after 6 more seconds. Not ported: SE_TrueNorth 56 and the other effects upstream leaves to the client. |
| SE_MakeDrunk 160, SE_Knockdown 380, SE_UltraVision 66, SE_InfraVision 65, SE_Screech 123, SE_Lycanthropy 44, SE_Lull 18 and the other effects `Mob::SpellEffect` leaves to the client or lists as "handled elsewhere" | nothing to do on the server (upstream's switch ends in `break` for them): marked ported in the gap list. |

Tests: `spell_rest.rs`, `spell_invis.rs`, `procs.rs` and `spell_bonuses.rs` unit tests (landing, fade, reflect, harmony, spin, body type, invisibility levels and breaks, upkeep, skill procs). Fixed vs C++: none. Kept C++ quirks: the skill success proc rolls twice on a hit; Harmony's cast-time check is missing upstream for NPC casters (`IsClient()` only).

### Bind and teleport spell effects (`bind_effects.rs`)

Upstream: `spell_effects.cpp` SE_BindAffinity (25), SE_Gate (26), SE_Teleport (83), SE_Succor (88), SE_Teleport2 (145),
SE_GateCastersBindpoint (309), SE_GateToHomeCity (322); `zoning.cpp` `Client::SetBindPoint`, `Mob::Gate`, `NPC::Gate`,
`Client::GoToBind`; `zone.cpp` `Zone::IsSpecialBindLocation`. Before this the spell landed and none of these did anything
(soulbinders did not bind: `eq.self_cast(2049)`).

- Bind Affinity: a GM or `Character:BindAnywhere` binds anywhere (the GM gets the message); else the zone must allow binds,
  and outside a city only a self-cast, or another caster's inside the special boxes, binds (`CANNOT_BIND` otherwise). The
  target gets OP_Action + OP_Damage (type 231, a client caster too), `SetBindPoint(base value - 1)` (an index outside 0-3 is 0;
  the target's own position, the persistent instance only), `character_bind` saved, then `Save()`. Only the bind slot of the
  effect is set (upstream's 2nd/3rd recall TODO is the same).
- Gate: not with a Translocational Anchor (SE_AntiGate) buff, the base-value roll, `GATE_FAIL` to the caster; the limit value - 1
  picks the bind (0: GateToBindPoint, the others MovePC to that bind). An NPC says `GATES` nearby, goes to its spawn point and
  heals to `NPC:NPCHealOnGateAmount` percent when `NPC:NPCHealOnGate` is on and it is at or below it.
- Teleport/Teleport2/Succor: spell y, x, z, heading in the zone named by `teleport_zone` ("same" = here); Succor rolls
  `Spells:SuccorFailChance` (`SUCCOR_FAIL`), moves with EvacToSafeCoords, `Spells:EvacClearCharmPet` and
  `Spells:EvacClearAggroInSameZone`. An NPC hit by a teleport to another zone is depopped unless a client owns it
  (upstream's missing braces make a client-owned pet's case an early `break` as well); an NPC in the zone is moved (GMMove).
- GateCastersBindpoint: the caster's bind (base value - 1) for the target; GateToHomeCity: bind 4.
- Not ported: Mob::Gate's NPC-owned-pet handling beyond the above; SE_Translocate is in "Translocate and Sacrifice".
- Tests: unit tests (bind in a city, outside, refused, GM, BindAnywhere, special boxes, gate to bind 0 and 1, teleport, succor
  fail, caster bind, home city) and `itest_bind` (a client casts Bind Affinity: the `character_bind` row changes; casts a gate:
  OP_RequestClientZoneChange).

### Zone tribute and guild tribute (`crates/zone`: tribute.rs, guild_tribute.rs; world side in `crates/world/src/guilds.rs`) - upstream 1d9cb5c, unit-tested

| Upstream | Port |
|---|---|
| `tribute.cpp` - `ToggleTribute`, `DoTributeUpdate`, `SendTributeTimer`, `ChangeTributeSettings`, `SendTributeDetails`, `TributeItem`, `TributeMoney`, `AddTributePoints`; `client_packet.cpp` - `Handle_OP_OpenTributeMaster`, `OP_TributeItem`, `OP_TributeMoney`, `OP_SelectTribute`, `OP_TributeToggle`, `OP_TributeUpdate`, `OP_TributeNPC`; `client_process.cpp` tribute timer; `bonuses.cpp` tribute items | The tribute master window (a `Class::TributeMaster` NPC within `USE_NPC_RANGE2`), donations (an item's `Favor` per piece, platinum one point each), the choice of up to five tributes with their tiers (`OP_TributeUpdate`, validated against the tables), activation (level check, the cost in points, a full ten minute timer, the items summoned into the tribute slots 400-404 with `ItemPacketTributeItem`), the timer paying again when it runs out, the saved timer rest (`0xFFFFFFFF` when off), `character_tribute` saved with the character, and the tribute items counted by `ItemBonuses::calc` without the equip check. Kept: the level check switches the tribute off and the activation goes on without charging that tier. |
| `tribute.cpp` - `SendGuildTributeDetails`, `DoGuildTributeUpdate`, `SendGuildActiveTributes`, `SendGuildFavorAndTimer`, the opt in and donation replies; `client_packet.cpp` - `Handle_OP_OpenGuildTributeMaster`, `OP_GuildTributeSelect`, `ModifyBenefits`, `OptInOut`, `SaveActiveTributes`, `Toggle`, `DonateItem`, `DonatePlat`; `worldserver.cpp` - the `ServerOP_GuildTribute*` cases; `guild_base.cpp` favor and tribute rows | The guild's tribute settings (`Guild::tribute`, with `guilds.favor` and `guild_tributes` loaded at boot and on refresh), the seven client packets, the donations (guild favor by item or by platinum at `Guild:TributePlatConversionRate`, the member's total and last donation time), every world message (update, activate, opt in toggle, favor and timer, active tributes, donations) answered to the guild's clients, the two guild tribute items in the slots 450 and 451 for opted in members (level rule `Guild:UseCharacterMaxLevelForGuildTributes`), counted by the bonus path. World keeps the timers and the favor payments (already ported). |

Not ported: the player event log lines of the donations.

### Zone and world shared tasks (`crates/world`: shared_tasks.rs; `crates/zone`: shared_tasks.rs, tasks.rs, task_manager.rs) - upstream 1d9cb5c, unit-tested and tested with two bots through the whole stack

| Upstream | Port |
|---|---|
| `shared_task_manager.cpp`, `shared_tasks.cpp` (world) | `SharedTaskManager`: the state restored from `shared_tasks`, `shared_task_members`, `shared_task_activity_state` and `shared_task_dynamic_zones` at boot, the request (group, raid or solo members; level, level spread, player count, GM bypass, replay and request timers), creation with its rows, the accept to every member (only the requester gets the NPC), the member list to everybody, absolute activity updates (clamped, saved, sent to every member), `HandleCompletedActivities` (lock at the lock activity) and `HandleCompletedTask` (completion row and replay timers for every past member), invites (`CanAddPlayer` with its messages), adding, removing, leader changes and the new leader after a leader leaves, the two minute terminate timer under the minimum, `Terminate`, `RemoveEveryoneFromSharedTask`, expiry, purge, lock, end by task and by dynamic zone. The messages to the players go through the cross zone messages (`CZMessage`, `CZClientMessageString`), which the zone did not handle before. |
| `shared_task_world_messaging.cpp`, `shared_task_zone_messaging.cpp`, `task_client_state.cpp`, `task_manager.cpp`, `client_packet.cpp` (zone) | The shared task slot of `ClientTaskState`, `AcceptNewTask` asking world and taking the task when world answers (with world's accept time), `IncrementDoneCount` sending the new count to world first and applying world's absolute count, completion lingering in the task window, `CancelTask` and `/taskquit` through world, the member list, member change and invite packets, `OP_SharedTaskAddPlayer`, `RemovePlayer`, `MakeLeader`, `InviteResponse`, `AcceptNew`, `Quit`, `PlayerList`, the shared task selector (`OP_SharedTaskSelectWindow`), the failure banner, the purge, and the state rebuilt from world's rows at zone-in. |

Shared task dynamic zones (`world/dz_mgr.rs`, `world/shared_tasks.rs`, zone `dz.rs`): ported: a task with a `dz_template_id` makes its dynamic zone when it is accepted (`LoadDynamicZoneTemplate`: the template row, the task's player limits, the longer of the template's and the task's duration, a `Mission` type dynamic zone, the task leader as its leader, every task member as a member; the instance, `dynamic_zones`, `dynamic_zone_members`, `instance_list_player` and `shared_task_dynamic_zones` rows), `ServerOP_SharedTaskCreateDynamicZone` (the cereal archive of `Client:CreateTaskDynamicZone`, which the zone builds and world reads; the player limits are filled in by world from the task), members kept in step (a player added to the task is added, a removed or leaving one loses the instance, a new task leader leads the dynamic zone, the end of the task, `RemoveEveryone` and a purge empty it), the zones told to reload it (the zones keep the database as their truth, see "Zone instances and dynamic zones"), door switches (`Client::TryMovePCDynamicZoneSwitch`: one matching dynamic zone moves the character in, several send `OP_DzChooseZone`; the `Touch` task activity of the switch; a door whose switch no dynamic zone of the character has opens as a normal door), Lua `Client:CreateTaskDynamicZone`. Not ported: world's cache and `DynamicZone::Process` (the instance timer ends the dynamic zone, no expiry warning or empty-shutdown rule), the cereal `ServerOP_DzCreated` flow, the member statuses; a task that is not shared has no dynamic zone call; the dynamic zone's name is the zone's long name without the version fallback.
Not ported: the shared task is not written to `character_tasks` (the zone rebuilds it from world's rows at every zone-in, which is what upstream's sync does); the selector checks the requester's own level (world checks the whole group or raid at the request); `/kickplayers task` has no command wired (`kick_players_shared_task` is there); the task timers list (`OP_TaskTimers`) and the completed shared task history (`LoadClientSharedCompletedTasks`).

Tests: unit tests in tribute.rs, guild_tribute.rs and the zone and world shared_tasks.rs; the eq-bot full flow runs a shared task with two bots (the script assigns it to the first, the first invites the second, the second accepts, a walk completes the explore activity for both, world records the completion, the second quits).

### Zone spell and look client opcodes (`crates/zone`: spell_client_ops.rs, bandolier.rs, appearance_ops.rs) - upstream 1d9cb5c, unit-tested

| Upstream | Port |
|---|---|
| `Handle_OP_Buff`, `OP_BuffRemoveRequest`, `OP_SwapSpell`, `OP_DeleteSpell`, `OP_LoadSpellSet`, `OP_TestBuff` | Clicking a beneficial buff off (a detrimental one is only echoed), removing a buff of the player or the pet by slot (a GM any; only beneficial buffs and bind sight come off), swapping and deleting spell book slots (the book is saved), clearing the gems a spell set names, and `EVENT_TEST_BUFF` when `Character:EnableTestBuff` is on. |
| `Handle_OP_Bandolier`, `CreateBandolier`, `RemoveBandolier`, `SetBandolier`, `MoveItemToInventory`, `Handle_OP_PotionBelt` | Create takes the weapon slots, remove clears, set swaps the weapons in (one charge of ammo, the old weapons back to the first free slot the way the client does, the cursor when full) and holds the next change for `Character:BandolierSwapDelay`; the potion belt takes and empties slots 0-3 (the emptied row is deleted too: the C++ leaves it). `character_bandolier` and `character_potionbelt` are written. |
| `Handle_OP_ApplyPoison` | Rogues only; a poison above the level is refused, a roll of three in four keeps the proc on `Client::poison_proc`; the poison is always used up. |
| `Handle_OP_Dye`, `DyeArmor`, `Handle_OP_FaceChange`, `SetFaceAppearance`, `Handle_OP_Illusion`, `SendWearChange` | Dyeing worn armor costs a Vial of Prismatic Dye per changed tint, saves the color and shows the new wear change to everybody; a face change updates and saves the profile and goes to the others as `OP_SetFace`; an illusion changes a Game Master's race for everybody. |

Not ported: the poison proc is only remembered (nothing in `procs.rs` tries it yet), the wear change duplicate filter, the illusion texture, face and size fields (upstream ignores them too).

### Zone combat, third slice (`crates/zone`: feign.rs, disarm.rs, mend.rs, special_attacks.rs, spells.rs, procs.rs) - upstream 1d9cb5c, unit-tested

| Upstream | Port |
|---|---|
| `client_packet.cpp` `Handle_OP_FeignDeath`, `Mob::SetFeigned`, `ClientFeignAggro` / `ClearFeignAggro`, `NPC::CheckSignal` feign memory, `Client::feign_memory_list` | Skill roll with its fail message and timer, the aggro wipe (immunity special 27 keeps the hate, level 35+ NPCs remember at `FeignDeathMemoryChance`-style 60 percent, else the XTarget slot goes), the 2 minute zone forget, standing up on any appearance change, no melee or hate while feigned, hostile spells break it, SE 74. The NPC memory ids are scrubbed in `MobState::detach_entity` and checked in `assert_scrubbed`. |
| `Handle_OP_Disarm`, `NPC::Disarm`, `Object` from an item | The 8 s shared timer, the checks, the chance by skill and level, the weapon leaving the NPC (loot list and `OP_WearChange`) and landing on the ground unless magic or no-drop, skill-ups. |
| `Mob::RogueEvade`, `Handle_OP_Hide` | The hide key while an NPC hates the rogue keeps 40-70 percent of the hate. |
| `Handle_OP_Mend`, `Handle_OP_Bind_Wound`, `Client::BindWound` | Mend: the quarter heal, critical mend, worsening at a low skill, 6 minute timer. Bind wound: the bandage, 10 s timer, both heal formulas (`UseOldBindWound`), range and movement checks, the target scrub (`bindwound_target`). |
| `Handle_OP_CastSpell` ability slot, `Client::DoClassAttacks`, `NPC::DoClassAttacks` | Lay on Hands and Harm Touch as spell casts with their 4300 s timers (a Paladin's death clears the Lay on Hands one), the Harm Touch level pick, `HarmTouchCritRatio`, Unholy Aura disease resist, the Improved Lay on Hands AA, and the NPC Shadow Knight / Paladin knight attacks. |
| `Mob::TrySpellProc`, `GetSpellProcLimitTimer`, `PassLimitToSkill`, `NPC::AI_AddNPCSpells` procs, `CheckNumHitsRemaining` | Proc limit timers (SE 512, per origin and kind), the skill limiter (SE 428), AA procs (melee, ranged, defensive), an NPC spell list's attack / ranged / defensive procs (the parent list's when it has none), and the offensive / defensive proc numhits (`numhits` copied to the buff at cast). |

Review fixes: a disarm needs the Disarm skill; `ReduceAllDamage` (mana and endurance absorb) and the incoming hit and incoming damage hit counters (`NumHit` 6 and 8) run for melee hits; a NegateAttacks buff without a hit count never fades; Frenzied Devastation counts for the spell critical chance; an NPC Cleric gets the innate heal focus. Damage shield mitigation from items (amount, percent, off-hand) and the item spell critical chance need the item worn effects, which are not ported; the damage shield type is the guess from the resist type because this schema has no `damageshieldtype` column (the same result as upstream with that column empty). `TryTriggerThreshHold` after a melee hit is not ported.

Not ported: twinproc, `ProcChanceSPA`, the NPC ranged attack's innate proc (the ranged list proc fires from a client's or NPC's ranged slot only through `try_spell_proc`), the other `numhits` types, the aura scrub.

### Zone NPC AI, slice 2 (`crates/zone`: ai.rs, aggro.rs, faction.rs; tests in those files and itest_npc_ai.rs) - upstream 1d9cb5c, unit- and fake-client tested, not live-tested

Ported from `aggro.cpp`, `mob_ai.cpp` (non-casting parts), `fearpath.cpp`, `faction.cpp`, `client.cpp` (`Handle_OP_Consider`, `SetFactionLevel`, `RewardFaction`), `hate_list.cpp` (`DoFactionHits`).
- Faction aggro: `faction_list` / `npc_faction` / `npc_faction_entries` / `faction_base_data` / `faction_association` loaded into `CombatData`; `faction::client_reverse_faction_con` (`GetReverseFactionCon`), `check_npc_faction_ally`, `aggro::WillAggro` (`Mob::CheckWillAggro`: radius, level and con rules, `Aggro:*` rules, heroic CHA, line of sight). Client scan keeps the upstream cadence (`Aggro:ClientAggroCheckIdleInterval`).
- NPC-vs-NPC aggro (`DoNpcToNpcAggroScan`, `NPCAggroImmunity`/`ClientAggroImmunity`), assist by faction and assist radius (`AIYellForHelp`, `NPCAssistCap` rules, 3 s assist timer), social aggro on first hate.
- AI pass (`ai.rs`): engaged / no-longer-engaged edge, `AI_Event_Engaged` quest events, target check timer, `CheckFlee` on damage, flee percent / `FleePercent` / `AlwaysFlee` / `FleeIfNotAlone` ally count, fear speed, `CalculateNewFearpoint` (random points through the navmesh), 6 s flee tic, z-clip, rooted facing, pursuit with `navigate_to` (navmesh `FindPath`, straight line without a nav file) once the NPC is engaged.
- Faction hits on kill: `HateList::DoFactionHits` (`faction_id` + `faction_amount` through `RewardFaction` with `faction_association`, else the npc_faction list), merit rule (`NPC:EnableMeritBasedFaction`, killer only), `character_faction_values`/`faction_values` row saved, personal faction clamp (+/-2000 or `faction_base_data`).
- `/consider` (`OP_Consider`): faction and con colour, the remaps (Apprehensively/Scowls, Dubiously/Threateningly), hate-list override, own pet / PvP bytes, LDoN treasure name.
- Tether and leash were ported in combat slice 2 (`special_attacks.rs`); this slice does not repeat them.
- Kept upstream quirks: vanilla 1d9cb5c sends no `OP_FactionUpdate` (the hit is a `MessageString` FACTION_BETTER/WORSE/BEST/WORST, or the "adjusted by" text with `Client:UseLiveFactionMessage`); `Aggro:ExcludedFleeAllyFactionIDs` is split on ',' while its default uses '|', so only faction 0 is excluded; `CalculateNewFearpoint` passes `GetZOffset()` as z to the pathfinder. Not a quirk: the no-map fear fallback (C++ dereferences a null map).
- Difference: the engaged events fire on the AI pass edge instead of inside `AddToHateList`; the "frustrated" NPC-target check is approximated.
- Not ported: sneak pull (spell fear and blind are ported: see "Zone spell effects, wave 2"), underwater-only NPC rule, feign checks in aggro (invisibility is checked: see "Zone spell effects, non-focus remainder"), raid/group merit faction, `EVENT_CONSIDER`, raid-target consider text, NPC regeneration (`AI_EngagedCastCheck` is ported: see "Zone spells, slice 2: NPC spellcasting").
- Zone entity removal: `AiState` stores no entity ids (the fear point is a position); hate entries are already scrubbed by `clear_combat_target`.

### Live-test fixes, round 2 (2026-11-30)

- **Buy with a full inventory** (`merchant.rs`, OP_ShopPlayerBuy, upstream client_packet.cpp:14126): upstream takes the coin first and
  refunds nothing when the item has no room ("shouldn't we be reimbursing" in its comments). Deliberate fix (data loss): the coin check
  and a dry run of the stacking / free slot lookup (`buy_has_room`) come before `TakeMoneyFromPP`; a refusal prints upstream's red
  "You do not have room for any more items." and moves no coin. Test `merchant_buy_with_full_inventory_keeps_the_coin`.
- **Sell "Tried to sell possessions that were NULL"**: the sale called DeleteItemInInventory with `client_update = true`; upstream passes
  the default `false` (the client removes the item itself from the OP_ShopPlayerSell reply). Test asserts no OP_DeleteItem/DeleteCharge.
- **Loot with a full inventory**: no code change. The 8 copper stayed because the test character is a GM: upstream
  (MakeLootRequestPackets) only *shows* the coin to a GM (GMPeek / GMAllowed) and gives it to a player; item looting puts the item on the
  cursor (Loot All with one free slot works the same way as upstream: auto-loot, else cursor).
- **`#scribespells`, `#unscribespells`** (`gmcmd_cmds.rs`, `spell_data.rs` gets `name`/`spell_group`/`rank`): Client::ScribeSpells with
  GetScribeableSpells (group cache from `spells_new`), the OP_MemorizeSpell (scribing) / OP_DeleteSpell packets and SaveSpells.
  `Spells:EnableSpellGlobals` / `EnableSpellBuckets` checks are not ported (both default off). `#castspell`, `#memspell`, `#unmemspell`, `#scribespell` and `#unscribespell` were
  ported after this round (see "Zone spell book, live-test fixes" and "zone GM commands").
- **`#level` exp bar**: no change. Upstream SetLevel(command) sets `exp` to the level's base and sends `LevelUpdate.exp = 0`, no
  OP_ExpUpdate, so a bar at 0 is upstream's behaviour (the real value only shows after the next exp change/relog). The "Welcome to
  level N!" message, AutoGrantAAPoints and the final Client::Save of SetLevel, missing in this round, are done now (see "Zone spell book, live-test fixes").
- **Unhandled client opcodes** (`client_packet.rs`): each unhandled opcode is logged once by name at Info (upstream's
  PacketClientServer category is off by default, and upstream itself logs nothing here, it only raises EVENT_UNHANDLED_OPCODE);
  a count per opcode is logged at shutdown.
  EVENT_UNHANDLED_OPCODE is raised too, for a connecting and a connected client, when `player.lua`, `global_player.lua`
  or an encounter has the event (`PlayerHasQuestSub`, asked per packet): `e.packet` is a copy of the packet and
  `e.connecting` says which of the two states it came in.
- **Lua `Packet`, `Opcode`, `Client:QueuePacket`** (`crates/eq-quest-lua/src/packet_api.rs`, zone/lua_packet.cpp): the 26
  names of `Packet` (the three constructors, the reads and the writes with and without an offset, the opcode and write
  position calls, `null`/`valid`), the 546 `Opcode` constants (the numbers of the emu opcode list) and
  `Client:QueuePacket(packet, ack_req, client_connection_status, filter)` (Client::QueuePacket's filter and state rules;
  `ack_req` has no effect: every packet of this port is sent reliably). A packet with an opcode bypass
  (`Packet(op, size, true)`, `SetOpcode`) leaves with that number on the wire (`net::OP_WIRE`). Two differences from the C++:
  a write without an offset that does not fit the buffer is dropped (the C++ writes past the buffer), and a size over
  1 MiB is an error. `Character:AutoIdleFilterPackets` is not applied to these packets (nor to any other). Bot scenario:
  `group4_a_script_answers_a_packet_the_zone_has_no_handler_for`.
- **Lua**: the class tables `Entity Mob Client NPC Corpse Spell ItemInst Item EntityList Group Raid Doors Object Database` are globals
  and a missing method on an object falls back to them (Client -> Mob -> Entity), so `lua_modules/client_ext.lua` etc. load.
  New: `eq.set_proximity / clear_proximity / enable_proximity_say / disable_proximity_say` with EVENT_ENTER, EVENT_EXIT
  (EntityList::ProcessMove, 150 ms client timer as in Handle_OP_ClientUpdate) and EVENT_PROXIMITY_SAY (`quest_prox.rs`);
  `eq.set_anim`, `NPC:SetRunning`, `eq.pause_timer / resume_timer / is_paused_timer` (EVENT_TIMER_PAUSE/RESUME not raised),
  `NPC:ModifyNPCStat` / `eq.modify_npc_stat` (this round recorded only the `modify_stat_<name>` entity variable; the stats are applied now, see "Zone spell book, live-test fixes"). Not ported: task proximities, `eq.set_proximity_range`. The areas are in W4g batch 2.
  The ranked list of what is still unbound is kept outside the repository.

### Zone spell book, live-test fixes (`crates/zone`: spell_book.rs, npc_stats.rs) - upstream 1d9cb5c, unit-tested
`OP_MemorizeSpell` from the client (`OPMemorizeSpell`): scribe the scroll on the cursor into a book slot (and delete it), memorize a book spell, forget a gem;
`Client::MemSpell/UnmemSpell/ScribeSpell` with their saves. `#memspell`, `#unmemspell`, `#castspell` (instant, or with the cast time as an item-slot cast).
`NPC::ModifyNPCStat` applies ac, str, agi, dex, int, resists, max_hp, runspeed, attack speed/delay, atk, accuracy, avoidance, min/max hit, attack count, level,
aggro/assist, special abilities, trackable, loottable, keeps_sold_items and heroic strikethrough to that NPC only (sta, wis, cha, regen, scale, charm_*, default_*,
spell list ids and max_mana are not applied). `#set level` and the quest `SetLevel` send "Welcome to level N!", the exp bar, AA auto grant, the level-up quest event, the who
update and the save (EVENT_LEVEL_DOWN, the guild level update and PVP/tribute updates are not ported). The bard song interrupt of the live run is not reproducible on current
main (eq-bot sings one real song per target type, plus Magical Monologue, under movement updates).

### Zone extended targets (`crates/zone`: xtargets.rs) - upstream 1d9cb5c, unit-tested
`OP_XTargetRequest` (empty, auto, a player by name, an NPC by name, the target's target, my pet, my pet's target), `OP_XTargetAutoAddHaters`,
`OP_XTargetOpen`, the slots (5 shown of 20), the zone-in response, and the auto haters: once a second per client the auto slots drop mobs that
stopped hating the client or its group, close the gaps and take new haters (`ProcessXTargetAutoHaters`; the slot changes go out as one bulk
`OP_XTargetResponse`). A mob's health (`OP_MobHealth`) goes to everyone who targets it or holds it in a slot (`queue_mob_health`, used by melee and spell
damage and healing); a mob that leaves the zone leaves every slot; a player slot follows the name when the player zones in (`RefreshClientXTargets`).
Reviewed against `Handle_OP_XTargetRequest`, `AddAutoXTarget`, `ProcessXTargetAutoHaters`: empty and auto requests send no packet, an unknown NPC name falls through into TargetsTarget (the C++ case has no break),
auto slots take haters in the order they first got hate (the hate list entry's creation order stands in for the hater manager's list). Not ported: the feign-death memory (`IsOnFeignMemory`) in the hater list.
Group types (`group_roles.rs`): GroupTank / GroupTankTarget / GroupAssist / GroupAssistTarget / Puller / PullerTarget / GroupMarkTarget1-3 slots follow the group's roles and
marks (`UpdateXTargetType`), `TargetsTarget` follows the target's target on every target change.
Raid assist, assist target and mark slots: see raids. Not ported: mercenary targets, a max other than 5, the auto hater
manager shared by a group or raid (here: the hate lists of the group's members are read each second, which shows the same slots), `#show xtargets`.

### Zone group roles and marks (`crates/zone`: group_roles.rs) - upstream 1d9cb5c, unit-tested
`Group::DelegateMainTank / DelegateMainAssist / DelegatePuller` and the `UnDelegate*` calls (`OP_GroupRoles`, `OP_DelegateAbility`; RoF2 gets `OP_GroupRoles` and, for the
assist, `OP_SetGroupTarget` with the assist's target), the NPC marker (`DelegateMarkNPC`, `OP_DelegateAbility` ability 1), `MarkNPC` (`OP_DoGroupLeadershipAbility`, `OP_MarkNPC` to
every member in the zone, the three marked NPCs), `ClearAllNPCMarks` (`OP_ClearNPCMarks`), `SendMarkedNPCsToMember` (a member joining or leaving), the role targets
(the tank, assist and puller carry their target to the group on every target change), and the roles and the marker persisted in `group_leaders` (`maintank`, `assist`,
`puller`, `marknpc`; a leader change updates the row instead of replacing it). A group with fewer than three members loses the marker and the marks; a member that
leaves loses the role it held; a mob that leaves the zone is unmarked and is nobody's target (`Group::UnMarkNPC`, called from `detach_entity`; `assert_scrubbed` checks it).
Kept C++ quirk: clearing the marks updates the GroupMarkTarget3 slots (the type is picked from the number just sent, 0). Not ported: the pre-SoD message variants (RoF2 only), `IsTargeted` counters. Upstream does not check the leadership AA ranks when a group
marks an NPC or delegates (the client does), so nothing is checked here either; the group mentor and `SendLeadershipAAUpdate` are in "Zone leadership AAs".

### Zone leadership AAs (`crates/zone`: leadership.rs, leadership_tests.rs) - upstream 1d9cb5c, unit-tested, DB-tested, eq-bot scenario

Ported: the 32 leadership AA indexes and `LeadershipAACosts`; `Handle_OP_PurchaseLeadershipAA` (group abilities cost group points, raid abilities raid points, the rank cap and
the "trained no further" / "not enough points" texts, `OP_UpdateLeadershipAA` back, `SaveCharacterLeadershipAbilities` writing a row per owned rank; the ranks are loaded with the
character as before); leadership exp (`CalculateLeadershipExp`: with `OP_LeadershipExpToggle` on, a group leader of 3+, a raid leader of 18+ (raid exp only) or a raid group leader of 3+ gives
20% of a DarkBlue/White/Yellow/Red kill up and earns `1000 / Character:KillsPerGroupLeadershipAA` group exp or `2000 / KillsPerRaidLeadershipAA` raid exp, the banked point caps by level,
`SetLeadershipEXP`/`AddLeadershipEXP`, `OP_LeadershipExpUpdate`, the messages, and `#set aa_exp group|raid`); the group mentor (`OP_GroupMentor` for groups and raid groups, `group_leaders` /
`raid_leaders` `mentoree` and `mentor_percent`, the share of the leader's leadership exp that goes to the mentoree); the leader's ranks sent to the group (`Group::UpdateGroupAAs`,
`SendLeadershipAAUpdate` as `OP_GroupUpdate` action 10, the ranks in `OP_GroupUpdate`, stored in `group_leaders.leadershipaa` the way `UpdateLeadershipAA` writes them with `'0'` added,
read back at zone-in) and to the raid (`raidSetLeaderAbilities`, the raid ranks in the make-leader packet, the group ranks in the raid group update, `raid_leaders.leadershipaa` raw); the
effects: group and raid health, mana, health regeneration and offense (ATK) enhancement (`GroupLeadershipAA*`; groups of 3+, raids of 18+, they add in a raid), Inspect Buffs
(`OP_DoGroupLeadershipAbility` 6 sends `OP_InspectBuffs`, rank 2 adds the time left), NPC Health (the group's assist target and marked NPCs show their health to members that do not target
them), Health of Target's Target (`OP_MobHealth` also goes to a client whose target's target is the mob), the mark NPC and delegate abilities (no server check, like upstream).
Fixed vs C++: a group or raid leader in another zone no longer wipes the stored ranks (upstream's `UpdateGroupAAs` zeroes them and saves the zeros). Differences: the ranks reach members at
the changes that matter (a purchase, a join or leave, a leader change, a zone-in, a raid command) by comparing what each member was last told, not at upstream's every call site;
`Group::UpdateGroupAAs` only saves when the ranks changed; the group's bonuses are recalculated at those changes (upstream's `CalcMaxHP` runs on its own timer).
Find Path to PC is `OP_FindPersonRequest` (ported, see "Zone auras, find path and pet rename"). Not ported: Spell Awareness (no server behavior upstream), the NPC buff window on targeting (`SendBuffsToClient`,
`QueueClientsByTarget` buff sends, so the Inspect Buffs target-window part of the rank does nothing; only the ability's `OP_InspectBuffs` is sent), `Client::ResetLeadershipAA` (`#reset
leadership`), bot and mercenary bonuses, the mentoree pointer being cleared when it leaves (the name is looked up at use). Kept C++ quirks: a leader's exp is `exp -= mentor_exp` in floats
truncated, the mentoree's points are not checked against its own banked cap after a rollover.

### Zone raids (`crates/zone`: raids.rs) - upstream 1d9cb5c, unit-tested, eq-bot multi-bot scenario, live-tested 2026-12-03 (form, raid chat, disband)
`OP_RaidInvite` (`Handle_OP_RaidCommand`): invite (an ungrouped player or a group leader), accept (a new raid with the inviter and their group, or the
existing raid; a group joins as one raid group and the group is disbanded), disband/remove (leader and group-leader hand-over, the last member ends
the raid), move between raid groups and the ungrouped bank, lock/unlock, loot type and looters, make leader, MOTD; `OP_RaidJoin`/`OP_RaidUpdate`
sends (create, add, remove, disband, leader, lock, MOTD, `OP_GroupUpdate` for the raid group); `/rs` and `/gsay` while in a raid (`ServerOP_RaidSay`/
`RaidGroupSay` through world, delivered by every zone); raid XP (`Raid::SplitExp`, the EnableRaid*EXPModifier rules); the corpse permission follows the
raid loot type (leader only / leader and group leaders / selected looters / the entire raid, `allowed_looters`); HP of every member to the others
(`OP_HPUpdate`); the raid's haters fill every member's extended targets. The raid is written through to `raid_members`/`raid_details`; a zone that
hears `ServerOP_RaidAdd/Remove/Disband/LockFlag/ChangeGroup/UpdateGroup/Leader/GroupLeader/DetailsChange/MOTD` reloads it from the database
(`Raid::LearnMembers`), and a client that zones in finds its raid there (`client_connect_raid`).
Corpse loot rights follow `NPC::Death`: the killer in slot 0, then a grouped killer's members in the zone by their place in the group, or a raided killer's members that the loot type names from slot 0 (which overwrites the killer's slot, as in the C++); before this the group members had no rights.
Main assists and markers (`raid_roles.rs`): `OP_RaidDelegateAbility` toggles a member as one of three main assisters or three markers (`raid_members.is_assister` / `is_marker` hold
the slot), `OP_DoGroupLeadershipAbility` 16 marks the target with 1-3 (leader or marker only; `OP_MarkRaidNPC` to the raid, `raid_details.marked_npc_N_*`), `OP_RaidClearNPCMarks`
(markers only, "is no longer marked" to the raid), the raid XTarget types RaidAssist1-3 / RaidAssist1-3Target / RaidMarkTarget1-3 (`UpdateRaidXTargets` on every raid member's
target change and on delegation, `OP_XTargetRequest` fills one slot), `OP_SetGroupTarget` with the assist's target and number, the delegates and the marks sent to a member that joins or zones in, and
a leaving member's roles and raid slots removed (`RemoveRaidDelegates`, `SendRemoveAllRaidXTargets`). A mob that leaves the zone is unmarked here at once (the C++ keeps the stale id until the
next update; the id could be reused). Tested in `raid_roles.rs` and the eq-bot multi-bot scenario (four bots, two groups in a raid: `/rs`, a main assist and its target in an XTarget slot, a raid mark,
the hater in the XTargets, the kill's XP split over the raid).
Not ported: raid notes (`OP_RaidUpdate` set-note), the raid-wide money split, bots, `ServerOP_RaidGroupAdd/
Remove` senders (the handlers exist), raid-wide spell targets (group spells in a raid, `CastGroupSpell`, heal/balance), raid "engaged" checks for
lockouts. The cross-zone messages are covered by reading the shared database; a two-zone eq-bot scenario is not part of the test suite.

### Zone loop: write-behind saves (`crates/zone/src/writer.rs`) - not a port, a performance change

The soak showed the zone loop waiting on MySQL (wall minus CPU): every handler awaited its saves inline. Now the saves nobody reads
back are queued on a `DbWriter` (4 background tasks; a character's jobs always go to the same one, so the database sees them in the
C++ order). Queued: inventory saves (`inv_save`; the saves of one OP_MoveItem are written as one transaction on commit), currency
(merchant, loot), the character row / currency / binds of `client_save` and `client_save_character_data`, `set_ingame`, the temp
merchant list, tradeskill writes (skills, recipe made counts, learned recipes, world containers). `flush(character_id)` waits for one
character's jobs and runs before the zone-in loads, before the zone change asks world to route the client, before the tradeskill reads
of `char_recipe_list`, before the shared-bank verify read, and `flush_all` at shutdown. The zone-in reads (account, entry row, inventory,
character data, buffs, factions, mail key, played time, shared platinum) run together with `tokio::join!`. Tests set the writer to sync
mode (`itest::server`), so a handler's rows are in the database when it returns. Differences from the C++: `inv_save` returns true once
queued (a failed write is only logged), and a crash can lose the last few ms of saves. Still inline (measured under 25 ms): the task
state save, buffs save, pet save, loot-table and recipe reads, `OP_ZoneEntry` reads that depend on each other.
Soak, 25 bots x 4 min, release build, zone 1: tick wall p95 23.5 -> 12.5 ms, max 272 -> 98 ms; udp reader queue max 2066 -> 1388 (cap 4096,
never reached); OP_ZoneEntry max 72 -> 42 ms, OP_TradeSkillCombine max 96 -> 9 ms; 0 disconnects, 0 findings, same outcome counters.

**Round 3 (fix/zone-loop3).** What the 50-bot profile showed and what changed. `process_clients` is timed in parts (`pc: client_process`,
`pc: client_destroy`, `pc: client_melee_tick`, `pc: pump_all`, `cp: timers and state`, `cp: packets`); the per-client work itself is small
(client_process p95 about 50 us); the stalls were awaits: (1) `flush` calls that waited for a character's own queued writes (under 50 bots
a write takes 50-900 ms, MySQL fsync bound): `on_disconnect` (58 waits, 12 s in 3 minutes, removed: OP_Logout already waits), the zone-change
hand-off (now sent to world from a background task once the save is written, event `zone_request`), the tradeskill reads of
`char_recipe_list` (an in-memory overlay of the queued made counts replaces the flush), the group queue at zone-in (kept, correctness), the
zone-in flush (only after a drop that saved without waiting, `saves_unflushed`); (2) `client_destroy` saving again after a logout (skipped,
`logout_saved`). `flush` now waits only for the jobs submitted before it; 16 shards. The logout reply is sent by an event that carries the
character id: an entity id reused while the saves were written is ignored (test). Slow waits (>= 100 ms) and slow queued jobs (>= 300 ms)
are logged with the flush site. Futures: the combat/death await chains are boxed; the combat, spell, merchant and loot fake-client flows
pass on a 1 MB stack in a debug build (tests `*_flow_fits_a_1mb_stack`). Not done: the clean 10-minute 25-bot and release 50-bot numbers (the
machine was shared); the last measured 50-bot x 3 min release run (50 bots, shared machine): tick wall p95 51 ms, max 1.3 s, 0 findings,
`zone_entry` waits 9 (max 920 ms) before the `saves_unflushed` change. The zone-in itself (about 15 database reads) still runs inline.

### Quest events: the entities a script reads, on demand (`crates/zone/src/quest.rs`, `quest_api.rs`; `eq-quest-lua` host.rs / api.rs) - not a port, a performance change

Every quest event used to be sent to the script thread with a copy of every NPC, client and corpse of the zone (about 30 allocations per
NPC, freed on the other thread), and while any quest timer was set the zone built that copy on every pass of its loop to ask whether a
timer was due. Now an event carries only the entities it names (the NPC, the initiator, the extra pointers; a player event its client;
a spell event its target; the timer pass none). The first time a script looks further (an entity list call, another mob's id) the script
thread asks the zone thread for the rest (`ThreadHost::fill` -> `Server::snap_all`), once per event; the zone does not change while it
waits for the event, so a script reads what it read before. An NPC type's script name is asked for directly. The script API reads an
entity through `QuestHost::mob` (an `Rc<MobInfo>`; the default wraps `mob_info`, so another host needs no change): a call such as
`e.self:GetName()` no longer copies the whole record. `MobInfo::npc_stats` has `&'static str` keys. The zone runs the timer pass only when
the engine's next timer is due (`QuestEngine::next_timer_ms`, the engine's own `next <= now` test on the same clock).
One behaviour change: an `event_spawn` script now sees the other mobs of the zone (it was sent the spawned NPC alone, a shortcut for the
burst of spawn events at zone boot; upstream scripts see the entity list there).
Measured (`cargo test --release -p rust-zone quest_bench -- --ignored --nocapture`, 400 NPCs and 24 clients, 4 cores, us per call, before
-> after): an event on a scripted NPC that reads `e.self` and `e.other` 989 -> 40; an event on an NPC without a script 1218 -> 35; a player
event without a script 1060 -> 36; the timer pass with one timer that is not due 1651 -> 0.1; an event whose script walks the NPC list
1977 -> 1113 (the whole zone is still copied once for it). Tests: `quest_snap_tests.rs` (a script reads a mob its event did not name and
the entity lists, from a say and from a spawn event; an NPC that already left the lists stays as sent; the timer pass waits for a due
timer and stops when the script stops it).

### Zone loop: small futures for the passes that usually do nothing (`crates/zone/src`: spells.rs, bard.rs, npc_spells.rs, spell_effects.rs, combat.rs) - not a port, a performance change

The zone loop boxes a future for each of its passes on every pass, and one per client for the melee tick; `Box::pin(fut)` copies the whole
future, and a future is as large as everything it can hold across an await, used or not. Three passes carried the full spell landing chain
and two formula `Mob`s (about 9 KB each) inline. The rare inner calls are boxed where they happen now (a cast that ends, a song pulse, a
buff tick's damage) and the `Mob`s that live across an await are boxed: `process_client_spells` 26552 -> 64 bytes, `process_bard_songs`
26208 -> 128, `process_npc_spells` 26208 -> 64, `process_spell_ticks` 18912 -> 336, `client_melee_tick` 9312 -> 80 (per client).
`npc_process_all` keeps its 9.3 KB (the NPC melee tick's `Mob`, made in place for an engaged NPC). No behaviour change.
Measured (`tick_bench_idle_zone`, release, 400 idle NPCs and 24 clients, median of 15 runs): 53.2 -> 46.5 us per pass.
`tick_bench_future_sizes` prints the sizes.

### Combat pass: the food and drink of a client, found without a walk over every bag slot (`crates/zone/src`: inventory_profile.rs, bonuses.rs) - not a port, a performance change

`ItemBonuses::calc` runs for every formula `Mob` made for a client (`client_mob`: several per swing against it, one per engaged NPC per
pass for the hate target). Its `CalcEdibleBonuses` part asked `InventoryProfile::get` for the 10 general slots and then for each of the
2,000 general bag slots until it had a food and a drink - all of them for a client that carries neither. `InventoryProfile::general_items`
yields the same items in the same order from the general slots and the contents of the bags in them; a test compares it with the slot
walk (bags, a plain item with stray contents, slots the expansion does not have, indexes past a bag's range). No behaviour change.
Profile before (callgrind, `tick_bench_fighting_zone`): 85% of the pass in `ItemBonuses::calc` and what it calls.
Measured (same benchmark, release, 400 NPCs, 24 clients without food, 96 NPCs fighting): 2.4 ms -> 0.61 ms per pass.
Tried and not kept: thin LTO with one codegen unit (idle pass 51 -> 36 us, fighting pass 2.5 -> 2.73 ms before this change).

### Combat pass: the formulas' `Mob` only where it is read (`crates/zone/src`: combat.rs, special_attacks.rs, spell_mods.rs, procs.rs) - not a port, a performance change

`client_mob` and `npc_mob` make the formulas' `Mob` (about 9 KB, with every skill cap looked up). Three places made one and mostly did
not read it. `start_enrage` (every pass of an NPC in melee reach) made the NPC's for its ENRAGE ability: it now leaves first when the NPC
is enraged, then reads the ability from the type's column as `npc_mob` does. `mitigation_buff`, `buff_effect_max` and `buff_effect_sum`
(several a swing) made the mob's for the value of a buff effect: they ask `has_buff_effect` first. The hate target of the aggro scan
(every engaged NPC, every pass) made the `Mob` of each client it hates for the health ratio (Aggro:CriticallyWoundedAggroMod): a scan now
makes it once per client. No behaviour change; `npcs_turn_to_the_client_that_is_nearly_dead` covers the aggro bonus, which had no test.
Measured (`tick_bench_fighting_zone`, release, five runs each): 0.62 ms -> 0.47 ms per pass.

### Combat pass: one special ability without the two tables (`crates/zone/src`: combat_data.rs, combat.rs, special_attacks.rs, npc.rs, ldon.rs, spell_effects.rs) - not a port, a performance change

`combat_data::abilities` parses an NPC type's `special_abilities` column into a table of 58 values and one of 58 x 9 parameters (2.3 KB,
zeroed and returned by value). The code that asks about one ability every pass of an engaged NPC (ENRAGE in `start_enrage`, TETHER and
LEASH in `npc_engaged_upkeep`, RAMPAGE when hate is added) and the two one-off checks now use `combat_data::ability(column, id)`, which
reads the column for that id alone; `npc_mob` parses into its `Mob` in place (`abilities_into`). One parser (`ability_entries`) behind
all three; a test compares them over repeated ids, ids out of range and fields that are not numbers. No behaviour change.
Measured (`tick_bench_fighting_zone`, release, 15 alternating runs): median 448 -> 428 us per pass.
The benchmark's streams are replaced every 8 passes now: nobody acknowledges its packets, and the growing backlog had the allocator
ask the kernel for memory three times a pass.

### Combat pass: the skill cap table has its own hasher (`crates/zone/src`: combat_data.rs, tradeskills.rs) - not a port, a performance change

`client_mob` and `npc_mob` ask `CombatData::caps` for every skill (78 lookups a `Mob`); the table has a row per class, level and skill
(about 125,000 on a stock database) and used the standard library's hasher, which is built to resist chosen keys. `CapTable` is the same
`HashMap` with `CapHasher`: the three key bytes side by side, one multiplication and a fold. A test checks that every key hashes apart
and that the bits the table indexes and tags with are spread like a random hash's. `tradeskills::max_skill` takes a table with any
hasher. No behaviour change.
The benchmark had an empty cap table (no database), where a lookup costs nothing; it fills one now.
Measured (`tick_bench_fighting_zone`, release, cap table filled, 9 alternating runs): median 676 -> 523 us per pass; the `npc_mob` of
the 96 NPCs' melee pass 143 -> 52 us.
The four combat pass changes together, the code before them against the code after on this benchmark (9 alternating runs): median
2.67 ms -> 0.45 ms per pass. What is left, by wall clock: the NPCs' melee pass about 180 us (its `npc_mob` 50, the swings 55), the
per-NPC AI events 65, the aggro scan 45, movement after the loop 70, the clients 25.

### Zone instances and dynamic zones (`crates/zone`: instances.rs, instance_zone.rs, dz_db.rs, dz.rs, quest_instances.rs; `eq-quest-lua`: instance_api.rs, expedition_api.rs) - upstream 1d9cb5c
Instances (`database_instances.cpp`): `instance_list`/`instance_list_player` create, unused id, assign (client, group, raid), verify alive and zone, ids and version
by character, time remaining, set duration, delete; zoning (`zoning.cpp`) now verifies membership and expiry instead of refusing every instance; the instance zone has
its expiry timer (at least 150 s at boot), at the end its player corpses go to the non-instanced zone, everybody goes to the dynamic zone's safe return or the bind
point (`MovePC` with `GateToBindPoint`), `DeleteInstance` runs and the zone sleeps after 20 s; 1/5/15 minute warnings; the zone-in "will expire in" notice;
`ServerOP_InstanceUpdateTime`. World already booted instance zones and purged expired ones. Lua: `eq.create_instance`, `destroy_instance`, `update_instance_timer`
(also tells the zone), `get_instance_id`/`_by_char_id`, `get_instance_timer`/`_by_id`, `get_instance_version_by_id`, `get_instance_zone_id_by_id`, `assign_to_instance`
(`_by_char_id`, group, raid), `remove_from_instance` (`_by_char_id`), `remove_all_from_instance`, `check_instance_by_char_id`, `Client:MovePCInstance`; the
database calls block the quest thread on its own runtime and pool (the zone's runtime waits for the event).
Dynamic zones and expeditions (`dynamic_zone*.cpp`, `expedition_request.cpp`, `lua_expedition.cpp`): the rows, members, lockouts (expedition and per character),
the request (solo, group or raid: members, existing expeditions, replay timers and event lockouts, player counts, GM bypass), creation with its instance, the zone's
cache, the client windows (`OP_DzExpeditionInfo`, member list and leader, compass, lockout timers, invites), `/dzadd` `/dzremove` `/dzquit` `/dzmakeleader`
`/dzswap` `/dzplayerlist` `/dztimers` and the invite response, lock, replay-on-join, compass, safe return, zone-in point, duration, lockouts, expiry
(members removed, everybody sent to the safe return). Lua: `eq.create_expedition`, `Client:CreateExpedition`/`GetExpedition`/`MovePCDynamicZone`,
`eq.get_expedition` (`_by_char_id`, `_by_dz_id`, `_by_zone_instance`) and the Expedition object (getters, `AddLockout`, `AddReplayLockout`, `SetLocked`, `SetCompass`,
`SetSafeReturn`, `SetZoneInLocation`, `RemoveAllMembers`, `SetSecondsRemaining`, `SetReplayLockoutOnMemberJoin`). Sync between zones: every change is written to the
database and announced with the fitting `ServerOP_Dz*` code (a fixed header: dz id, sender zone and instance); the receiving zones reload that dynamic zone.
Entity ids: none are held (members are character ids), so nothing is added to the removal path or `assert_scrubbed`.
Not ported: world's own cache of dynamic zones (member statuses by zone, expiry warnings and the leader-change check of an expedition run by world, the
`ServerOP_DzCreated`/`GetMemberStatuses` family), other dynamic zone types (tutorials, tasks, quests; missions are the shared tasks' dynamic zones, see "Zone and world shared tasks"),
`Expedition:AddLockoutDuration`/`UpdateLockoutDuration`/`RemoveLockout`, loot events, the offline-member kick timers,
`SendWorldMakeLeaderRequest` (the zone that gets the command changes the leader), `SendWorldPendingInvite`. The eq-bot full flow runs the whole thing: two grouped
bots, a player script creates the expedition, both zone into the instance on a second zone process, a lockout is set, the instance expires and both leave.

### Zone economy and items misc (`crates/zone`: titles.rs, items_small.rs, alt_currency.rs, augments.rs) - upstream 1d9cb5c, unit-tested (gap audit WP-8)
`OP_RequestTitles`, `OP_SetTitle`, `OP_Surname` (name rules, level 20, 7 day timer, `OP_GMLastName`) and `OP_Split` (group and raid; the splitter pays first and every coin goes somewhere: remainders stay with the splitter or move down a denomination); `OP_TradeBusy`, `OP_TradeRequestAck`, `OP_OpenContainer`, `OP_ItemPreviewRequest`, `OP_KeyRing`, duels (`OP_RequestDuel`, `OP_DuelAccept`, `OP_DuelDecline`), `OP_MoveMultipleItems` (the whole move is checked first; a bad move puts back what it took, so no item is lost or doubled); the alt currency set (`OP_AltCurrency` populate and balances, `OP_AltCurrencyMerchantRequest`/`Purchase`/`Sell`/`SellSelection`/`Reclaim`; list price on purchase, sell back price on sale, reclaim moves value without making or losing any); `OP_AugmentInfo`, `OP_AugmentItem` (insert, swap, safe remove with the right or a perfected distiller, destroy; done on a copy of the item that replaces the original only when every check passed; a stack of augments puts in one piece), `OP_CrystalCreate`/`OP_CrystalReclaim` (never more than the count or one stack).
Not ported: the merchant buy/sell player event logs, the wear change after augmenting a worn item (ornamentation), trader/buyer mode ending on reclaim, the titles table is read per request (no reload hook),  an invalid `OP_MoveMultipleItems` is dropped (C++ link-deads the client).

### Traps (`crates/zone`: traps.rs) - upstream 1d9cb5c zone/trap.cpp, unit-tested
`ZoneDatabase::LoadTraps` (the zone's `traps` rows for the instance version and content filter; a trap whose `group` already has a member spawned is skipped), the hidden trigger NPC (`a_trap`, a copy of npc type 500, race 127, the trap's level), `Trap::Process` (a 1 s area check unless the 5 s reset timer runs; the first client in the xy radius and z reach, not a GM and not already tripped by this trap, passing `chance`; a client leaving clears its `trapid`; "No name" clients skipped), `Trap::Trigger` with its five effects (debuff: the hidden trigger casts spell `effectvalue` at the client; alarm: `SendAlarm` puts idle non-pet NPCs within `effectvalue`, or for `effectvalue2` set the ones whose reverse faction con is Threateningly or Scowls, on the hate list; mystic and bandit spawn: `effectvalue2` NPCs of type `effectvalue` at a random offset, with loot, hating the client; damage: `Int(effectvalue, effectvalue2)` hp and an `OP_Damage` type 253 from the hidden trigger), the `message` override, `triggered_number`, `despawn_when_triggered`, `UpdateTrap` and `SetTrapData` (respawn after `respawn_time` plus variance, a group member picked by `ORDER BY RAND()`), Sense Traps and Disarm Traps (the skill rolls, "You are too far away", a failed disarm sets the trap off 25% of the time).
Fixed vs C++: a damage trap that takes a client to 0 hp or below kills it as any damage does (upstream only lowers its hp).
Not ported: `CheckGlobalLootTables` for spawned NPCs, `UpdateAllTraps` on a repop (`ServerOP_RepopZone`, `Zone::Repop`), `GetTrapInfo` (`#list traps`), the trap spawn entity ids (traps are a zone list, not entities). Not unit-tested: the debuff cast and the mystic/bandit spawn (they need npc type and spell rows).

### LDoN and adventures (`crates/zone`: ldon.rs, adventure.rs; `crates/world`: adventure.rs) - upstream 1d9cb5c, unit-tested (gap audit WP-10)
Zone: the treasure chests (the trap rolled from `npc_types.trap_template` through `ldon_trap_entries`/`ldon_trap_templates`, `OP_LDoNOpen`, `OP_LDoNPickLock`, `OP_LDoNSenseTraps`, `OP_LDoNDisarmTraps`, a chest that is hit or opened, the chest's opening animation and experience), the LDoN points (`UpdateLDoNPoints` with the even split and its carry-over, `SetLDoNPoints`, `OP_AdventurePointsUpdate`), the win/loss counters and stats rows (`UpdateLDoNWinLoss`), `ServerOP_CZLDoNUpdate` (character, group, raid, guild, expedition, name; the expedition id is the dynamic zone's id) and `ServerOP_WWLDoNUpdate`; the adventure client ops (`OP_AdventureInfoRequest`, `OP_AdventureRequest`, `OP_LDoNButton`, `OP_LeaveAdventure`, `OP_AdventureStatsRequest`, `OP_AdventureLeaderboardRequest`), the adventure merchants (`OP_AdventureMerchantRequest/Purchase/Sell` for LDoN points, Discord PVP points and the two crystal merchants), the zone's reply to every `ServerOP_Adventure*` (offer, deny, data, clear, door reply and error, leave reply and deny, count, finish, leaderboard, zone data), the adventure door (`ItemIDToEnablePorts` taken from the key ring or, when held, added to it; one pending click), the zone-in data request, kill counts (kill, assassinate and its boss), loot counts (collect) and `DoAdventureActions` (a collect adventure's items spread over the NPCs, the assassination boss spawn).
World: the `AdventureManager` and `Adventure` (templates and entries, the request check by theme, risk, type, group levels and the adventures the group has finished, create with an instance, the door click that starts the clock, the zone-in, primary and secondary end times, kill counts, win / second place / loss with the points and the `adventure_stats` rows, leave, the data and finish events kept for a player who is offline, zone data, the 12 leaderboards, corpses of a dead adventure to the graveyard, the 500 ms process loop).
Differences: the leaderboards are sorted per request from the rows loaded every 180 s; the win percentage comparator upstream overwrites its first operand (the order depends on the list order), here it compares both percentages. `AdventureManager::Save` is disabled upstream and is not ported (adventures live in memory). A player who is online is known to the manager by the id world's list holds, without asking the database. Fixed against upstream, which charges nothing or the wrong price: a purchase that cannot be afforded stops after the message (upstream carries on and gives the item, and for the crystal merchants underflows the count), and a "yes" to an adventure nobody offered is not sent to world.
Rescue adventures: `Client::CheckLDoNHail` (after EVENT_SAY, the targeted NPC within `Range:Say` that is not fighting; the zone's rescue NPC type answers with the refusal while `EntityList::CheckNPCsClose` finds others within `DistanceForRescueAccept`, else it becomes the client's pet and the client's old pet is let go: a follow pet or a charmed one is released, any other depops) and the completion in `NPC::Process` (on the 6 s tic, an owned rescue NPC within `DistanceForRescueComplete` of the adventure's destination counts, says its thanks and depops, which finishes the adventure through `DoAdventureCountIncrease`); `EVENT_LDON_POINTS_GAIN` / `EVENT_LDON_POINTS_LOSS` (ids 129 and 130; `theme_id`, `points` of the absolute change, fired by `UpdateLDoNPoints` before the points packet). Kept difference: the rescued NPC is a plain pet of type Normal (upstream leaves its pet type as it was), and a charmed pet of the hailer is released without fading the charm buff (client charm is not ported). Not ported: the group and raid split of a chest's experience (the opener gets it), the Discord merchant's PVP stat window update (the quest API calls for LDoN points, win and loss are bound: see "Lua quest API, second slice"). Not tested against a database: the instance rows an adventure creates (the world tests have no database; the create path is tested up to the refusal).

### Client opcodes of the second audit's first packages (`crates/zone`: env_emote.rs, ops_b.rs, lfg.rs) - upstream 1d9cb5c, unit-tested
`OP_EnvDamage` (lava, drowning, falling, trap: the 31-byte size, a type the client really sends, a wrapped damage becomes 31337, no falling damage in water, the GM and invulnerability protections with their one-point acknowledgement, no damage in the tutorial and loading zones, `Character:EnvironmentDamageMulipliter`, the `event_environmental_damage` quest event, death at 0 HP; beyond upstream one report of a kind per 250 ms); `OP_Emote` (name plus the text cut at 512, to the clients within `Range:Emote`); `OP_InspectRequest` (the answer is built from the inspected player's equipment and `character_inspect_messages`, never from the packet; the inspected player is told), `OP_InspectMessageUpdate` (saved, cut at 255), `OP_InspectAnswer` (pre-SoF clients: the sender's own equipment to the client named); `OP_ItemLinkClick` (the item with its augments, unknown augments left out; the `saylink` table's phrase said for `SAYLINK_ITEM_ID`); `OP_PopupResponse` (a dialogue window button says the response the zone stored for that player, the `event_popup_response` events for the player and the target NPC); `OP_LDoNInspect` (`event_inspect` for a treasure chest); `OP_LFGCommand` (flag, filter and comment into the who list, the others told by `OP_LFGAppearance`), `OP_LFGGetMatchesRequest`, `OP_LFPCommand` (the group leader's list to world, or the player alone), `OP_LFPGetMatchesRequest`, the replies of world (`ServerOP_LFGMatches`, `ServerOP_LFPMatches`) as the windows' lists, `OP_LFGuild` (its four requests through `ServerOP_QueryServGeneric` to queryserv and the answers back); quest events `environmental_damage`, `popup_response` and `inspect` added to eq-quest-lua.
Not ported: the character environment damage modifiers (`GetEnvironmentDamageModifier`, Lua only: no getter or setter is bound; the emote's social filter is ported, WP-LE), the stats window of the engine's popup ids (fall damage reduction, SE 228, and `MemorizeSpellFromItem` are ported since), the zone event of a popup, the ornament augment's icon in the inspect window, the chest name an inspect event prints upstream, the LFGuild status at zone-in, the LFG appearance of a client that logs in already looking.
Fixed against upstream: the LFGuild comment length check could never fire (a comment with no end is refused); counts in a queryserv answer are bounded by the packet.



Review fixes and known limits (Codex, two rounds): LDoN point counters are loaded normalized (no negative, unsigned import clamped), every update is widened and saturating, `i32::MIN` is refused, and an unthemed loss takes an even share of each theme, then what is left from the first themes that still hold points, and the rest from the unthemed balance (upstream `UpdateLDoNPoints` recurses with the leftover and never ends when no theme holds points). Sell-back checks the whole price fits the currency (balance clamped at zero) before the item is removed. A finish result is queued when the zone is unknown, its connection is gone or its writer is closed (`conn_send` reports the enqueue). Known limits, as upstream: the item removal and the currency/points save are two writes (a crash between them loses the item; upstream deletes then saves the same way), the world's pending-finish list is in memory (a world restart loses it; upstream's `AdventureManager` is also in memory and rebuilt only from the adventure tables) and the zone does not acknowledge that it applied a result (an event leaves the queue when it was enqueued to the zone's writer).

### Barter / buyer mode (`crates/zone`: barter.rs; world routing already in `zones.rs`) - upstream 1d9cb5c, unit-tested
`OP_Barter` for the RoF2 client (the cereal windows and the translation are eq-rof2): buyer mode on and off (only in a barter stall: the stall door arcs and `DoorType::BuyerStall`; never together with trader mode), the buy lines (`OP_Barter` start, update, remove; kept in the `Client` and mirrored to `buyer`, `buyer_buy_lines`, `buyer_trade_items`), the item search for a new line, the seller's search (`SendBuyerResults` from the tables, any zone or local), the buyer inspect with its greeting and "seller browsing" notice, the welcome message, the bulk buyer list and the world window messages (`ServerOP_BuyerMessaging` add and remove), buyer mode ending on camp, zone, moving coin and moving a compensation item.
Sales: the price, the item, the quantity left and the compensation items come from the buyer's own line, never from what the seller's client sends (upstream pays the price in the seller's packet); the quantity must be 1 up to what the line wants; the buyer cannot be the seller; the seller's search must be newer than the buyer's last change; both sides' conditions are checked first (the buyer's coin, lore, compensation items held, the seller's items not augmented or attuned and tradeable); then the items come out of both, the room for what comes in is checked on both for all the items together, a bag with anything in it is neither sold nor offered, the items go in, and only then the coin moves; a failure after the items came out puts them back where they were. A sale with the seller in another zone (`BarterOutsideBazaar`) puts the seller's items in escrow and asks the buyer's zone, which prices the sale from its own line, refuses it when the lines changed after the seller's search (the search time rides in the packet) and commits it once: what it decides about a transaction is kept for an hour, so a repeated request gets the same answer and a late one (after the zone was asked about it) is refused. A transaction is the seller's zone, instance, the zone's boot nonce and a counter, and the answer is checked against the escrow's seller, item, quantity and entity before it is acted on; world sends the answers to the zone and instance that asked, not to where the seller is by now. An escrow that is not answered is not given back on the clock: the seller's zone asks every 20 s and acts on the answer (committed: paid; refused or cancelled: returned); only after 10 minutes of silence (the buyer's zone gone) it goes back by parcel. The seller is paid up to what the purse holds and the rest is owed by parcel. A seller who has left is owed by parcel. Known limit: the escrow and the buyer zone's decisions are in memory, so a zone that stops between the commit and the answer can lose the sale's item or coin. Buy lines are validated whole: coin for all of them, at most 40 lines, quantity and price under the transaction limit, only tradeable items, names and icons from the item table, no item bought twice or bought and offered, at most ten compensation items each held and not augmented, lore.
Not ported: `PlayerEvent::BARTER_TRANSACTION`, a seller sale from another zone of a line with compensation items (refused: visit the buyer), pre-RoF clients. Not tested against a database: the seller search and the `buyer*` table writes (the zone tests have no database; the packets the search builds are checked against the RoF2 reader and encoder).
Tests: 35 in barter.rs and one in world (the answers' route) (line validation with every hostile shape, sales at the buyer's price with a lying seller, hostile sales, stale data / empty purse / attuned ore, no room, compensation items, the stall arc and buyer mode, a sale across two zones with escrow, refusals and the timeout, the seller who left, every packet through the RoF2 encoder).

Cross-zone sales (second review): one decision record per transaction in `data_buckets` (`barter:<zone>:<instance>:<nonce>:<txn>`, insert-if-absent on its unique key): the buyer zone commits only after claiming `commit:<price>`, the seller zone gives the items back only after claiming `cancelled` (so a buyer who moved zones, a restarted zone or a lost answer cannot turn a committed sale into a refund, and a late request after the cancel is refused); the seller zone reads the record itself after the first wait instead of waiting for an answer. The record is the only authority when the database is reachable; with no database the in-memory outcomes and the timed parcel give-up remain. Rollback restores every slot a failed sale wrote from a snapshot (not by item id); an escrow refund goes into its own slot only if empty, else onto a stack or a free slot, else by parcel; the seller is paid in every denomination (overflow carries into the smaller ones), what no denomination takes is parcelled and a parcel that cannot be written stays owed in memory and is retried. The freshness check is `>=` (a same-second edit is out of date). Limits: the escrow itself (the seller's items while waiting) is memory only, so a seller-zone crash during the wait loses it from memory (the database still has the pre-sale inventory unless saved); the owed list is memory only.

Cross-zone sales, known limits (second Codex round; upstream has none of this machinery: `BarterOutsideBazaar`/`SellToBuyer` run in one zone process and the seller-side escrow is new in this port). The decision record has three states: the buyer zone claims `pending:<price>` (insert-if-absent; from then on the seller zone can neither cancel nor settle), moves the items and coin, saves, and then writes `commit:<price>`; a failure writes `failed:<reason>`; the seller zone claims `cancelled` only when nothing was claimed. With the store out of reach nothing is committed and nothing is given back on a clock (fail closed). What remains, and would need a cross-process transaction or a durable queue: (1) a buyer-zone crash between the `pending` claim and the `commit` write leaves the record pending for ever: the items and coin are already saved on the buyer, the seller's escrow stays held in the seller zone's memory until an operator resolves the `barter:...` row in `data_buckets` (set it to `commit:<price>` or `failed:1`); (2) the buyer's item/coin writes and the record are separate writes (no transaction spans the character tables and `data_buckets`); (3) the seller-side escrow, the owed-parcel list and the local sale's two inventories are memory only, and an inventory rollback is in memory with the saves following (no shared persistence boundary): a zone crash during a sale can lose the escrowed items from memory while the database still holds the pre-sale inventory; (4) a refund whose original slot is empty or whose bag is gone goes into a free slot or a parcel as the item id and quantity only (augments and charges of an instance that cannot be placed are not carried by a parcel); (5) the freshness check compares the seller's search with the buyer's last change by second and then by the millisecond inside that second (the milliseconds ride in the unused cost field of the request), so a search a moment after a line was listed is fresh and an edit at or after the search is stale; the database keeps whole seconds, so the seller zone's own pre-check only refuses a later second and the buyer zone decides the rest; a per-line revision with the quoted price needs a protocol field the RoF2 client does not carry; (6) delivery never writes the cursor (a barter delivery that finds no general or bag slot is refused instead), so the cursor queue is never part of a rollback.

### Zone bazaar trader mode (`trader.rs`)

Upstream: `zone/trading.cpp` (`TraderStartTrader`, `TraderEndTrader`, `TraderPriceUpdate`, `TraderShowItems`,
`BulkSendTraderInventory`, `BuyTraderItem`, `FindAndNukeTraderItem`, `NukeTraderItem`, `SendTraderItem`,
`UpdateTraderCustomer*`), `client_packet.cpp` `Handle_OP_Trader`, `Handle_OP_TraderShop`, `Handle_OP_TraderBuy`,
`worldserver.cpp` `ServerOP_TraderMessaging`, `inventory.cpp` the trader check of `SwapItem`. RoF2 only.
- Begin trader (`OP_Trader` BeginTraderMode): the items of the Trader's Satchels (bag type 51) with the prices the client
  sent are checked (no-drop refused, an item without a price refused: trader mode ends with the C++ messages), the
  `trader` rows are replaced, the client gets `TraderAck2`, "Trader Mode ON", `OP_Trader` TraderOn and the world
  gets `ServerOP_TraderMessaging`, which every zone relays to its clients' bazaar windows (`AddTraderToBazaarWindow`,
  the 600 trader limit; in the bazaar zone `OP_BecomeTrader` shows the stall).
- End trader (`OP_Trader` TraderOff, leaving, being moved by a GM command, moving a satchel, selling out): rows deleted,
  the customer gets `OP_ShopEnd`, world and client are told.
- Price update / item move: all copies of the item get the price (stacks together, other items by charges), a price of 0
  takes the item off sale, an item back in the satchels can be put up again, a raise under a browsing customer ends
  trader mode, the customer's window is updated (item packets, withdrawn/changed messages).
- Customer: `OP_TraderShop` ClickTrader (one customer at a time, `TRADER_BUSY`), the items as merchant item packets,
  EndTransaction; `OP_TraderBuy` by vendor: price x quantity (single transaction limit 2,000,000,000 copper, zero price
  refused), coin from the customer to the trader, the item (or the bought part of a stack) to the customer's
  inventory (stacking first) and saved, taken from the trader's satchel and the `trader` table, the customer's window
  updated, the trader told what sold; the trader ends trader mode when nothing is left. `Bazaar:AuditTrail` writes
  `trader_audit`. `ReturnTraderReq` sends item id 0 to RoF+ clients as the C++ does (its local `item_id` is never set).
- Kept: `TakeMoneyFromPP` for the customer does not update the client (default `update_client=false`).
- A purchase by parcel (`BuyTraderItemOutsideBazaar`, `ServerOP_BazaarPurchase`) is ported with the parcels below;
  direct-to-inventory answers as upstream.
- Not ported: player event logs (`TRADER_PURCHASE`, `TRADER_SELL`, possible hack),
  pre-RoF2 clients. (`Bazaar:UseAlternateBazaarSearch` shards: ported, see "Rules the user's server sets" below.)
- Tests: `trader.rs` (scrub), `itest_trader.rs` (two fake clients: begin, world relay, browse, price change under a
  customer, partial stack and whole item purchases with coin, inventory and table checks, sell-out ends trader mode;
  a refused raise ends it). Live-tested: not yet.

### Zone bazaar search (`bazaar.rs`)

Upstream: `common/bazaar.cpp` `Bazaar::GetSearchResults`, `zone/trading.cpp` `DoBazaarSearch`, `DoBazaarInspect`,
`SendBazaarWelcome`, `SendBulkBazaarTraders`, `SendBazaarDone`, `SendBazaarDeliveryCosts`, `client_packet.cpp`
`Handle_OP_BazaarSearch`, `Handle_OP_BazaarInspect`. RoF2 only.
- `OP_TraderShop` BazaarSearch (decoded to `OP_BazaarSearch`): the criteria (scope: this zone instance or any trader or one
  trader, cost in platinum, slot, item type, race, class, stat, augment type, level range, name) become the `trader` and
  `items` queries (`Repo<Trader>::get_bazaar_trader_details`, `Repo<Items>::get_items_for_bazaar_search`, name escaped); the
  results (at most `max_results`, `item_id` left 0 as upstream never sets it) are the cereal archive the RoF2 encoder turns
  into the list (`eq_rof2::cereal::bazaar_results_write`), then `BazaarSearchDone` and the delivery costs
  (`Bazaar:VoucherDeliveryCost`, `Bazaar:ParcelDeliveryCostMod`); no result is just the done packet.
- Welcome (counts of traders and items), the first open (`OP_TraderBulkSend`: the traders of this instance, up to 600; the
  client's trader count is set), inspect (the item of a `trader` row with its augments as a link) and the old
  `OP_BazaarInspect` (an item by id).
- `Bazaar:UseAlternateBazaarSearch` (the shard trader ids): ported, see "Rules the user's server sets" below.
- Tests: `itest_trader.rs` (a fake customer searches all, by name, by minimum price, with no match, and asks for the welcome,
  the trader list and an inspect link; the list is read back by the RoF2 encoder), `eq_rof2::cereal` round trip.
  Live-tested: not yet.

### Gap audit C (zone/ops-c) - upstream 1d9cb5c, unit-tested
`gap_audit_20261201c.md` (uat/results) ranks what is left (opcodes 305/331, 107 of 157 GM command files, the Lua API weighted by the quest scripts). Ported: Lua `Client:Admin`, `GetFeigned`, `Mob:SetRace`, `SetTexture`, `GetHateListCount`, `NPC:AssignWaypoints`, `StopWandering` (new `MobOp::SetRace`/`SetTexture`, `MobInfo.admin`/`feigned`); client opcodes `OP_GroupMakeLeader` (/makeleader: the group window's make-leader), `OP_ItemName`, `OP_LeadershipExpToggle` (`misc_ops.rs`); `ServerOP_HotReloadQuests` (the named zone, or every zone with `HotReload:QuestsAutoReloadGlobalScripts`, reloads its quest scripts now instead of at the next loop; upstream's offer of a `#reload quest` link to the GMs for "all" without the rule is not sent); GM commands `#fish`, `#forage`, `#nukeitem`, `#camerashake`. Not ported when the audit ran: HideCorpse, RemoveTrap, UpdateAura, the other GM commands and the remaining Lua methods (all of the opcodes and GM commands are ported since; the Lua methods are counted by `docs/ledger/lua-api.tsv`). GroupMentor, PurchaseLeadershipAA (see "Zone leadership AAs") and ConsiderCorpse (below) have been ported since.

### /who in the zone (zone/who) - upstream 1d9cb5c, unit-tested
`EntityList::ZoneWho` (the RoF2 client sends /who with type 0 and the zone answers; /who all with type 3 still goes to world): `OP_WhoAllResponse` in the packed emu layout (header with the player count and the "There are %1 players" string ids 5029/5028/5036, per player the format id 5025, or 5024/5023 for anonymous and roleplay players, the name, the rank id (trader 12315, buyer 6056, GM 12312), the `<guild>`, link dead 12313, class, level, race), built for every client of the zone in entity order. Filters as upstream: race, class, level range, guild id (0xFFFFFFFC = traders, 0xFFFFFFFB = buyers), the name or guild name prefix (case blind); a GM who hides is left out for anyone of lower status; an anonymous player shows no class, level or race. The RoF2 encoder widens the answer for the client. Test: a hidden GM, an anonymous player, every filter, the empty answer and the encoder.

Gap audit C, second round: `OP_ConsiderCorpse` (an NPC corpse says how long it has to decay; a player corpse says its resurrection time, whether it already accepted one, and its decay time in days/hours/minutes: string ids 231, 491-495, 1227; `EVENT_CONSIDER_CORPSE` is not raised), GM commands `#appearance` (the type list and `SendAppearancePacket` on the target) and `#sendzonespawns`.

### Hostile-input fuzz (tests/fuzz)
`crates/zone/src/fuzz.rs` sends every client opcode to an in-process zone (two clients, one still connecting, an NPC; on even seeds also a merchant and a corpse with loot) as random bytes, as the recorded RoF2 client packets of `eq-rof2/tests/vectors` mutated or cut and run through the RoF2 decoder, as the decoded structs with fields set to extreme values (slots -1/0xFFFF, counts 0/u32::MAX, the ids of the other client, the NPC and the sender) and as structs of the usual sizes full of such values, in random order with death and camping between, and fails on a panic, on a hang (30 s watchdog) and, on the seeds without a merchant, when coin or an item id grows. `FUZZ_ITERS` (default 3000) and `FUZZ_SEEDS` (default 8) size it; 4 million packets over 40 seeds were clean after the fixes below. Found and fixed: the adventure leaderboard request overflowed (uint32 arithmetic, now wrapping like the C++); `OP_AltCurrency` populate and the buyer search results encoder allocated what a count in the packet claimed (100 GB) before checking the entries are there. `eq-rof2/tests/robust.rs` got the same extreme-value mutation for the decoders and the encoders. Not covered: handlers that need the database (it is absent in the fixture), cross-process messages from world, and the Lua quest engine.

Fuzz, second round (tests/fuzz-lua): `eq-quest-lua/src/tests/fuzz.rs` runs a script that calls every function bound to an NPC, a client, the entity list and the `eq` table (the names are read from the binding sources) with random arguments of every Lua type, nil, extreme numbers and huge strings, and fires every event with missing entities, extreme numbers and long strings; a panic (mlua turns one into a script error, so a panic hook records it) or a hang fails it (`LUA_FUZZ_SEEDS`, `LUA_FUZZ_ROUNDS`). `zone/src/fuzz_lua_zone.rs` runs the same script on the real engine thread inside a zone and lets the zone apply everything it asked for (`LUA_ZONE_SEEDS`; 12,000 event runs clean after the fixes): found and fixed a grid number of `i32::MIN` that could not be negated when an NPC was paused (twice: the script op and the movement loop) and a popup whose expiry overflowed the millisecond count. `zone/src/fuzz_multi.rs` has three clients act on each other at once (barter buy lines and sales at any price, quantity, slot and buyer, group and raid commands, item and coin moves between every kind of slot, a client disconnected in the middle) and checks after every packet that the coin and every item id over the clients that are there and those that left never change (3 million packets clean; run before player to player trades existed: barter, groups and raids were the interactions then, see `trade_pc_tests.rs` for the trade fuzz). The first run of it showed that the invariant itself had to count the cursor once (slot 33 is the front of the cursor queue); moving an item from or to slot -1 destroys it as in upstream and is left out of the generator.

### Zone review fixes (fix/review-1)
Fixed after the independent zone review, each with a test that sends the hostile input: `OP_RezzAnswer` answers only the server-side pending rez (spell, place and corpse from the offer, the rez-complete is built by the server and finds the corpse by database id); `OP_AcceptNewTask` only for an offered task, from that NPC, within 60 units, with the level, one-time and duplicate-quest checks; `OP_GuildCreate` follows `Guild:PlayerCreationAllowed/RequiredStatus/Level/Time/Limit` and the letters-only name rule; a ground spawn gives one item per respawn and `OP_ClickObject` needs the client within `Range:MaxDistanceToClickDoors`; `OP_GroupFollow` needs an open invite (and a leaderless invite is refused); guild invite/promote/remove only act downwards from the actor's rank (`may_set_rank`); a removed client's id leaves `Object::user` and the queued script actions; `OP_ClickDoor` scripts and teleport doors need the client in range and a handling script ends the click; coin and items of an open NPC trade return on disconnect, zone change and death; a panicking write-behind job is caught and logged (shard and `flush` survive); players cannot attack a player's pet; the corpse rows are written after the owner's queued character saves (`flush`); loot slot 0xFFFF and non-Merchant-class NPCs are refused.
Left open (low): a hand-in works from any distance (`trade.rs`, as upstream); a lore duplicate in the bank is not swapped for the ground spawn's item; guild delete still lets a GM-admin delete a guild they belong to and does not check the guild bank; the write-behind queue is unbounded and in memory only (a crash drops queued saves; cross-character changes are not ordered against each other); the tradeskill container a client names is not checked against the one it opened; a subcommand status row replaces its parent's check (as upstream); NPC AI slice 2 was not compared line by line.

**Round 2 (fix/zone-loop2).** Deviation from the C++ (synchronous saves), and why: a handler that awaits MySQL stalls every client
(each commit is an fsync, 30-60 ms under load). **Crash window:** a crash or kill of the zone process loses the jobs still queued
(normally a few ms of saves, more while MySQL is slow); a clean shutdown (`flush_all`), a camp/logout (the reply waits for the
character's jobs, signalled back to the loop by an event), a client drop, a zone change and the zone-in loads wait for the character's
jobs. Other characters' rows (guild info, `#summon` by name, `#show who`, guild member list) are read after `flush_all`. **Retry:** a
job that fails a query (db::ok counts them per job) runs again after 200, 400, 800, 1600 ms and is then logged at error level with the
character id and dropped; in the 10-minute soak two `SavePetInfo` deadlocks (error 1213) were retried and succeeded, none lost. The
saves are idempotent (replace, delete + insert). Now queued too: task state (`client_state_sql`), buffs (`take_save_rows`), the pet
rows, task deletes, group table writes (one queue, so they keep the C++ order), respawn times. Recipe/component reads are memoised for
the life of the zone (`content_raw_ok`; the C++ asks every time). Loot tables: already cached per zone on first use, as upstream.
The UDP reader no longer drops datagrams when its queue (16384) is full: it stops reading, so they wait in the socket buffer (the
kernel drops there, as for the C++ while it is busy; the EQ stream resends). The logout reply waits for the saves without blocking the
loop. Stack: the zone binary runs the loop on a 32 MB thread; the packet dispatcher and per-client/tick futures are boxed
(handle_packet 45 KB -> 1.7 KB, loop tick 37 KB -> 1.8 KB, debug); combat/spell phase futures (26-37 KB) are boxed at the phase call
but not split inside; the merchant and loot fake-client flows run on a 1 MB stack, the combat flow needs 2 MB (open).
Soak (release, quiet machine, zone 1): 25 bots x 10 min: tick wall p95 23.7 ms, max 2243 ms (one `OP_ClientReady` of 2.2 s),
reader queue max 2819, 1 finding (a combat step, npc not killed in 20 s), 0 disconnects. 50 bots x 5 min: p95 35.4 ms, max 1258 ms,
queue max 7490 (no drops), tick cpu max 422 ms, 0 findings, 0 disconnects. The single stalls of 1-2 s are not explained yet.

### shared crates
Ported from upstream EQEmu 1d9cb5c: `eq-stream` from `common/net/reliable_stream_connection.cpp`
(the former daybreak_connection; doc names are upstream's ReliableStream* ones), `eq-servertalk`
from `common/net/servertalk_*` and `common/servertalk.h` (framing unchanged upstream).
- `eq-stream`: `Opts::outgoing_data_rate` (KB/s, default 0 = the previous behaviour; world sets it
  from `Network:ClientDataRate`). XOR and compression encode passes (`Opts::encode_passes`, default none: loginserver,
  ucs and world unchanged; zone uses compression). Inflate is pinned to real zlib streams; deflate is
  miniz_oxide level 1, a valid zlib stream that differs from zlib's bytes, so the "compressed is
  smaller" choice can differ by a byte or two from the C++.
  Fixed vs C++ (security, every caller): protocol packets nested deeper than Combined > Packet or
  Fragment > AppCombined (3 levels, counted over every recursive path: Combined, AppCombined,
  reliable Packet headers and reassembled fragments) are dropped; the C++ ProcessDecodedPacket recurses without a
  limit, so a nested payload in one fragmented packet could overflow the stack before login.
  The datagrams themselves are queued by each program: world, zone and ucs bound that queue (4096
  datagrams, the rest dropped and counted); the loginserver's is not bounded yet.
- `eq-servertalk`: framing, handshake and hello only. No keepalives: the C++ world<->loginserver
  link and the C++ queryserv have none; ucs and eqlaunch handle ServerOP_KeepAlive in their own loops. The writer
  task returns its write error, so a caller can drop the peer as the C++ does. Each program keeps its own connection loop, config reader and database setup, because
  they differ.

### eq-formulas (`crates/eq-formulas`) - zone game formulas, oracle-tested, used by the zone through `Hooks::formulas`
Ported from upstream EQEmu 1d9cb5c. The `Formulas` trait exposes 117 default methods over
`AsRef<Mob>` and `AsRef<Rules>` inputs. `Vanilla` uses the stock snapshots. Composed formulas
dispatch through the trait so a caller's overrides reach nested calls. Randomized formulas take
an injected `EqRandom` with the upstream `Int`, `Real`, `Roll` and `Roll0` behavior.

**Ported (C++ names)**
- Combat: `Mob::compute_tohit`, `GetTotalToHit`, `compute_defense`, `GetTotalDefense`, `CheckHitChance`,
  `AvoidDamage` (riposte/block/parry/dodge/shield/2HB block), `GetACSoftcap`, `GetSoftcapReturns`,
  `GetClassRaceACBonus`, `ACSum`, `CalcRecommendedLevelBonus`, `GetBestMeleeSkill`, `offense`, `RollD20`,
  `MeleeMitigation`, `GetDamageTable`, `ApplyDamageTable`, `GetMobFixedOffenseSkill`, `GetMobFixedWeaponSkill`,
  `GetCriticalChanceBonus`, `GetCritDmgMod`, `GetCrippBlowChance`, `TryFinishingBlow`,
  `TryCriticalHit` (slay undead, crit, deadly strike, crippling blow), `Client::CheckDoubleAttack`,
  `Client::CheckTripleAttack`, `Mob::CheckDoubleAttack`, `Mob::CheckDualWield`, `Client::CheckDualWield`,
  `Mob::GetHaste`, `Client::CalcHaste`, `IsPlayerClass`, `GetPlayerClassBit`,
  `IsWarriorClass`, `CanThisClass{DoubleAttack,Parry,Dodge,Riposte,Block}`.
- Spells: `CalcSpellEffectValue`, `CalcSpellEffectValue_formula` (all formulas), `CalcBuffDuration_formula`,
  `CalcBuffDuration`, `GetResist`, `ResistSpell` (incl. partial resists), `ResistPhysical`, `CalcResistChanceBonus`,
  `CalcFearResistChance`, `TrySpellEffectResist`, `GetSpecializeSkillValue`, `GetExtraSpellAmt`, `GetActSpellCost`,
  `GetActSpellDuration`, `GetActSpellCasttime`, `GetActSpellRange`; spdat predicates `IsValidSpell`,
  `IsEffectInSpell`, `IsBlankSpellEffect`, `IsInstrumentModifierAppliedToSpellEffect`, `IsPartialResistableSpell`,
  `IsDispelSpell`, `IsFearSpell`, `IsResurrectionSicknessSpell`, `IsHarmTouchSpell`, `IsLifetapSpell`,
  `IsDamageSpell`, `IsHarmonySpell`, `IsDiscipline`, `IsPureNukeSpell`, `IsBardInstrumentSkill`.
- Experience: `Client::GetEXPForLevel`, `CalcEXP`, `GetExperienceForKill`, `CalculateExp`,
  `CalculateNormalizedAAExp`, `CalculateStandardAAExp`, `GetRequiredAAExperience` (= `AA:ExpPerPoint`),
  `GetConLevelModifierPercent`, `ScaleAAXPBasedOnCurrentAATotal`, `Mob::GetLevelCon`,
  `Group::SplitExp`, `Raid::SplitExp` (returned as the AddEXP calls they make).
- Faction: `CalculateFaction`, `IsOfEqualRace`, `IsOfIndiffRace`, `ZoneDatabase::GetFactionData` (the mods
  lookup), `Mob::GetSpecialFactionCon`, `Client::GetFactionLevel`,
  `Client::UpdatePersonalFaction`, `Client::GetModCharacterFactionLevel`.
- Stats: `Client::GetMaxStat`, `GetMaxResist`, `GetMaxSTR`..`GetMaxCHA`, `CalcMaxHP`, `CalcBaseHP`,
  `Mob::GetClassLevelFactor`, `CalcMaxMana`, `CalcBaseMana`, `CalcMaxEndurance`,
  `CalcBaseEndurance`, `CalcAlcoholPhysicalEffect`,
  `CalcSTR`..`CalcCHA`, `Mob::IsIntelligenceCasterClass`, `IsWisdomCasterClass`, `Zone::GetBaseData`.

**Oracle.** `oracle/build.sh <upstream EQEmu 1d9cb5c tree>` builds `oracle/harness.cpp` with MSVC
and regenerates `tests/vectors`. The harness compiles all 117 bodies extracted verbatim from the
upstream tree against stand-ins for the zone state. Upstream headers supply constants, types and
rule defaults. Collaborators such as focus effects, combat range, faction bonuses and the base
data table are harness inputs. The harness records critical-hit string IDs, faction writes and
stuns where the formulas produce them. `avoid_damage` takes a skill-up callback.

`tests/oracle.rs` replays 19,000 cases through `Vanilla` with exact output bits and RNG draw order
and bounds. That includes 7,400 combat, 4,000 spell, 4,000 experience, 3,200 faction and 400 stat
cases. `oracle/gen_rules.py` generates the 84 typed rule fields used by the extracted bodies.
The tests check their defaults against the C++ fixture, which contains all 1,003 upstream rule
names. With `EQEMU_CPP_DIR` set, `rule_names` also compares the fixture directly with
`common/ruletypes.h`.

**Kept C++ quirks**
- `Client::CheckTripleAttack` with `Combat:ClassicTripleAttack` reads an uninitialized chance unless the client is
  60+ with a Warrior/Ranger/Monk/Berserker primary class; Rust uses 0 (not in the vectors).
- `ResistSpell` with `Spells:EnableResistSoftCap` reads an uninitialized modifier for targets level 60 and below;
  Rust uses 0 (not in the vectors).
- `GetActSpellCost` reads `classes[(class % 17) - 1]`, before the array for class 0 and 17; Rust reads 0 (not in
  the vectors).
- `TryFinishingBlow` only looks at the item level cap when the spell cap is not higher.
- `GetMobFixedWeaponSkill` (enhanced table) has no case for levels 40-44 (they get `330 + level - 66`).
- `RuleI(Casting, ResistFalloff)` is `Spells:ResistFalloff` (the C++ rule macros ignore the category).
- `GetEXPForLevel` converts float to uint32 like MSVC (wraps above 2^32 at very high levels).

**Fixed vs C++**: `CalcSpellEffectValue_formula` formula 138 divides by `GetMaxHP() / 2`, an integer divide by
zero when max HP is below 2; Rust returns 0 there. AC softcap lookup uses the level 1 entry
for a level-zero mob, avoiding an out-of-bounds access.

**Not in this crate.** This crate holds the stateless formulas above. The rest of what the first status listed here
was written in `crates/zone` against the zone's own state (see "Zone combat" slices 1 to 3, "Zone spells" slices 1 to
3, "zone vitals", "Zone alternate advancement" and "Zone NPC AI"): the `Mob::Attack` / `DoAttack` orchestration, weapon
damage, damage caps, special attacks, procs, the focus math, spell damage, DoT and heal criticals, `CheckFizzle`'s
caller, buff ticks and `CheckStackConflict`, `AddEXP`/`SetEXP` with level-ups and AA points, `SetFactionLevel` and the
merchant reject messages, the regen and `CalcMaxHP` callers and `CalcCurrentWeight`, `CalcItemBonuses` and
`ApplySpellsBonuses`. These zone versions are tested by the zone's tests and the eq-bot diff harness, not by this
crate's oracle. Not ported anywhere: NPC stat scaling
(`npc_scale_manager`), the Lua hooks (`LuaParser::CheckHitChance` and the like are not called).

### Zone entity removal: systems that must hook into `clear_combat_target`

Upstream scrubs a removed mob from everyone else (`Mob::~Mob` -> `EntityList::RemoveFromTargets`,
zone/mob.cpp:533 at 1d9cb5c); the port does the same in `clear_combat_target` (combat.rs), which every live
removal path calls (client leave, `take_npc`, combat death). Ids are plain u16 with no generation check, so a
system that keeps entity ids and is not scrubbed here will point at whatever reuses the id. When porting:
- [x] rampage lists (`RemoveFromRampageList`): `clear_combat_target` drops the id from every `NpcCombat::rampage` and `assert_scrubbed` checks it (tested in `special_attacks.rs`); hate ageing (`HateList::remove_stale`) keeps no ids beyond the hate entries `clear_combat_target` already removes
- [x] corpse state: a client's dragged corpses (`Client::dragged_corpses`) and a corpse's looter (`CorpseLoot::being_looted_by`) are scrubbed by `clear_combat_target` and checked by `assert_scrubbed`
- [x] group roles and marks (`Group::UnMarkNPC`): `groups_unmark_npc` from `detach_entity` zeroes the tank, assist and puller targets and the marked NPCs that named the id (and the group XTarget mark slots); `assert_scrubbed` checks both (tested in `group_roles`)
- [x] raid marks (`raid_details.marked_npc_N_*`): `raids_unmark_npc` from `detach_entity` clears the marks that name the id in this zone (the C++ keeps the stale id until the next update; ids are reused here); `assert_scrubbed` checks it (tested in `raid_roles`)
- [x] XTargets (`Client::RemoveXTarget`, auto XTargets): `xtarget_mob_removed` from `detach_entity` empties every slot that held the id (a manual NPC slot becomes an auto slot) and tells the client
- [x] pets: a removed pet is scrubbed from hate lists, targets and other pets' target locks (`take_npc` + `clear_combat_target`, id freed once); a removed owner depops its pet (`clear_combat_target` clears `Npc::pet` and sets `p_depop`, as `SetPet(0)`); charm fade and temp pets / `DestroyTempPets` are ported (`pet_kinds.rs`) and follow the same scrub
- [x] trade (`FinishTrade` and reset for the other side): `trade_npc_removed` from `clear_combat_target` closes the window, refunds the coin and returns the items at the next `quest_flush`
- [x] spell-holding ids: buff caster ids (`Buffs::detach_caster`: a DoT of a removed caster keeps ticking without credit), a client's active cast target and bard song target (`CastingState::detach_target`), an NPC's cast target and its "don't heal/dot/root/snare me before" gates (`NpcAi::detach_target`); `assert_scrubbed` checks the NPC cast and the bard song. The charm caster is the pet owner link (scrubbed with the pets); root caster ids are not kept anywhere
- [x] feign death memory (`Combat::feign_memory`) and the bind wound target: scrubbed in `MobState::detach_entity`, checked in `assert_scrubbed`

- [x] bazaar (`Client::trader_id`, `customer_id`): `bazaar_forget` from `detach_entity` clears the customer and browsed-trader ids that name a removed client in every other client (the C++ keeps them and `WithCustomer` re-checks the customer); `assert_scrubbed` checks it (tested in `trader.rs`)
- [x] auras (`RemoveAuraFromMobs`): the owner's aura and trap lists are derived from the aura NPCs (`AuraState::owner`), so a removed aura leaves its owner's list with it; nothing else keeps an aura's id
- [x] NPC AI state (`ai.rs` `AiState`): keeps no entity ids (fear point and flags only), nothing to scrub

### Zone player skills, group 1 (`player_skills.rs`)

Upstream: `client_packet.cpp` `Handle_OP_Assist`, `AssistGroup`, `SenseHeading`, `SenseTraps`, `SafeFallSuccess`, `SafePoint`,
`UnderWorld`, `RandomReq`, `Track`, `TrackTarget`, `TrackUnknown`, `Begging`; `client_process.cpp` `DoTracking`; `entity.cpp`
`MakeTrackPacket`; `client.cpp` `SetTrackingID`, `GetClassTrackingDistanceMultiplier`.
- Assist answers the assistee's target (0 out of the 200 range unless GM, `Combat:AssistNoTargetSelf`); AssistGroup names a
  mob in range. SenseHeading and SafeFall only train (`Skills:TrainSenseHeading`). `/random` (swapped bounds, 0..0 is 0..100) is
  heard by clients within 400. SafePoint, UnderWorld and TrackUnknown do nothing (the C++ only feeds its movement cheat check).
- Track: a class with a tracking multiplier gets the skill at 1 on first use, a skill-up chance after, and the list of trackable
  mobs within max(skill x multiplier, 300) (no invisible ones: invisibility is not kept per client here; newest first by entity
  id instead of the spawn time stamp). TrackTarget sets the target, the two second timer tells the direction, "You have found",
  or the loss; a removed mob is scrubbed from `Client::tracking` (and tells the loss at once) and `assert_scrubbed` checks it.
- Begging: the persistent timer (8 s), the attack chance, copper under skill 50 and silver above; a begging target that
  attacks is put on the beggar's hate list (`Mob::Attack` is not called).
- SenseTraps: the timer, the skill-up and the trap find (see "Traps" above: the nearest trap within 800 with a skill, a skill roll against 75% of the trap's, the compass line, the trap marked detected and the client turned toward it by MovePC).
- Not ported: `GetSkillReuseTime` bonuses (`EVENT_USE_SKILL` is raised by `check_increase_skill`, W4e batch 4).
- Tests: unit tests in `player_skills.rs`.

### Zone player skills, group 2 (`player_skills.rs`)

Upstream: `client_packet.cpp` `Handle_OP_PickPocket`, `InstillDoubt`, `Rewind`, `Shielding`, `Translocate`, `Sacrifice`;
`npc.cpp` `NPC::PickPocket`; `special_attacks.cpp` `Mob::InstillDoubt`; `mob.cpp` `ShieldAbility`, `ShieldAbilityFinish`,
`ShieldAbilityClearVariables`; `attack.cpp` `DoShieldDamageOnShielder`; `client.cpp` `SendOPTranslocateConfirm`, `SacrificeConfirm`,
`Sacrifice`; `spell_effects.cpp` SE_Translocate (104) and SE_Sacrifice (95).
- PickPocket: the shared 8 s timer with begging, refusals for yourself, pets, clients, out of reach (20), a body that is not
  humanoid, monster, giant or lycanthrope, too high a level (+5); noticed 5% (hate 50, "Stop thief!"), an item (not magic,
  no-drop, a bag, lore conflict or worn; stacks as one; `Character:UseStackablePickPocketing`) or coin (platinum from skill 125,
  gold from 60), the NPC's loot and coin shrink; every attempt past the guards is answered (the client locks up otherwise).
- InstillDoubt: the 9 s persistent timer, an NPC target in combat range, the skill-up, `skill + CHA/4 - (level*4 + WIS/4)` as
  a percent, a fear (spell 229, unresistable) or "You're not scaring anyone." An NPC's WIS is not kept in this port (0), Divine Aura
  is not checked.
- Rewind: the rewind point `Client::rewind` (kept by the movement code) with `ZoneMode::Rewind` and the 30 s timer.
- /shield (warriors, level 30, `Combat:EnableWarriorShielding`, 3 minute recast): the target takes 50% less of a melee hit, the
  shielder the hit less 25% (up to 50% with a shield: AC/2 percent) from the shielded mob's hit, for 12 s within 15 units; ends on
  distance, time, death or leaving (state in `Combat::shield`, scrubbed in `detach_entity`, hooked into `apply_damage`). The AA
  bonuses to range and duration, the SPA 463 shield spell effect and pet shielding are not ported.
- Translocate: SE_Translocate asks the client (`OP_Translocate`, the spell's zone and place, or the bind point for the three bind
  translocates), the answer moves it (`move_pc_mode`; `GoToBind` when already in the zone; `Spells:TranslocateTimeLimit`);
  aggro on the client is cleared. An answer with nothing pending does nothing. `EVENT_SPELL_EFFECT_TRANSLOCATE_COMPLETE` is raised (see "Lua quest events, second audit").
- Sacrifice: SE_Sacrifice asks the victim (level between `Spells:SacrificeMinLevel` and `MaxLevel`), the yes makes the client lose
  `level * level/18 * 12000` experience, die (a corpse takes the id, buffs fade, spells unmemorised), go to its bind point, and
  the caster gets `Spells:SacrificeItemID`. Group and raid `MemberZoned`, proximities and the player events are not ported.
- Tests: unit tests in `player_skills.rs` (guards, outcomes, hostile packets).

### Zone parcels (`parcels.rs`)

Upstream: `zone/parcels.cpp`, `client_packet.cpp` `Handle_OP_ShopSendParcel`, `Handle_OP_ShopRetrieveParcel`, the parcel
parts of `Handle_OP_ShopRequest`, `Handle_OP_Camp`, `Handle_OP_CancelTrade`, `SendMerchantEnd`, `~Client`, `OPMoveCoin`,
`worldserver.cpp` `ServerOP_ParcelDelivery`, `ServerOP_ParcelPrune`, `ServerOP_BazaarPurchase`, `trading.cpp`
`BuyTraderItemOutsideBazaar`. RoF2 only, with `Parcel:EnableParcelMerchants`. The world half (relaying the delivery and
purchase messages, the prune) was already ported.
- A parcel merchant (`npc_types.is_parcel_merchant`) opens with the sell, buy and parcel tabs; the window gets one
  `OP_ItemPacket` per parcel of `character_parcels` (the cereal archive of `ParcelMessaging_Struct`, serialized by
  `eq-rof2`'s item packet encoder; a bag's contents are in `character_parcels_containers`), the client is "engaged" until
  the shop ends, the trade is cancelled or the client leaves (the coin put into the window goes back), and a client
  cannot camp while engaged (`TRADER_BUSY_TWO`).
- Send (`OP_ShopSendParcel`): item or coin (not both), refused for a full mailbox (yours or theirs, `Parcel:ParcelMaxItems`),
  an unknown name (the item stays), a NO-DROP item (or bag holding one), inside the delivery delay
  (`Parcel:ParcelDeliveryDelay`); the row (and container rows) are inserted at the receiver's next free slot, the item or
  the sent quantity leaves the sender (`RemoveItemBySerialNumber`), `ServerOP_ParcelDelivery` goes to world; the coin
  moves into the window with `OP_MoveCoin` (inventory to the trade slot with no trade partner, only while a parcel window is open;
  upstream also takes it with no window and refunds it at the next cancel) and `OPMoveCoin` now saves
  the currency as upstream does.
- Delivery: the receiver is told ("You have received a new parcel delivery!"), the mailbox status and the icon
  (`OP_ShopParcelIcon`) update, and an open parcel window gets the new parcel. `ServerOP_ParcelPrune` closes open windows.
- Retrieve (`OP_ShopRetrieveParcel`): money, or the item (a bag with its contents, lore conflicts as `Parcel:DeleteOnDuplicate`
  says, the inventory must have room) put into the inventory, the row deleted, `OP_ShopDeleteParcel`, the icon.
- Bazaar by parcel (`TraderBuy_Struct.method` 1): refused for stale search data (`transaction_date` older than the listing),
  an item in a transaction, a full mailbox, no money (price plus `Bazaar:ParcelDeliveryCostMod` of it); the parcel is added to
  the buyer's mailbox, the trader row deleted or shrunk, `ServerOP_BazaarPurchase` goes to world and the trader's zone takes
  the item and pays the trader (`world_bazaar_purchase`).
- Not ported: the player event logs (`PARCEL_SEND`, `PARCEL_RETRIEVE`, `TRADER_PURCHASE`), `Stand()` of the camp refusal,
  `Parcel:EnableDirectToInventoryDelivery` (upstream does not either), `Parcel:EnablePruning` itself (world does it); the
  parcel timer starts at its first use, not at the client's creation.
- Tests: `itest_parcels.rs` (two fake clients and a parcel merchant: a parcel to nobody, an item parcel sent, delivered,
  listed and retrieved, a coin parcel moved with `OP_MoveCoin`, sent and retrieved; the DB rows, inventories and coin are
  checked), `itest_trader.rs` (a purchase by parcel from the search window). Live-tested: not yet.

#### Parcel and evolve integrity (review 2026-12-03; deviations from upstream on purpose)

Fixed vs C++ (holes in upstream `DoParcelSend`, `Handle_OP_EvolveItem` and `Handle_OP_CancelTrade`):
- A money parcel carries the coin in the parcel window (taken from the purse already), not the `quantity` of the packet:
  upstream stores the packet's quantity, so 1 copper in the window and `quantity` 2e9 paid the recipient 2e9 copper.
  A money parcel with an empty window is refused.
- An item parcel of a stack carries at most what the sender holds (and at least 1): upstream stores the packet's
  quantity and removes only what exists (1 held, 1000 sent made 999). The item must also be in a slot
  `RemoveItemBySerialNumber` searches (an item in the trade window was sent and kept). Retrieving clamps a stack to its
  stack size.
- The window coin counter is exact integer math and cannot overflow: the C++-style float conversion of
  `parcel_move_coin` wrapped an `i32` when platinum moved to a copper counter (the coin was lost, a panic in a debug
  build); `do_parcel_cancel` saturates the purse.
- The evolve XP transfer needs two different items: the same evolving unique id twice turned one item into two new ones.
- `Handle_OP_CancelTrade` ends with `OP_FinishWindow` and `OP_FinishWindow2` to the sender of every cancel (the canceller
  and the partner whose client answers the forwarded cancel), as upstream; without them the RoF2 client kept a trade
  open on its side and answered later requests with `OP_TradeBusy`. A trade state the partner no longer shares is ended by
  the next request (the C++ has no server-side busy check).
- Tests: `parcels.rs` `integrity_tests`, `evolving_items.rs` (`an_evolving_item_cannot_be_transferred_to_itself`),
  `trade_pc_tests.rs` (`a_cancel_by_the_tradee_closes_both_windows_and_the_next_trade_works`,
  `a_stale_trade_state_is_ended_by_the_next_request`).

#### Bazaar money hardening (review of zone/bazaar; deviations from upstream on purpose)

Upstream trusts the client's price and quantity and does the sale in separate, non-atomic steps. Here:
- The price of a purchase is the `trader` row's `item_cost`; a client that sends another price (0, 1, a stale one) is
  refused (`OP_TraderBuy` answered with `already_sold` 0xFFFFFFFF) and nothing moves, for the vendor and the parcel
  purchase alike. A plain item is always quantity 1, a stack is clamped to what the row holds, a zero total is refused.
  A trader cannot buy from themselves.
- A parcel purchase claims the row with one statement (`UPDATE trader SET active_transaction = 1 WHERE id = ? AND
  active_transaction = 0`, one affected row wins), so two buyers in any two zone processes cannot both hold it; every
  refusal gives the row back (`listing_date` is not touched by a claim or its release).
- A parcel purchase is two-phase over `ServerOP_BazaarPurchase` (`already_sold` 0 request, 1 done, 2 refused): the buyer's
  zone takes the coin (and saves it) and holds the row; the trader's zone checks the row (still claimed, same serial, enough
  charges, the row's price, not the message's), removes the item, settles the row (delete, or shrink by the quantity),
  pays the trader and answers; only that answer makes the parcel (so the buyer never has a parcel for an item the trader
  still holds). When the trader cannot be served (camped, in no zone) world bounces the request to the buyer's zone as
  refused and the coin is given back and the row freed. The answers need a pending purchase in the buyer's zone
  (`Server::bazaar_pending`), so a forged answer does nothing. A crash of the buyer's zone between the coin and the
  answer loses that sale's coin (never an item or coin twice).
- The vendor purchase moves the item first (trader's satchel, the `trader` row, then the buyer's inventory) and writes
  the coin last; a sale whose row is no longer listed removes nothing; a stack shrinks with a relative `UPDATE`.
- The audit trail escapes with the shared helper.
- Tests: `itest_trader` (a vendor purchase with price 0, 1, 99 and 101 for an item at 100; a parcel purchase with price 0, 1,
  99, quantity 0, as the trader, a second buyer while the first is pending, a refusing trader's zone and the full
  two-phase sale).

### Zone opcodes, gap audit B packages WP-E, WP-F, WP-G (`ops_skills.rs`, `ops_items.rs`, `ops_misc.rs`) - upstream 1d9cb5c, unit-tested

**WP-E skills** (`ops_skills.rs`): `OP_AutoFire` (one byte; the flag, the ranged timer and the C++ `Client::Process` auto fire tick: bow or thrown item at the target when the timer ran out, `MobAngle` < 56, line of sight, the water match; a second shot of `CheckDoubleRangedAttack` is not ported; turning on auto attack clears it; `Character:EnableRangerAutoFire`), `OP_DisarmTraps` (skill 37, timer 13, 9 s; it finds the nearest detected trap (see "Traps")), `OP_ManaChange` (empty = stop the song; a body is ignored as upstream), `OP_ControlBoat` (size 8, boat race 72/73 only, one steerer at a time, echo and signal 0; the possible-hack player event is a log line), `OP_SetStartCity` (the `start_zones` rows of the class/deity/race with the content filter; the list of cities when the number is not one; `SetStartZone` with the safe point; the instance id kept for a persistent instance is not ported). The text of `/setstartcity` is parsed as `strtol` over the packet up to a NUL (upstream reads past the buffer).

**WP-F items and rewards** (`ops_items.rs`): `OP_ItemPreview` (the 898 byte hand made packet), `OP_VetClaimRequest` (+ `SendRewards`, `TryReward`, `LoadVeteranRewards` read on first use; a lore conflict still uses the reward up, as upstream; a ninth template row of a claim is dropped where the C++ writes past its array), `OP_KickPlayers` (expedition: leader removes all members; shared task: world), `OP_EvolveItem` UPDATE_ITEMS (toggle) and FINAL_RESULT (the item link at 100%). **Evolving items** (`evolving_items.rs`): ported: the `items_evolving_details` cache (loaded at boot; `GetFinalItemID`, `GetNextEvolveItemID`, `GetTotalEarnedXP`, `GetNextItemByXP`, `DetermineTransferResults`), `ProcessEvolvingItem` (called from every `AddEXP` gain: kills solo, group and raid, and the quest `AddEXP`; worn + activated items, the 30 s equip timer, the four types and their sub types, rows and the update packet), `DoEvolveCheckProgression` (the old item removed and soft deleted, the next level on the cursor, `EVOLVE_ITEM_EVOLVED`, the augments to parcels when `EnableParcelMerchants` and not `DestroyAugmentsOnEvolve`), `DoLootChecks` (the `character_evolving_items` row at loot, pick-up and cursor; the equipped flag and timer), the rows inserted at zone-in for items without one, soft delete on destroy, the row update after `OP_MoveItem`, `OP_EvolveItem` TRANSFER_WINDOW_DETAILS (the cereal reply the RoF2 encoder unpacks) and TRANSFER_XP. Kept C++ quirks: the `AMOUNT_OF_EXP` branch chain lets sub type 0 always take the group percentage; one row per item id on a character (two copies of one evolving item share it); the transfer's `from_current_amount` is `balance - required` (it wraps and only the final level's value reaches the item); the equip timer is per item instance and restarts when an item is put into a slot. The `EVOLVE_ITEM` and `PARCEL_SEND` player event logs and `CheckItemDiscoverability` are ported since (see "Player event logs" and item discovery); `#evolve` (`command_evolvingitems`) is ported.
Items that evolve into a level the cache lacks are left alone.

**WP-G misc** (`ops_misc.rs`): `OP_PVPLeaderBoardRequest` / `DetailsRequest` (empty structs, 8024 and 168 bytes, as upstream with no statistics), `OP_DzChooseZoneReply`, `OP_Report` (once per zone-in; the texts are escaped before the repository as `AddReport` does), `OP_Bug` (`bug_reports` row, the staff notice at status 80; the Lua `RegisterBug` hook and the saylink are not ported), `OP_PDeletePetition` (over the `petitions` table; the queue update to the GMs belongs to the petition opcodes of `zone/gm-opcodes`).

- Review hardening (deviations): the GM opcodes and the GM petition operations need the character's GM flag **and** account
  status 80 (upstream trusts the flag alone); the flag is cleared at zone-in and by a world status update when the status is under
  80. `OP_GMSummon` of a corpse needs it within 100 units (upstream `Corpse::Summon(c, false, true)`). `ServerOP_GMGoto` is the 130
  byte C++ struct. A remote or local GM `/kill` of a player sends `OP_GMKill` and the victim's client kills itself, as upstream: a
  modified client can ignore a GM kill.

- Guild bank, review hardening (deviations): every bank change runs in one transaction that first locks the guild's bank rows
  (`FOR UPDATE`) and writes with a guard on the row as this zone cached it (id, item, quantity, permission, named member), so a
  zone with a stale copy changes nothing, gets a refusal, and its copy is replaced from the table; a promote or a new row also
  needs its slot free in the table. A withdrawal and the saved cursor row, and a deposit and the removal of the saved cursor row,
  commit together (the client is answered after the commit). A merge only joins stacks with the same permission, named member and
  augments. Guild leadership goes only from the guild's own leader to another member of that guild (one transaction, scoped to the
  guild); an alt flag is changed by its owner or with the permission (by character, not a name prefix); the banker coin conversion
  keeps the whole value (an unfittable platinum count leaves the purse alone). Not done: a unique index on the bank slots (the
  upstream schema has none), so two zones racing for one free slot are separated by the guarded insert, not by the database.
- Guild bank, second round (deviations): the saved cursor is written whole by the bank's transaction (a withdrawal leaves the withdrawn
  item alone in it, a deposit leaves the rest of the cursor queue) and memory and the client change without a second save; a
  permission change must match the policy the zone saw; at load the table's slot numbers are rewritten to the compacted numbers the
  window shows (a row only moves down), so a new row is never offered a slot the table already uses; a guild rank update from world
  applies only to a character that is in that guild now.
  Known limitations (beyond one zone process): the other hall zones' open bank windows are not refreshed when one zone changes the
  bank (a stale zone finds out when it next writes: the write is refused and its copy and window are replaced); there is no unique
  index on (guild, area, slot) in the upstream schema, so a race for one slot is settled by the guarded insert and the transaction
  lock, not by the database; the guild bank is only reachable in the guild hall zone. A crash between the commit and the client's
  update is safe: the item is in the saved cursor and arrives with the next login.

#### Zone hooks for forks: class mask and group, loot and corpse (`crates/zone`: hooks.rs, combat_data.rs, groups.rs, corpse.rs, death.rs, inventory.rs)

- `CombatData::client_cap` and `Client::has_class` read `Client::class_mask` (`ZoneHooks::class_mask`; 0 or `1 << class` is the stock one class, so vanilla is unchanged): skill caps are the highest over the classes of the mask, and the poison, rogue skill, Lay on Hands, Harm Touch, tradeskill class gate, wizard and cleric crit, `/shield` and title class checks accept any class of the mask.
- `ZoneHooks::can_group_with` (group and raid invites), `can_loot_corpse` (OP_LootRequest) and `npc_corpse_created` (after the NPC corpse and its loot list exist) default to allowing everything and doing nothing.
- `ZoneHooks::lua_extension` (default none) is a `eq_quest_lua::LuaExtension` called on the quest thread with every fresh Lua state (after the stock bindings, before the init scripts, again after each reload): it may add `eq` functions and methods on the class tables (`Client`, `Mob`, ...); `eq_quest_lua::entity_ref(&AnyUserData)` gives the entity of a `self`. A function reaches the zone with `QuestHost::act(HostAction::Custom { name, id, args })`, which the zone hands to `ZoneHooks::quest_custom_action` with the other actions of the event (default nothing). `eq_quest_lua` re-exports `mlua`.
- `item_link` takes the width of the id and augment fields from `eq_rof2::say_link_body_size()` (5 digits for the stock 56 char body).

#### GM moves keep the NPC where it was put; the bard-song scenario's GM account
`#summon` and a script's `GMMove`/`MoveTo` on an NPC save the guard spot as upstream's `Mob::GMMove(save_guard_spot = true)` does (`Npc::save_guard_spot`: a heading of 0 is stored as 0.0001), so a moved NPC no longer walks back to its old spawn point. The live-test-5 report of an unlootable corpse after a summon is not reproduced by the tests (a summoned NPC's corpse is lootable in a zone test and in the eq-bot stack); this change is the one difference from upstream found there. eq-bot's bard-song scenario gives its bard's account GM status (a GM flag without it is cleared at zone-in, and the unskilled bard then missed notes at random).

### PvP (`pvp.rs`, `special_attacks.rs`, `corpse.rs`, `death.rs`, `spell_effects.rs`)

Ported from `aggro.cpp` `Mob::IsAttackAllowed` / `IsBeneficialAllowed`, `attack.cpp` `Client::Damage` / `Client::Death`,
`entity.cpp` `DuelMessage`, `client.cpp` `~Client`, `corpse.cpp` `MakeLootRequestPackets` / `LootCorpseItem`:
- `attack_allowed`: a pet counts as its owner; two players fight only when both have the PVP flag (`Client:SetPVP`) or duel each other (both `dueling`, each naming the other);
  nobody hits their own pet; player vs NPC is as before. Beneficial spells between players need equal PVP flags or a
  duel (`SpellOnTarget` says "SPELL_NO_HOLD"; a detrimental one says `YOU_ARE_PROTECTED` to the target). AE target
  lists use the same rule.
- Duel: dying ends it (the opponent's kill gives the loser a duel corpse with the short rez window and `DuelMessage`:
  `EVENT_DUEL_WIN` / `EVENT_DUEL_LOSE` when the con is above green, `DUEL_FINISHED` to everybody else); leaving the
  zone or camping makes the opponent the winner (`DUEL_FLED`).
- Melee: a player's auto-attack and swings work against another player when `attack_allowed` says so (the client melee
  tick and `single_swing` took only NPC defenders before). Tested over the wire by the eq-bot full flow duel block: a
  swing lands nothing outside a duel and does inside one.
- Damage: a player's hit on a player is cut to 67% (80% archery/throwing, minimum 1; spells too); a player's pet does
  half to a player; the 80% armor class cut and the PvP spell resist base and duration are in `eq-formulas`.
- PvP loot: on a server with `ServerType` 1 the `PvPreward` variable (1 one item, 2 anything, 3 the `PvPitem` item)
  gives the killing player (and their group) loot rights on the corpse; the one-item, any-item and reward-item loot
  paths follow `LootCorpseItem`.
- Kept C++ quirks: a duelist killed by a stranger leaves the opponent in the duel (the lookup runs after
  `SetDuelTarget(0)`); the owner of a corpse that holds a reward item takes the reward instead of their things;
  `GetPlayerKillItem() != -1 || != 1` is always true (no effect for non-bags).
- `World:PVPMinLevel`: a level up to that level sets the PVP flag (message and appearance; the save is the next
  autosave, not at once). The two checks in the C++ Client constructors are not ported (the level is not known there).
- Guard assist (`Character:PVPEnableGuardFactionAssist`, on by default): a player or a player's pet that hits (melee,
  special attack) or casts a detrimental spell on a player draws every `NPC::IsGuard` guard (guard races and
  textures, the Gem Choppers, Heretics and King Ak'Anon factions) within 70 units that can see the victim or the
  attacker, when the victim's faction standing with the guard is no worse than the attacker's.
- PVP regions: when the zone has a water map, `OP_ClientUpdate` ends with `CheckRegionTypeChanges`: entering a PVP
  region (`World:EnablePVPRegions`, off on `World:PVPSettings` servers) sets `temp_pvp`, leaving clears it;
  `attack_allowed`, the beneficial check and Lua `GetPVP` count it (zone-in appearance and the saved flag do not,
  as `GetPVP(false)`). The water-only NPC aggro clear of the same function is not ported.
- Not ported: a duel ending by distance (upstream has none), the PvP stats window and points
  (`OP_PVPStats`, `AddPVPPoints`; upstream writes no kill/death counters either), the PVP leaderboard, untargetable-body,
  horse and special-ability immunity checks of `IsAttackAllowed`, `World:PVPSettings`. A pet's half damage is applied
  to every melee-path hit, not only `NPC::Attack`. The guard assist of a spell runs once per cast on the main target.

### Lua gaps seen on a server running an older build

Checked against the quest-script error list of that server: `FindGroundZ`, `GetDefaultRaceSize`, `GetGMStatus`, `Admin`, `CountItem`,
`eq.item_link`, `eq.get_owner`, `eq.get_initiator`, `eq.get_class_name` were already bound on main (added 2026-12-01/02, after that
build). Added now: `Client:EnableTitleSet(title_set)` (`Client::EnableTitle`, what upstream's Lua calls it; the logs asked for
`EnableTitles`, which upstream does not have) and `ItemInstance:GetItem(slot)` (the item in that socket; `GetItem()` without an
argument is the item as before; `GetItem(slot)` was the failing call). Test: `enable_title_set_item_inst_get_item_slot_and_admin`.

### Player event logs, Discord, telnet console, zone sharding (W5, 2026-12-03)

**Player event logs** (`common/events/player_event_logs.cpp`). QueryServ's half (batch queue, ETL into the `player_event_*` tables, retention, settings push) was ported before; this adds the rest. Zone: `crates/zone/src/player_events.rs` (the settings from `player_event_log_settings` at boot and from queryserv's `ServerOP_SendPlayerEventSettings`, `IsEventEnabled`, `RecordPlayerEventLogWithClient`: the cereal `PlayerEventContainer` packet and its delivery to world, or to queryserv with `Logging:PlayerEventsQSProcess`; `Client::player_event` for client methods that cannot see the settings: the event is queued on the client and sent on the next tick). World: `crates/world/src/player_events.rs` (`Init`: settings rows, the missing ones inserted, ETL ids, retention truncation; `ServerOP_PlayerEvent` into the batch queue; `Process` on the batch timer and the hourly truncation; `ReloadSettings` on `ServerReload` Logs; an event with a webhook is also forwarded to UCS). Event bodies are cereal single line JSON in the struct's field order (the augment ids of loot and destroy events are left out when 0). Call sites ported: GM_COMMAND (not for `Logging:PlayerEventsIgnoreGMCommands`), ZONING, AA_GAIN, AA_PURCHASE, ITEM_DESTROY (alcohol deleted by the client), LEVEL_GAIN / LEVEL_LOSS, LOOT_ITEM (NPC corpses), MERCHANT_PURCHASE / MERCHANT_SELL (the platinum merchant window), TASK_ACCEPT / TASK_UPDATE / TASK_COMPLETE, REZ_ACCEPTED, DEATH, SPLIT_MONEY (group and raid). Tests: zone `player_events::tests` (settings off/on, packet round trip, QS routing), world `player_events::tests`, queryserv `settings_packet_round_trip`.
Batch 2 (same day) adds SAY and SPEECH (not for `#` or `^` lines), SKILL_UP, WENT_ONLINE / WENT_OFFLINE, FORAGE and FISH success and failure, GROUNDSPAWN_PICKUP, DROPPED_ITEM, COMBINE_SUCCESS / COMBINE_FAILURE, ITEM_CREATION (`summon_item`), NPC_HANDIN (what the player gave and what the hand-in gave back, recorded when the trade window of an NPC closes), TRADE (player to player, once for each side as upstream does), TRADER_PURCHASE / TRADER_SELL (the bazaar buy, and the purchase by parcel), PARCEL_SEND / PARCEL_RETRIEVE (the parcel and each item of its bag), GUILD_TRIBUTE_DONATE_ITEM / PLAT, GUILD_BANK_DEPOSIT / WITHDRAWAL / MOVE_TO_BANK_AREA, BARTER_TRANSACTION (a sale in one zone: both sides), EVOLVE_ITEM (progression and XP transfer), and POSSIBLE_HACK for the 14 GM opcodes a player sends (`gm_opcodes.rs`, "Used /kick" and the rest). Tests: `player_events::tests`, `player_events_more::tests`. Not ported: PARCEL_PRUNE, a few POSSIBLE_HACK call sites in `client_packet.cpp` (the cheat manager ones and most of the banker, memorize, illusion, disarm and pick pocket ones are ported, see batches 3 and 4), the `PlayerEvent` quest API, and the NPC_HANDIN `is_quest_handin` flag is "a quest engine is running" (`HasQuestSub(EVENT_TRADE)` is not available). Kept: with `Logging:PlayerEventsQSProcess` off world records and with it on queryserv does; a zone does not drop its queryserv link when the rule is turned off at runtime.

**Discord webhooks** (UCS, `crates/ucs/src/discord.rs`). `ServerOP_PlayerEvent` is decoded, the event type's `discord_webhook_id` is looked up in `player_event_log_settings` (reloaded on `ServerReload` Logs) and the webhook URL in `discord_webhooks` (eq-log); the embed (`GetDiscordPayloadFromEvent`: AA gain / purchase, combine, death, discover, dropped, fish / forage, destroy, level, loot, ground spawn, NPC handin, say, GM command, skill up, split money, task accept / update / complete, trader purchase / sell, rez, merchant, zoning, and the no-data events) is POSTed; `ServerOP_DiscordWebhookMessage` is queued per webhook id and sent once a second, messages joined up to 1900 characters. shortcut: delivery runs the system `curl` on a blocking thread (no TLS library is in the build and Discord webhooks are https only, no new dependency was added; decided: keep it, curl ships with Windows 10+ and Ubuntu); a missing curl is logged ("cannot run curl") and the message dropped; a 429 is retried after `retry_after`. Tests use a recording `Sender`, nothing is sent. The TRADE embed is ported with its newline quirks. Not ported: the eq-log Discord sink (the hook stays unregistered).

**Telnet console** (`crates/world/src/console.rs`, `console_cmds.rs`; `server.world.telnet.{enabled,ip,port}`, default 127.0.0.1:9001). The line protocol of `ConsoleServerConnection` (a localhost peer is admin without a login, otherwise `Username:` / `Password:` against `account` plain or MD5, status 50 or more; telnet option bytes skipped, backspace edits, `help` lists what the status allows) and the commands acceptmessages, auction, broadcast, echo, emote, exit, flag, gmsay, guildsay, kick, lock, lsreconnect, md5 (hashed by the database), ooc, ping, quit, setpass, tell, unlock, version, whoami, worldshutdown, zoneshutdown. Chat on the guild, auction, ooc, broadcast, tell and gmsay channels is shown on the consoles that accept messages, and a tell to `*name` reaches that console. Kept C++: `setpass` looks the account up and never changes the password. Also ported: who (all its filters and status labels, 20 lines for a status under 80), zonestatus, uptime (world, or a zone server by id), iplookup, reloadworld, signalcharbyname. Not ported: the `You told ...` echo of a tell to a console (the commands that answered "Command not found" here are ported in batches 3 and 4). Tests: `console::tests`, `console_cmds::tests` (no socket is opened).

**Zone sharding** (`crates/zone/src/zone_shard.rs`, `zone.shard_at_player_count`): `Client::ShowZoneShardMenu` (silent `#zoneshard` saylinks, shown at zone-in unless `Zone:ZoneShardQuestMenuOnly`), `#zoneshard` with all its checks, `GetInstanceZonePlayerCounts`, and the shard choice for a client moved into a sharded zone (the first shard under the limit, else a new instance with the 100 year shard duration). shortcut: the choice runs in `handle_zone_change` for every zone mode but zone lines, not inside `MovePC`. Kept C++: `#zoneshard <zone> 0` is treated as no instance and picks a shard; the Lua `ShowZoneShardMenu` binding is not ported.

### Zone auras, find path and pet rename (`aura.rs`, `find_person.rs`, `pet_rename.rs`) - upstream 1d9cb5c, unit-tested, one DB itest

**Auras and traps** (zone/aura.cpp, `Mob::MakeAura`, `RemoveAura`, `RemoveAllAuras`, `ZoneDatabase::GetAuraEntry` / `SaveAuras` / `LoadAuras`, `Handle_OP_RemoveTrap`, `Handle_OP_UpdateAura`).
`SE_PersistentEffect` (351) in `land_spell` makes the aura of the `auras` row whose `type` is the spell (`Mob::MakeAura`): the NPC type is loaded, the aura is an NPC (`Npc::aura`, flying) that is added to the zone without a spawn packet, a trap (types Totem, EnterTrap, ExitTrap) is placed five units in front of the caster, and a client's window gets `OP_UpdateAura` (action 0, type 1, name, entity id, icon: `auras.icon`, or the spell's `new_icon` for -1; a trap is not sent).
Slots: 1 plus the AA effects `SE_AdditionalAura` (353) / `SE_IncreaseTrapCount` (352), else "NO_MORE_AURAS" / "NO_MORE_TRAPS".
`Aura::Process` is `auras_tick` (from `npc_process_all`; the NPC loops skip aura NPCs, as do the aggro scans and the zone-spawn bulk): the aura goes when its owner is gone, or when `duration` ends (the owner is told "<name> has expired." and a client's window entry goes); a following aura moves to the owner (1 s) and the spawn update goes to the clients it spawned for; every second `ProcessSpawns` spawns / despawns it for the clients it is for (`Aura::ShouldISpawnFor`: the owner, the owner's group or raid group, everybody, nobody) and the type runs: OnAllFriendlies (clients and their pets in range), OnAllGroupMembers (the caster's group or raid group, with their pets and swarm pets; the caster alone and its pets when ungrouped), OnGroupMembersPets (the pets and swarm pets only; for a pet's aura the pet's owner is the group member), Totem, and ExitTrap / EnterTrap (enemies by `IsAttackAllowed`; a trap fires once and is removed). A buff spell is cast when a mob comes in range and faded by spell and caster (`BuffFadeBySpellIDAndCaster`) when it leaves or the aura ends; `cast_time` re-casts on everybody inside (its timer starts with the first one). `RemoveAllAuras` (camp or zone-out: `on_disconnect`) saves the auras that follow the caster to `character_auras` and resets the window (`OP_UpdateAura` action 2); `LoadAuras` makes them again at zone-in. `OP_RemoveTrap` removes a trap of the client (else "NOT_YOUR_TRAP"), `OP_UpdateAura` (action 1) removes an aura and is sent back.
A single-target spell lands on the mob as it is (the aura is no side of a fight, so `land_spell` is called and not the group and side filter of `spell_finished`); group and area target types go through `spell_finished` around the aura.
Not ported: the item and spell sources of `aura_slots` / `trap_slots` (only the AA effects count), the quest calls ("TODO" upstream), `Pathing` movement ("TODO" upstream), `JoinGroupSpawnCheck` (upstream never calls it; the one-second `ProcessSpawns` spawns the aura for a new group member). Kept C++ behaviour: `GetCloseMobList(distance)` is the whole mob list when the squared distance is above `Range:MobCloseScanDistance` (as here); the aura NPC reaches clients only through `ProcessSpawns`, upstream's zone-in bulk spawn (which asks `Aura::ShouldISpawnFor`) is not sent. Fixed vs C++: an aura NPC type with no hit points gets 1 (it could never cast here).

**Find path** (`Handle_OP_FindPersonRequest`, `Client::SendPath`, `SendPathPacket`, `CullPoints`): `/find` and the group leadership "Find Path to PC" ability. With `Pathing:Find` on, `FindRoute` runs from the client's head (z plus size * 0.9, size at least 6) to the target's; no route or a partial one answers an empty `OP_FindPersonReply`; the points are the destination, the client's position, the route (up to a teleporter) and the target's position, at most 36 (more, or fewer than 2: an empty reply, with "Too many points" / "Too few points" for a GM above status 10). With it off: the straight line, or a `MovePC` to a trader or buyer under `Bazaar:EnableWarpToTrader`. The packet is `FindPersonResult_Struct` (the destination, then the points in y, x, z order, the last point again). Kept C++ quirk: `CullPoints` only ever thins a list of 36 or more points and stops below 36 (its early `return` leaves the whole function). Without a nav mesh the null pathfinder's route is the answer. The eq-bot scenario `find` (`Bot::find_person`, `Event::FindPath`) sends the request for a spawn of the zone and checks the reply. Lua `Client:SendPath(target)` is bound (`HostAction::SendPath`). The navmesh loader, `FindRoute` / `FindPath` and the NPC movement through them were ported earlier (see "pathfinder").

**Pet rename** (`Handle_OP_ChangePetName`, `IsPetNameChangeAllowed`, `GrantPetNameChange`, `ClearPetNameChange`, `ChangePetName`, `InvokeChangePetName`): the data bucket `PetNameChangesAllowed` of the character (or `Pets:AlwaysAllowPetRename`) allows one rename; the request is answered with `ChangeNameResponse` Ineligible (-4), Denied (0) or Accepted (1). A name passes `CheckNameFilter` (letters, at least four, no run of three, the `name_filter` table) and `IsNameUsed` (a character of that name) and is not the pet's current name; it is saved to `character_pet_name` and applied with `TempName` (every client is told with `OP_MobRename`), the bucket is deleted. Lua `Client:GrantPetNameChange()` is bound (`HostAction::GrantPetNameChange`: the bucket and the rename window, `OP_InvokeChangePetNameImmediate`). The reminder window is sent at zone-in (`InvokeChangePetName(false)`, not with `Pets:AlwaysAllowPetRename`). Not ported: Perl.

### Server event scheduler (`eq-db-repos` scheduler.rs, `crates/world/src/scheduler.rs`, `crates/zone/src/scheduler.rs`) - upstream 1d9cb5c, unit-tested

`ServerEventScheduler` over `server_scheduled_events` (rows with `deleted_at is null`), polled once a minute. **World** (`WorldEventScheduler::Process`): a changed table (count or any field) sends `ServerOP_UpdateSchedulerEvents` to every zone; a due `broadcast` is a yellow emote to everybody, a due `reload_world` is `ServerReload::WorldRepop`. **Zone** (`ZoneEventScheduler::Process`): `hot_zone_activate` (event data lists zone short names) sets `Zone::is_hotzone` while due; `rule_change` (`rule=value`) sets the rule while due and loads the rules again when one ends; `content_flag_change` adds the flag while due and reloads the flags when one ends. An event is due by its cron expression (five fields, `*`, ranges, steps, lists, month and day names; due at the second 0 of a matching minute, the C++ pads its window by 10 s, kept), else by the start and end fields (a 0 is the current value, all end fields 0 never ends). Times are local time as broken-down fields (Windows `GetLocalTime`; UTC elsewhere). Kept C++ behaviour: an event stays due at every poll of its window (a broadcast repeats every minute of it); ending a rule or flag event clears the zone's whole active list. Fixed vs C++: a `rule_change` without `=` does not index a missing part. Not ported: nothing of the scheduler; the table is empty on the local server, so it is tested with built events only (a poll against a real table is not).

**Batch 3 (2026-12-03): item discovery, the NPC combat record, the cheat manager, cross-zone barter events, the rest of the telnet console.**
- Item discovery (`crates/zone/src/discovery.rs`): `Client::CheckItemDiscoverability` / `IsDiscovered` / `DiscoverItem`. The first time any character gets an item from a merchant (platinum or alternate currency), an NPC corpse, fishing, foraging, a ground spawn, a tradeskill, a task reward or an evolve, a `discovered_items` row (item, character name, date, account status) is inserted, DISCOVER_ITEM is recorded and `EVENT_DISCOVER_ITEM` is raised (the item as its argument); a GM only sees "Your GM flag prevents ... from being added to discovered items." Rule `Character:EnableDiscoveredItems`. Upstream sends no server-wide message: a quest does that from the event. shortcut: the known ids are cached on the `Server` (the C++ keeps them in the `Zone`).
- NPC combat record (`combat_record.rs`): started when the NPC engages (`combat_event`), stopped when it disengages and when it dies, fed by every HP change below the maximum (melee damage, spell damage and healing, mending). Kept C++ quirk: a heal that reaches the maximum is not counted. `EVENT_DEATH_COMPLETE` / `EVENT_DEATH_ZONE` now carry the real combat start, end, damage and healing received (they were zeros). KILLED_NPC, KILLED_NAMED_NPC (a `#` name that is not a raid target) and KILLED_RAID_NPC are recorded for every member of the raid, group or client that got the experience. Not wired: pet regeneration, the NPC HP set by the GM commands and quest API (they use no combat record upstream either unless they go through `SetHP`).
- Cheat manager (`cheat_manager.rs`): the warp detector (the movement since the last check against `Cheat:MQWarpDetectionDistanceFactor`, the shadow step and knock back and port exemptions, a GM speed or a rooted client is not a warp), MQZone / MQGate for a zone line request no zone point explains, the absolute warp, MQFastMem, `Cheat:*ExemptStatus` and `Cheat:Enable*Detector`, `Cheat:MarkMQWarpLT`, POSSIBLE_HACK events, the Cheat log category and `EVENT_WARP`. Kept: the fast memorization check subtracts as unsigned, so only a memorization in the same millisecond as the last one counts. Fixed vs C++ (operational): the ghost detector is not armed (the RoF2 client has no `OP_MovementHistoryList`, so upstream would report every RoF2 player on every position update after a minute). Not ported: the `Sense` exemption (upstream never sets it), `OP_UnderWorld` (spell and melee push are ported, so the knock back exemption is set) (upstream's cheat manager has no boat exemption: a client on a boat is placed by the boat's position before the check, see "Player state leftovers"). The `Assist` exemption and the target check (untargetable body types, beyond the clip plane) are in batch 4.
- Cross-zone barter: BARTER_TRANSACTION is recorded on the buyer's zone when it commits, on the seller's zone when the sale is paid ("Successful Barter Transaction") and when the escrow is returned ("Failed Barter Transaction"; it has no buyer name or price because the buyer's zone never answered). Not ported: the in-zone "significant failure" rollback of upstream (this port never rolls a sale back after the items moved: the buyer's zone commits before the seller's zone settles).
- Telnet console: czcast, czmove, wwcast, wwmove, wwmarquee, reloadzonequests, zonebootup, zonelock (list; lock and unlock for status 101 and up) and api (get_zone_list, get_server_counts, lock_status, get_reload_types, reload). Fixed vs C++ (memory safety): upstream's `czmove` writes `std::string` members into a raw packet buffer that was never constructed; here it is the fixed layout the zones read. The JSON of `api` is indented as jsoncpp does but is not byte for byte the same (`get_client_list`, `get_database_schema` and `get_guild_details` are in batch 4).

**Batch 4 (2026-12-03): the leftovers.** Telnet `api get_client_list` (`full` adds the long row), `get_database_schema` (the table lists of `database_schema.h`, generated into `crates/world/src/schema_tables.rs`; bot and mercenary tables left out) and `get_guild_details` (world keeps only the guild name, tribute and online members, so the row has just those). Cheat manager: the `Assist` exemption (`/assist` that names a target, and group assist) and `Server::target_hack_check` for `OP_TargetMouse` (an untargetable body type, or a mob beyond the zone clip plane, drops the target and records POSSIBLE_HACK; a zone with a clip plane of 0 is not checked). POSSIBLE_HACK events added for: the banker checks of `OP_BankerChange` and `SwapItem`, `OP_MemorizeSpell` of an unscribed spell, `OP_Illusion` from a non GM, `OP_Disarm` with a foreign source, `OP_PickPocket` too soon or out of range, the two bazaar "not enough money" checks, the vendor buy quantity cheat, the instant camp, and `OP_SpawnAppearance` Size and Sneak without the skill. Not ported: knock back, Sense, the item-click cast-spell checks (clicks go through `OP_ItemVerifyRequest` here), the `<SoF`-only checks of `spells.cpp`, bank coin-move banker checks (bank coin moves are not ported).
- Bind arrival (fix): OP_ZonePlayerToBind carries the bind's x, y, z, heading for a death to the bind (it was zeros) and the respawn-from-hover packets use the struct's x, y, z order (they were y, x, z); ZonePC's `m_Position = bind` for GateToBindPoint/ZoneToBindPoint is done in `move_pc_mode`. Tests: a gate to another zone saves the exact bind coordinates and the zone-in spawns there (`itest_bind`).

#### Player state leftovers (W8, 2026-12-03)

**Hunger and thirst** (`food.rs`, `vitals.rs`, `spell_bonuses.rs`, `aa_bonuses.rs`): the client eats and drinks on its own (`OP_Consume`, ported earlier; there is no server side auto-eating). `Client::DoStaminaHungerUpdate` runs on the `consume_food_timer` (46 s, 92 s for a monk, times `100 + Metabolism` percent from the buffs, worn items and AAs; the timer follows the bonuses at the 6 s client tic, upstream sets it in `CalcBonuses`): both levels lose `Character:FoodLossPerUpdate` (three times on a horse), clamped to 0..6000, nothing for a GM and nothing in the Bazaar (the packet then says 6000); SE_Hunger 115 (Song of Sustenance) keeps both at 3500 or more; `OP_Stamina` goes out every time. `Client::IsStarved` (not a GM, `Character:EnableFoodRequirement` and `Character:EnableHungerPenalties` on, hunger or thirst 0) zeroes the hit point regen base and drops the sitting and meditation mana regen and the base endurance regen. SE_Metabolism 233 adds up in the spell, item and AA bonuses. Kept: `Hungry` / `Thirsty` (Lua) are unchanged; the hunger penalties rule is off by default as upstream.

**Controllable boats** (`client_process.rs`): `OP_ClientUpdate` with another spawn id that is a Boat (141) or Rowboat (502) NPC: the steerer's delta goes to the boat, the update with the boat's *old* position (built before the move, as upstream) goes to the clients within 300 of it except the steerer, then the boat is moved to the packet position (`GMMove`, saved as its guard spot, update to every client). A client with a `vehicle_id` sends its position as an offset: the boat's heading turns it (`fmod(heading * 360 / 512, 360)` degrees) and the boat's position is added, the heading too; a missing boat logs "Can't find boat for client position offset." and uses the raw position, a turning boat drops the update. The cheat manager sees the absolute position (upstream has no boat code in it). Fixed vs the earlier port: the boat races of `OP_BoardBoat` / `OP_ControlBoat` were 72 (Ship) and 73 / 502; upstream `IsControllableBoat` is Boat 141 and Rowboat 502.

**caster_requirement_id and the NPC cast checks** (`spell_restriction.rs`, `spells.rs`, `npc_spells.rs`): the spells column `field220` is `caster_requirement_id`; a client's cast is stopped (before the mana check) when the caster fails `PassCastRestriction(caster_requirement_id)`, with `SendCastRestrictionMessage` (generated from the C++ switch: the per id text, "Your spell is interrupted." / "Your combat ability is interrupted." for a discipline / "Your target does not meet the spell requirements." for the target, the plain default texts for ids without a case). An NPC's AI cast (`AIDoSpellCast`) and a script cast (`Mob:CastSpell`) go through the same two checks (`DoCastingChecksOnCaster` and `DoCastingChecksOnTarget`): a refused AI spell leaves the cast to the next spell of the list; only a client is told why. The AA cast (both the normal and the bard instant path), the item click and a script cast by a client run the same check as upstream's `DoCastingChecksOnCaster` callers; a discipline is cast through `OP_CastSpell` and gets it there. Not ported: bots.

- Arrival without floor (fix): `Client::SendMobPositions` was not ported. CompleteConnect sends every mob in the zone, the client itself included, an `OP_ClientUpdate` at zone-in; the RoF2 client treats a position in the initial spawn struct differently from a position update, and without that update it sends a spot in a wall or without floor to the safe point (the C++ client stays). Now `send_mob_positions` runs right after EVENT_ENTER_ZONE. The earlier note ("not a server bug") was wrong. Tests: the fake-client zone-in gets its own position update (`itest_client`); the diff_cpp harness takes `EQBOT_DIFF_POS=x,y,z` (start point) and `EQBOT_DIFF_ORDER=<dir>` (packet order dump, `EQBOT_DIFF_FULL` for whole bodies).

#### zone blocked spells (`crates/zone`: blocked_spells.rs) - upstream 1d9cb5c, live-tested 2026-12-03 (live 14: "You cannot cast that here." in the Plane of Sky, the GM flag bypasses)
Ported: `Zone::LoadZoneBlockedSpells` (`ZoneDatabase::LoadBlockedSpells`: the `blocked_spells` rows of the zone by `id`, with the content
filter, at boot and on `ServerReload` type 4), `Zone::IsSpellBlocked` (spell 0 blocks every spell, a row that names a spell is its exception
when 0 is there too, type 1 is zone wide, type 2 a region: the axis aligned box `location -/+ difference`), `Zone::GetSpellBlockedMessage`,
`Mob::DoCastingChecksZoneRestrictions` for a client's spell gem cast, item click and AA cast (an NPC bypasses it, as upstream): blocked
spells (the row's message in red), levitation effects (SE 57) where `canlevitate` is 0, detrimental spells in a no combat zone, day only and
night only spells (strings 208 and 209), outdoor only spells (234). A GM is told which restriction it bypassed (the first one that applies; the C++ goes on to tell of the later ones too) and the cast goes on. The checks run inside `caster_requirement_fails`, after the caster requirement.
Lua: `Zone:IsSpellBlocked(spell_id, x, y, z)` and `Zone:GetZoneTotalBlockedSpells()`. Tests: `blocked_spells_tests.rs` (the row logic,
the checks, an item click, a zone boot reading scratch rows). Kept C++ behaviour: the load runs only while the zone has no rows (so a
reload with rows present does nothing); `EQTime::IsDayTime` is `hour >= 5 || hour < 19`, true at every hour (a day only spell is never
refused, a night only spell is refused outside 19:00-4:59); a row with a type other than 1 or 2 never blocks and has no message; a
region row is tested with the caster's position; the message text of a matching row may be empty. Not ported: the GM bypass line is plain text
(`Spell name (#castspell id)`, no saylink), the SpellFinished-time checks (every upstream caller passes `check_on_casting` true); bard song twists and NPC casts are not checked here, the event `EVENT_SPELL_BLOCKED` (never raised upstream either).

### World CLI, content routing, LSPX, profanity, garbling, raid notes (WP-10, upstream 1d9cb5c)

- **World CLI** (`crates/world/src/cli.rs`, `cli_dump.rs`, `world/cli/*.cpp`): `rust-world <command> [arguments]` runs one command and exits, as
  `world.exe` does, in the current folder (`eqemu_config.json` there). Commands: `world:version`, `database:version`, `database:schema`
  (the table groups of `DatabaseSchema`, bot tables empty), `database:set-account-status {name} {status}`, `database:dump` (the options
  `--all --content-tables --login-tables --player-tables --state-tables --system-tables --static-instance-data --table-structure-only
  --table-lock --dump-path= --dump-output-to-console --drop-table-syntax-only`; runs `mysqldump` with a `login.my.cnf` it removes
  afterwards, files `backups/<db>-<date><groups>.sql`), `character:copy-character {source} {destination} {account}` (the same
  `eq_db_repos::copy_character` as `#copycharacter`), `etl:settings`, `db_version`, `--help` (the grouped menu) and the usage text of a command
  run without its arguments. JSON is written like jsoncpp's `operator<<` (tab indent, sorted keys, short arrays on one line).
  Not ported: `bots:*` and `mercs:*` (the features are not ported), the `test:*`
  developer harnesses, the bot and merc table groups of the dump (`--compress` is ported: see WP-10c). Differs: the first
  argument is a command only when it is one of these names (`rust-world C:\server` still means a server folder; upstream treats every
  argument with a `:` as a command and boots the world for an unknown one); `compile_date` and `compile_time` are empty.
- **World content routing** (`crates/world/src/content_route.rs`): `WorldContentService::FindZone` runs in `EnterWorld` over the character's zone: the
  first static global instance (`is_global = 1`, `never_expires = 1`) of the version of the zone that passes the expansion and content flags is
  logged as a remap. Kept C++ behavior: the C++ overwrites the instance id with the character's own right after, so the answer changes
  nothing but the log. The zone (`content.rs`) already routes zoning with the same rule.
- **Profanity, garbling and raid notes** (zone): `profanity.rs` loads `profanity_list` at zone boot and on `ServerOP_RefreshCensorship` (the
  world sends it to every zone after `#profanity`; the zone that ran the command reloads at once) and redacts whole words, case blind,
  with `*` in every chat channel but say (`ChannelMessageReceived`; texts under 3 or from 4096 bytes are left alone). A drunk
  character's chat (`intoxication > 0`, not a GM, not server wide OOC) is garbled with `intoxication / 3` percent (the book garbler of
  `Client::GarbleMessage`) and speaks the common tongue. Quest globals: `QGlobalPurge` runs at zone boot; `ServerOP_QGlobalUpdate/Delete` change nothing here by
  design (the upstream zone refreshes a cache; this zone reads the table on every call). Raid notes (`RaidCommandSetNote`, `ServerOP_RaidNote`,
  `SendRaidNotes` with the raid join): saved in `raid_members.note` (63 characters), announced to every zone, sent to the whole raid as
  `raidSetNote`. `ServerOP_SpawnPlayerCorpse` loads the `character_corpses` row and puts the corpse in the zone; `#corpse moveallgraveyard` and the instance
  shutdown send it for each moved corpse (`SendWorldSpawnPlayerCorpseInZone`).

### World, UCS, queryserv and loginserver leftovers (WP-10c, upstream 1d9cb5c)

The item list with weights is `gap_WP10c_20261204.md`.
- **Log outputs** (`crates/zone/src/log_relay.rs`, `crates/world/src/log_relay.rs`, `eq-log` `origination_zone`): the gmsay handler of the
  zone (`Zone::GMSayHookCallBackProcess`: a line `[Category] [function] text`, several lines as the first and `--- ` for the rest, `%` becomes `.`,
  4000 bytes at most, a message with `OP_SpecialMesg` is dropped; sent to every client of status 80 (`QuestTroupe`) and up, in the category's
  gmsay colour) and of world (`WorldBoot::GMSayHookCallBackProcessWorld`, only with `Logging:WorldGMSayLogging`, an emote to the GMs of every zone,
  its first of several lines is `  ---text`) are registered at boot. The Discord sink (`DiscordWebhookMessageHandler`: `[**Category**] **Zone** [**short_name**] ` or
  `[**Category**] **World** ` before the text, a SQL fence for `MySQLQuery`) goes to a webhook as `ServerOP_DiscordWebhookMessage` (zone: by way of
  world to UCS; world: to UCS). The hooks run on any thread, so they only queue the lines on the event channel of the zone or world; nothing
  logs from a hook. In `rust-server` the Discord handler is the world's (one per process); the zones register theirs only in a process of their own.
- **LFGuild** (`crates/zone/src/lfg.rs`): `ServerOP_LFGuildUpdate` (from queryserv by way of world) shows the guild's listing in the window of its
  members in the zone (`OP_LFGuild`, command 1; an unknown guild name changes nothing); at zone-in with `Guild:EnableLFGuild` the zone asks queryserv for the
  guild's listing (in a guild) and the player's (`SendGuildLFGuildStatus`, `SendLFGuildStatus`).
- **Loginserver command handler** (`crates/loginserver/src/cli.rs`): `rust-login [dir] <command> [arguments]` with `login-user:check-credentials`,
  `login-user:check-external-credentials`, `login-user:create {username} {password} [--email=]`, `login-user:update-credentials`,
  `web-api-token:create --read --write`, `web-api-token:list`, `world-admin:create {username} {password} {email}`, `world-admin:update` and
  `health:check-login`; `--help` prints the grouped menu and a command without its arguments prints its usage, as `EQEmuCommand` does. Kept C++
  behaviour: `web-api-token:create` needs `--read` and `--write` together (the C++ tests `!read || !write` and its message says "or both"); the token text pads a
  one digit byte on the right (`{:0<2x}`). Differs: a first argument is a command only when it names one; `health:check-login` probes the configured SoD
  port (the C++ has 5999 in the code). A missing `login_opcodes*.conf` is written with the defaults of `Check*OpcodeFile` (`default_opcodes.rs`).
- **`database:dump --compress`**: GNU tar (`.tar.gz`) else 7-Zip (the C++ names its 7z archive `.zip`) else a warning, then the `.sql` goes. Fixed vs C++ (data loss): when the tool fails
  the `.sql` stays (the C++ removes it whatever happened).
- **Telnet `api`** prints the JSON byte for byte as jsoncpp's `operator<<` (`crates/world/src/jsoncpp.rs`: tab indent, `"key" : value`, arrays of scalars on one
  line while they fit in 74 columns, `%.17g` doubles with `.0`, control characters as `\u00XX`, an object or array value on the line after its key (as jsoncpp does), a final newline and then the `\n\r` of `SendLine`; the CLI uses the same writer).
- **`#show proximity`** now marks the four corners of the target NPC's proximity box (`set_proximity` of the quest layer; node NPCs named `Proximity` at the NPC's z)
  and draws the box as a path.
- **Not a gap** (checked against 1d9cb5c): the `You told X ... is not contactable` echo of a telnet tell (the C++ sends it to a player named `*user`, so a console never
  sees it: kept); `SetMobTextureProfile` (`mob_texture_profile` is written and never read: nothing to port); legacy servertalk worlds, the queryserv ping timer and old-protocol detection
  (not in upstream); `ServerOP_DzCreated` and `DzGetBulkMemberStatuses` (world keeps no dynamic zone cache); `adventure_state.dat` (`AdventureManager::Save` writes it, nothing in 1d9cb5c reads it).
- Not live-tested: the Discord delivery of a log line (needs a webhook), the gmsay lines in a real client.

### Client message filters (`crates/zone/src/filtered_msgs.rs`, `Client::FilteredMessage*`, `Mob::CommonDamage`, `Mob::HealDamage`)

`Client::FilteredMessageCheck` (hide, mine only, group only), `FilteredMessageString`, `EntityList::FilteredMessageCloseString` and the
`QueuePacket` filter (a hidden type drops the packet) are ported with the `eqFilterType` indices the client sets with `OP_SetServerFilter`.
Used by: the `OP_Damage` of every hit (`CommonDamage`: the attacker, a pet's owner, the target and the clients near under "my misses",
"pet hits/misses", "others hit/miss", spell damage; the target is always told; spell hits reach `Range:SpellMessages`, melee
`Range:DamageMessages`), "X hit Y for N points of non-melee damage" (client casters, spell damage filter), the damage over time lines
(`YOUR_HIT_DOT`, `YOU_TAKE_DOT`, `OTHER_HIT_DOT`, DOT filter), the lines of `HealDamage` (heal over time under its filter, plain heals under the spell
damage filter, only for a heal above `Spells:HealAmountMessageFilterThreshold`; a heal without caster tells a client "You have been healed
for N points of damage."), the stun lines (stuns filter; the bash stun text now uses `Range:StunMessages`, it was a fixed 200) and the spell
crit blast line seen by others (spell crit filter). Kept C++ behavior: a group-only filter refuses only a client without a group (or raid with a
client sender); the damage packet filters look only at "hidden". Leftovers (WP-LE): `Client::MessageString` (with and without arguments) now also drops
a hidden damage shield (filter 18, `Chat::DamageShield` 329) or focus effect (filter 22, 333) line; the damage shield line "X was hit by non-melee for N
points of damage." goes to the shield's owner (a pet's owner under the spell damage filter), naming the mob that was hit (it was sent to the hit mob
before, with the owner's name: **fixed vs the old port, not a C++ quirk**); the damage shield packet itself is unfiltered, as upstream. The melee lines of
`Mob::DoAttack` and `Mob::TryCriticalHit` are sent (`filtered_msgs.rs::melee_hit_messages`, `Range:CriticalDamage`, melee crit filter 12): critical hit,
slay undead (male / female, the damage without the flat minimum), deadly strike, crippling blow plus the defender's "staggers" emote (`Range:Emote`, the
defender does not see it) and finishing blow (only the name), also for a pet's critical and the special attack path; "You strike through your
opponent's defenses!" (`Chat::StrikeThrough` 339, filter 26). Strike through (item, spell and AA bonus) now also works: an avoided main hand swing
rolls it and still rolls to hit (`DamageHitInfo::main_attack` / `strike_through`; special attacks, riposte swings of other callers are untouched, as
`DoMeleeSkillAttackDmg` has no such step). The Tiger Claw skill special case is ported (see "Engine pieces behind the leftovers"). Not ported: bot and merc forms.
The data bucket cache is not needed: the zone reads `data_buckets` on every call, so it never shows a stale value. Zone state saving is ported (see "zone state saving").

#### zone state saving
`zone_save_state.cpp` is ported as `crates/zone/src/zone_state.rs`, gated by `Zone:StateSavingOnShutdown` (default true, as upstream).
At `Zone::Shutdown` (idle sleep, `#zoneshutdown`, `ServerOP_ZoneShutdown`; not the process exit, which clears the flag first as main.cpp does)
`SaveZoneState` deletes the zone/instance rows of `zone_state_spawns`, then writes one row per spawn point (position, timers' parameters,
condition, enabled), the live NPC's hp/mana/endurance/grid/waypoint/loot/entity variables/buffs, one per dynamic NPC (quest and GM spawns:
no spawn group, npc id >= 100 and not 500, no aura, swarm or pet), one per NPC corpse (loot, remaining decay) and one `is_zone` row of the zone
variables; an all-zero state is not stored. At boot the zone variables are read before the scripts load, and `PopulateZoneSpawnList` restores the
state instead of the normal load when rows exist and are valid (an invalid state is deleted): spawn points keep their respawn timers
(`respawn_times`), a live NPC comes back as its saved type at its saved place with its saved hp, mana, loot, buffs and variables, points added to
`spawn2` after the save are added, dynamic NPCs and corpses are rebuilt. `Zone::Repop` (`#repop`, `eq.repop_zone`) clears the state. World boot purges
all-zero states and states older than `Zone:StateSaveClearDays`. A restored NPC is protected for 10 s (`resumed_from_suspend`: it cannot be killed,
its loot table is not rolled again).
Kept C++ behavior: the rows are deleted before the validity check (a zone with only zero state loses its old state); the corpse rows lose item charges;
spawn point NPC variables are restored even when `Zone:StateSaveEntityVariables` is off (the rule only gates dynamic NPCs); buffs fill slots from 0 whatever
slot they sat in; a restored NPC that took zero hp gets full hp. Differences: the buff JSON keeps the C++ keys but this zone's buff rows have no
root break chance, viral timer or client flags (written as 0/false); the corpses are rebuilt directly, the C++ spawns the NPC and kills it
(no quest events, nothing observable). Guard the C++ lacks: for each NPC a `unique_spawn` made at this boot before the saved dynamic NPCs are restored (`script_init.lua`, an encounter's load, or the zone controller's events during the spawns), one saved dynamic NPC of its type is not restored (the scripts load before the state is read, zone.cpp:1181 and :1192, so the C++ gains one more, with its loot, at every restart). The new one is kept: the skipped one's hp, loot, place, buffs and variables are dropped. A plain `spawn2` there adds one per restart as upstream. The quest `spawn2` and `unique_spawn` of a script whose NPC is still protected spawn nothing and return no NPC, and `NPC:IsResumedFromZoneSuspend` answers the real flag. `rust-zone tests:zone-state` (`zone_state_cli.rs`) boots soldungb and checks the cycle against the database (a repop leaves no state, a shutdown saves it, a boot restores the NPCs of every spawn point and the zone variable); it writes that zone's state rows, so run it on a test server only. Not ported from the C++ harness: the seeded loot table, the respawn timer roll forward and the kill-10 steps (the zone has no clock to roll; `itest_zone_state.rs` covers loot, corpses and dynamic NPCs).

### Class and AA effect consumers, WP-13 (`feat/effect-consumers`)

Each id was checked against upstream 1d9cb5c (`bonuses.cpp` and the place that reads the field). Weights and the list are in `gap_WP13_20261203.md` of the work notes.
Ported: `RaiseSkillCap` 247 and `SecondaryForte` 248 (max skill), `MasteryofPast` 265 (a spell of a lower class level than the bonus never fizzles, `passes_fizzle`), `TrapCircumvention` 245 (fail rate of a failed disarm, 25 less the bonus), `ReduceFallDamage` 228 (`OP_EnvDamage` falls, unsigned math as C++).
**Movement speed stacking:** `buffs.speed` is now `spellbonuses.movementspeed`: the SE 3 values of all buffs (and `npc_spells_effects`) add up as in `CalcSpellBonuses` (`+=`), instead of the old "worst snare, else best haste". With `Spells:SnareOverridesSpeedBonuses` a negative SE 272 (CastingLevel2) replaces what the buffs before it in slot order added (C++ `=`). The run speed formula (snare below zero wins, else the larger of buffs and the AA bonus, the -85 floor, the run speed cap) was already C++'s. Kept: NPCs still move by `100 + speed` percent (the C++ NPC branch of `_GetRunSpeed` is a different formula and is not ported).
Checked and already handled (the ledger scan cannot see them): 311, 148/149, 339, 167, 398 (focus tables and buff stacking).
Slice 2: `DoubleSpecialAttack` 283 (Technique of Master Wu: extra monk special attacks, a quarter of the chance each time, `Combat:ClassicMasterWu` picks a random monk skill; the monk-only branch, as C++ `DoClassAttacks`; the bard/rogue/ranger uses of the field exist only in `bot.cpp`; upstream's zone code reads it in the two monk places, both ported, so nothing is left outside bots), `NoBreakAESneak` 325 with `Client::BreakSneakWhenCastOn` (a hostile spell on a hidden player sends `OP_CancelSneakHide` unless the spell is aimed at the caster's target or the bonus rolls; `Spells:BreakSneakWhenCastOn` scales it for a resisted spell), `ChannelChanceSpells` 235 and `ChannelChanceItems` 344 (concentration roll of a cast).
Slice 3: `ImprovedTaunt` 444 (the aggro scan pass, which re-picks the hate top, first locks an NPC under the effect on the caster of the buff when it is at or below the max level, and fades the buff when the caster is gone, as `Mob::ImprovedTaunt()`; the hate scale of the other players is applied in the melee and spell `AddToHateList` paths only, not in the other direct hate adds), `IncreaseExtTargetWindow` 426 (`5 + aabonuses.extra_xtargets`, re-read on zone-in, AA purchase and reset), `IncreaseChanceMemwipe` 242 with `GetMemoryBlurChance` (charisma, level and the base chance of SE 63; the Succor/Evac part of the C++ and the mez blur are not separate here), `SkillAttackProc` 288 (`TryCastOnSkillUse` after special attacks, melee skill attacks, archery and throwing, and the melee spell proc path; buff effect: chance per 1000, skill = limit value, spell = max value; AA: the rank's spell), `UnfailingDivinity` 277 (the extra death save chance set when the death save buff lands), `ExtendedShielding` 230, `ReclaimPet` 68 with `ImprovedReclaimEnergy` 241.
Nothing to port (upstream has no reader or leaves it to the client): `ShadowStepDirectional` 379, `NimbleEvasion` 285, `SpellSlotIncrease` 326, `PotionBeltSlots` 362, `BandolierSlots` 363, `TwoHandBash` 226, `PetDiscipline` 257, `ReduceApplyPoisonTime` 234. (This list also named 117, 270, 237 and 372; the final pass below found their readers and ported them. It also found that `LimitCombatSkills` 311 was not handled, contrary to the line above.)
Slice 4: `Instant_Mana_Pct` 522 / `Instant_Endurance_Pct` 523 (ten thousandths of the maximum, capped by the max value) and the tick of `Duration_HP_Pct` 524 / `Duration_Mana_Pct` 525 / `Duration_Endurance_Pct` 526 (percent); `SecondaryDmgInc` 249 (Sinister Strikes: the offhand weapon damage bonus, `Skills:UseAltSinisterStrikeFormula`); `ShroudofStealth` 256 (an improved hide that only `see_improved_hide` NPCs see through; the fading memories escape (SE 194) leaves the client improved hidden when it has the shroud: ported, WP-LE); `PC_Pet_AE_Rampage` 465 and `PC_Pet_Flurry_Chance` 466 (the pet's own buffs: the C++ calls `Rampage`, not the area rampage, for the 465 chance; kept), `Pet_Add_Atk` 494 (read into the pet's owner bonus; the formulas only use it for clients, as `IsOfClientBotMerc()` in C++, so it has no effect on an NPC pet: kept); the position mods and amounts 503 to 506 (`GetMeleeDmgPositionMod`, `GetPositionalDmgAmt`, `GetPositionalDmgTaken` and `...Amt`, behind or front of the attacker; item bonuses are not computed); `Critical*Decay` 433 to 435 (`GetDecayEffectValue`, an `int8` as in C++); `Shield_Target` 463 (`DoShieldDamageOnShielderSpellEffect`, no self cast; the C++ gives the shielder `100 - percent` of the hit: kept); `Trigger_Spell_Non_Item` 475; `Hatelist_To_Top_Index` 477 / `Tail_Index` 478 (the NPC's rampage list, over every NPC of the zone instead of the close mob list); `Health_Transfer` 509 (the target part, and the caster's cost at the end of `spell_finished`); `AlterNPCLevel` 107 (the NPC's level until the buff fades).
Already done before this work (the ledger scan only reads numeric arms): `TwinCastBlocker` 39 (in the focus code). `FactionModPct` 458 has no reader upstream either.
Slice 5: `IllusionOther` 202 (Project Illusion: the effect sets the flag and says so; the next illusion spell, a self spell with SE 58, aimed at a player of a group or raid becomes a group and pets cast with range 100; a single target cast clears the flag, the group form does not, as the C++) and `Weapon_Stance` 476 (`ApplyWeaponsStance` for the buff and AA kinds: the stance buff of the wielded setup, two hander, shield or dual wield, is cast on the client and the others come off on each equipment move and at zone-in; the stance buff fades with its parent buff; the AA hotkey enables or disables it; the higher spell `rank` wins among several; item worn effects are not computed in this port, and the dual wield test is "a weapon in each hand" where the C++ flag is set by the equip code).
**Fixed while doing this:** the effect dispatch of `land_spell` walks only a list of effect ids, so the instant effects of slices 3 and 4 (68, 475, 477, 478, 509, 522, 523) would never have run in play (their tests called the functions directly); they are in the list now and `the_new_instant_effects_run_when_a_spell_lands` goes through `land_spell`.
**Dispatch audit (WP-13, last pass):** every effect id with a handler in the zone was checked against the lists that gate it. Found and fixed: (1) the `land_spell` effect list lacked 389 and 390 (the focus timer refresh and lockout effects, handled and tested only by direct call) and my own 68, 202, 475, 476, 477, 478, 509, 522, 523; (2) the buff bonus walk (`spell_bonuses::handles`) lacked 118 Amplification, 179 AllInstrumentMod, 250 SpellProcChance, 261 SongModCap, 266, 498 and 499 (the extra attack chances) and 324 HP to mana conversion, so a buff carrying them never reached the bonuses (the test `every_effect_the_bonus_table_applies_is_walked` now fails for any new id missing there); (3) the buff tic walk skipped 334 BardAEDot (a bard AE damage song as a buff never ticked) and 63 WipeHateList (the tic of a non mesmerize buff): both tic now. The effect ids of the AA table (`apply_aa_bonus`), the focus kinds and the fade handlers have no list of their own. Each family has a test that goes through `land_spell` or the tic.
**Item worn effects (checked against `AddItemBonuses` / `AdditiveWornBonuses`, WP-13 last item):** the worn effect (`Worn.Effect` of `ItemEffectWorn`, with its `Worn.Level` as the caster level) of every equipped item and augment, with the equip, race, class and required level checks and the `Spells:AdditiveBonusWornType` rule, was already folded into the item bonuses (`refresh_worn_fx`, 3c540277), but only at the next cast: an equipped item showed its effect late. Now it is recalculated at every equipment change (`equipment_changed`: a move, a delete), at zone-in, at every buff tic and at every cast. New: the spell of an `ItemEffectFocus` item (`Focus.Effect`, type 6) applies its non-focus effects as item bonuses (the focus part stays in the focus code), and the class and AA consumers of this work (`bonus_sum_limit`, `bonus_max`, `bonus_max_limit`) now add the item part (`itembonuses`) like C++, not only AA and buffs. The item bonuses of an NPC are in "Rule-backed features" below; the `UseAdditiveFocusFromWornSlot*` foci were done before.

### Spell effect completeness, final pass (WP-16, `feat/effects-final`)

Every `SpellEffect` id upstream 1d9cb5c handles (the `SpellEffect`, `DoBuffTic`, `BuffFadeBySlot`, `CalcFocusEffect` / `CalcAAFocus` switches, `ApplySpellsBonuses` / `ApplyAABonuses` / `AddItemBonuses` and the places that read the stored `spellbonuses` / `aabonuses` / `itembonuses` field) was compared with the zone; the per id list is `gap_effects_final_20261204.md` of the work notes. The ledger now reads 0 missing: the 65 ids the scan could not see are either in `evidence.tsv` with the place that handles them (the focus tables, buff stacking) or excluded with the reason (upstream only `break`s, or stores a bonus nothing reads).
Ported in this pass (each has a unit test): `CastingLevel` 112 (`adjusted_casting_skill` of the item, spell and AA bonuses raises the casting skill in `passes_fizzle`, both the legacy and the current fizzle formula), `MagicWeapon` 117 (a weapon counts as magical against "immune except magical" NPCs, in the melee path and in `GetWeaponDamage`), `Screech` 123 (a Screech 1 buff refuses a Screech -1 spell in the stacking check, with the "Your immunity buff protected you" message), `PersistantCasting` 229 (`Mob::Stun`: a stun breaks an interruptible cast unless `random(0,99) <= persistent casting`; the stun of a spell now respects `uninterruptible`), `BardSongRange` 270 (`GetAOERange`: the area range, else the range, else 10, widened by the percent for a beneficial bard song, used by the AE target scan, mass group buff and `CastGroupSpell`; the range focus of `GetActSpellRange` applies), `GivePetGroupTarget` 237 (Pet Affinity: **fixed against the old zone, which put every group buff on the pets of all members**; now `GROUP_BUFF_PETS` as upstream: only the pet of a member with the bonus, and not a charmed one), `GrantForage` 372 (the AA raises the Forage skill cap; a client without the skill gets Forage 1 when the AA is bought, as the C++ does when it applies the bonus; a character who already owned the AA before this change is not given it until the next purchase), `LimitCombatSkills` 311 (a focus limit: 0 keeps disciplines and procs out, 1 as the C++ tests it, `!IsCombatSkill || !IsCombatProc`; `Mob::IsCombatProc` from the proc lists of buffs, AAs and an NPC's innate procs, off with `Spells:FocusCombatProcs`), and `Familiar` 108 fading (the familiar the spell made goes away).
Kept as upstream: SE 311 with a base value of 1 almost never passes (the C++ condition), `SympatheticProc` 383 cannot fire.

### Rules read by name (WP-14, 2026-12-03)

Of the 193 rules the ledger listed as `missing` at the start of WP-14, 28 are not read by any upstream code and 165 are. The per-rule table
(upstream call site, Rust status) is kept with the work notes; the result of the first pass: eight rules read like upstream. The rule-backed
features below (the list that follows it) read about 87 more, and the ledger now lists 106 `missing` (2026-12-04).

Now read: `Combat:NPCAttackMagicLevel` (an NPC at or above the level hurts a "melee immune except magical" target, as
`Mob::GetWeaponDamage(ItemData*)` does; the pet/`PetAttackMagicLevel` branch stays), `Character:GroupInvitesRequireTarget` (the invite goes
to the target, "You must target a player first..." without one; the C++ also lets a bot target through, not ported) and
`Character:OnInviteReceiveAlreadyinGroupMessage`, `TaskSystem:RecordCompletedTasks` (loading, saving, completing a task and the
repeatable check were hard-coded on) and `TaskSystem:RecordCompletedOptionalActivities` (the zone-tick save was hard-coded off),
`TaskSystem:MaxUpdateMessages` (a task update sends the "task updated" message once per counted step, up to the rule; shared tasks send none per step, as `UpdateTaskActivity`: nothing left to port) and `TaskSystem:UpdateOneElementPerTask` (default on: one element per task per event, as `ClientTaskState::UpdateTasks`), `Skills:TrackingAutoRefreshSkillUps` (a tracking client that moves raises Tracking with a 70% roll, `CheckIncreaseSkill(..., -20)`).

Already read through a built name: the 15 `Character:<Class>TrackingDistanceMultiplier` rules (the ledger's name test misses them).

Still not read (ledger `rules.tsv`, 106 `missing`; the 15 `Character:<Class>TrackingDistanceMultiplier` rules are in that count although they are read through a built name): `QueryServ:PlayerLog*` (19; the zone and world read the event settings from `player_event_log_settings` instead), `Character:` 27 (the 15 tracking multipliers, `EnableBardMelody`, `EmptyCorpseDecayTime`, `EnableXTargetting`, `MarqueeHPUpdates`, `SkillCapMaxLevel`, `UseNewStatsWindow`, the per-character level rules), `Spells:` 19 (`EnableSpellGlobals`, `EnableSpellBuckets`, `AvgSpellProcsPerMinute`, `NPCInnateProcOverride`, `OldRainTargets`, `AllowDoubleInvis`, `InvisRequiresGroup`, `UseItemCastMessage`, `ResurrectionEffectBlock`, `HOTBonusHealingSplitOverDuration`, the NPC song, disc and total slot rules and others), `Combat:` 5 (`UseIntervalAC`, `ProjectileDmgOnImpact`, `BackstabIgnoresElemental`, `RogueBackstabHasteCorrection`, `MaximumLevelStunsCripplingBlow`), `Zone:` 4 (the zone controller and the bot and merc cross zone rules), `NPC:` 4, `TaskSystem:` 3, `Aggro:` 3, ten more groups of one or two rules and 12 single rules. Kept C++ quirk:
`GM:MinStatusToSummonItem` is only read inside commented-out upstream code.

#### Rules the user's server sets away from the default (WP-L2 part 2, 2026-12-04)
The 14 rules the target server sets to a non-default value that nothing read (`gap_rules_nondefault_20261204.md`); tests in
`nondefault_rules_tests.rs` run each with the default and with the server's value.
- `Spells:UseItemCastMessage`: an item cast says "Your <item> begins to glow." (`BEGINS_TO_GLOW`, Chat::FocusEffect) to the caster.
- `Client:UseLiveBlockedMessage`: a client caster that is not a bard is told "Your <spell> did not take hold on <target>. (Blocked by <spell>.)".
- `Spells:HOTBonusHealingSplitOverDuration`: the item heal amount a HoT tick carries is split over the HoT's ticks (`GetActSpellHealing`).
- `Spells:AlwaysSendTargetsBuffs` and the target window (`target_buffs.rs`): the buffs of the target go to a client as it targets
  (`OP_TargetMouse`) and again at every change of the buffs (`QueueClientsByTarget`), for a player or a player's pet that is not in PVP,
  for an NPC when the client is a GM, the rule is on, or the group or raid has Inspect Buffs. Before this a client saw only its own buffs.
  Not ported: bots and mercenaries; the pet buff window beyond the owner's.
- `Spells:MaxSongSlotsNPC`, `MaxDiscSlotsNPC`, `MaxTotalSlotsNPC`: read (`NpcSlots`); C++ puts an NPC's buffs, songs and discs in slots
  `0..MaxBuffSlotsNPC`, so only the array size matters. Fixed vs C++: buff slots above the total are held to it (C++ writes past the array).
- `Pathing:MaxNavmeshNodes`: given to the navmesh pathfinder at zone boot (it was a fixed 1024; the upstream default is 4092).
- `Character:PerCharacterBucketMaxLevel`: the bucket `CharMaxLevel` of the character is read at zone entry (`Client::client_max_level`)
  and replaces `MaxExpLevel` / `MaxLevel` as the cap of `SetEXP`. Not ported: `PerCharacterQglobalMaxLevel` (no qglobals) and the
  Lua `Get/SetClientMaxLevel`.
- `Character:SkillCapMaxLevel`: C++ reads it in the initializer of a global, before the rules load, so it is always 75 whatever the
  server sets (kept; the server's -1 changes nothing). A level above the class's last `skill_caps` row takes that row (`CombatData::cap`).
- `Bazaar:UseAlternateBazaarSearch`: a search by trader id, a search from outside the bazaar or of another shard names the trader by
  `TRADER_CONVERT_ID + instance`; the bulk trader list holds the traders of this instance and a "Bazaar Shard n" pseudo trader per other shard
  (shards: instance 0 and the `instance_list` rows of zone 151); `OP_TraderBuy` and the inspect turn the pseudo id back into the
  character that has the serial number; `ServerOP_TraderMessaging` reaches only the clients of that shard. Fixed vs C++: the serial number
  is a number in the SQL, not text. Also fixed: with the rule off the bulk list takes no instance filter (C++), it filtered by instance.
- `Bazaar:MaxSearchResults`: read only by the Titanium and UF decoders upstream (excluded with the other client versions).
- `Zone:UseZoneController`: the server's `false` is what Rust does (no controller NPC); with `true` the controller and its event dispatch are
  still not ported (needs a design decision: size L).
- `Character:EmptyCorpseDecayTime`: no upstream reader (dead rule).

#### The rest of the unread rules (WP-L2 part 3, 2026-12-04)
The ledger lists 53 rules `missing` at the start of this part; the ports, the exclusions and what is left:
- Ported with tests (`nondefault_rules_tests.rs`): `Character:PerCharacterQglobalMaxLevel` (the quest global `CharMaxLevel`, wins over the bucket rule),
  `Character:EnableXTargetting` (off: no extended target slots), `Character:MarqueeHPUpdates` ("Health: n%%" marquee on an HP change; the C++ leaves the
  doubled percent sign in the text: kept), `Spells:CazicTouchTargetsPetOwner` (spells 982 and 2859 aimed at a pet go to its owner),
  `Spells:TargetsTargetRequiresCombatRange`, `Spells:AllowDoubleInvis` (off: ALREADY_INVIS to the target), `Spells:InvisRequiresGroup`
  (TARGET_GROUP_MEMBER), `Spells:ResurrectionEffectBlock` (default 2: a buff does not stack-fight the resurrection sickness, 1: it is refused),
  `Spells:NPCInnateProcOverride` (an NPC's innate melee proc goes to the target; the beneficial-proc test used target type 13 for
  ST_TargetsTarget, upstream's is 46: fixed), `Combat:RogueBackstabHasteCorrection`, `TaskSystem:ExpRewardsIgnoreLevelBasedEXPMods` (with the negative
  task experience reward, a percent of a level: `AddLevelBasedExp`, now through `SetEXP` with the zone's `level_exp_mod` and `FinalExpMultiplier`),
  `DynamicZone:WorldProcessRate` (the world's dynamic zone timer).
- Excluded in the ledger with a reason: bots and mercenaries (`Aggro:AggroBotPets`, `Zone:AllowCrossZoneSpellsOnBots`, `...OnMercs`,
  `Command:MaxHelpLineLength`), other client versions (`Spells:FRProjectileItem_Titanium`, `World:TitaniumStartZoneID`), the three developer visual debug rules,
  the MQGhost detector rules (not armed, see `cheat_manager.rs`), `Analytics:CrashReporting`, `GM:MinStatusToSummonItem` (commented-out upstream code),
  `Range:SpellParticles` (no client caller), `Character:BaseHPRegenBonusRaces` (only `LevelRegen`, shown by the web API and the stats window).
- Ported afterwards (same tests file): `Combat:ProjectileDmgOnImpact` (upstream's default is on: an arrow, a thrown item or an NPC's ranged shot flies at the target
  for 1200 ms plus 10 * distance / speed and the damage is done when it arrives, `TryProjectileAttack` / `ProjectileAttack`, sharing the slots of the spell
  bolts; ten shots in the air at most), `Spells:FixBeaconHeading`, `Spells:AllowItemTGB` (with the target group buff of `Character:EnableTGB` a lasting beneficial
  group spell takes the target's group; a pet target of a spell that spares pets stops the cast, without the NO_CAST_ON_PET text),
  `Chat:QuestDialogueUsesDialogueWindow` (`Mob:Say` and `Mob:Message` of a script become dialogue windows; not `QuestSay`),
  `Character:HeroicStatsUseDataBucketsToScale` (the 20 `H...-...` buckets of the character are read at zone entry, so a change takes effect at the next zone
  entry; the melee damage and ranged damage parts are not ported, their consumers are not), and the zone controller (`Zone:UseZoneController`, upstream's default
  is on, and `Zone:EnableZoneControllerGlobals`): an invisible untargetable NPC of type 10 spawns in every zone and its `zone_controller.lua` hears `event_spawn_zone`,
  `event_despawn_zone`, `event_death_zone` and `event_loot_zone` (a non-zero return stops the loot) about every NPC. Known differences: quest globals are read from
  the table whatever `EnableZoneControllerGlobals` says; the killed NPC of `event_death_zone` is only valid while it is in the zone list.
- `Character:UseNewStatsWindow` and `Character:BaseHPRegenBonusRaces` (`stats_window.rs`): `Mob::SendStatsWindow` for a player: the popup of the stats button
  (`POPUPID_UPDATE_SHOWSTATSWINDOW`, its Update button sends it again) and `#showstats` / `#mystats` / `#show stats` on a player show the table report (race, class,
  level, runes, health, mana, endurance, to hit, offense, mitigation AC, defense, run speed, haste, regen with `Client::LevelRegen` as the base health regen, stats and
  resists with their heroic parts, the capped item mods, heal amount, spell damage, damage shield, clairvoyance, bard mods, skill mods and skill damage); with the rule
  off, or a text of 4096 characters or more, the chat form, then the base race line and for a GM the ids. The item faction bonuses
  (the best raise or cut per faction of the worn items; a cut prints both signs, "--5", as the C++ does) and the fly mode name are in; a client's texture is
  0xFF (no illusion textures are kept for a client); bots do not exist.
- Lua, the Mob reads (`quest_mob_reads.rs`, split with the Client, Zones and EntityList work of 147): `GetSkillDmgAmt`, `GetMeleeDamageMod_SE`,
  `GetMeleeMinDamageMod_SE`, `GetSkillDmgTaken`, `GetModSkillDmgTaken`, `GetCasterLevel`, `GetSpecializeSkillValue`, `GetHandToHandDamage` / `Delay`,
  `GetItemHPBonuses`, `GetSpellHPBonuses`, `IsAlwaysAggro`, `IsControllableBoat`, `IsHorse`, `IsPetOwnerNPC`, `IsPetOwnerOfClientBot`, `HasSpellEffect`,
  `HasProcs`, `CanThisClassDualWield`, `CanClassEquipItem`, `CanRaceEquipItem`, `GetAllowBeneficial` / `SetAllowBeneficial`, `GetReverseFactionCon`,
  `IsEliteMaterialItem`, `GetHerosForgeModel`, `NPC:CheckNPCFactionAlly`, `MessageString` / `Message_StringID`, `SetFlurryChance`; the nine bot hate list and bot
  area calls are excluded (S1). Still missing in this group: the reads that roll the zone's random numbers (`GetActSpellDamage`, `GetActDoTDamage`,
  `GetActSpellHealing`, `GetActReflectedSpellDamage`, `GetActSpellCost`, `GetDamageAmount`, `ResistSpell`, `IsImmuneToSpell`, `CheckAggroAmount`,
  `CheckHealAggroAmount`: the script host reads the zone without changing it), and the movement, appearance and pet calls.
- The heroic melee damage (STR) and ranged damage (DEX) of items now add to a client's hit (`Mob::CommonOutgoingHitSuccess`), with the data bucket parts.

#### Rule-backed features (WP-14 part 2, 2026-12-04)

- Area spell target caps (`EntityList::AESpell`): `Spells:TargetedAOEMaxTargets` (default 4: a player's detrimental targeted AE except Lull and Mez),
  `Spells:PointBlankAOEMaxTargets`, `Spells:DefaultAOEMaxTargets`, the spell's own `aemaxtargets` first; 0 is no cap. Only AE caster/AE target spells are capped
  by these (group, cone and beam keep the old `aemaxtargets` cut). AE duration spells (`IsAEDurationSpell`: `AEDuration` of 2500 ms or more on an AE target, undead AE, point blank AE or ring spell: the rains and storms, 467 spells in the local table) are now cast in waves (`crates/zone/src/beacons.rs`, WP-LE): the cast makes a beacon at the target (the caster for a point blank spell) that casts the spell every 2.5 s for `AEDuration`, sharing 4 targets (or the spell's `aemaxtargets`) over all its waves; `Spells:OldRainTargets` gives each wave the usual cap instead. An NPC's rain makes a beacon too. The ring spell's ground location is ported in WP-LE2. Not ported: `CalcSpellPowerDistanceMod` on a wave.
- `Spells:AlwaysStackSpells` (`Mob::CheckStackConflict`): a listed spell id stacks with every other one.
- NPC hit point regeneration (`NPC::Process`): every NPC, not only pets, regenerates `hp_regen_rate` plus buff `HPRegen` on the 6 s tick (sitting +3, pets
  out of combat +level/5), `hp_regen_per_second` every second, and `NPC:OOCRegen` (percent of the maximum, used when larger) out of combat. Not ported: item
  `HPRegen` of NPCs and the meditate mana term of `NPC:UseMeditateBasedManaRegen` are ported (see "Engine pieces behind the leftovers").
- Warrior and Berserker frenzy (`Client::Process`): `Combat:BerserkerFrenzyStart` / `End` set the client's berserk state (BERSERK_START / BERSERK_END to
  everyone within 200); the formulas already used the flag (to-hit bonus, crippling blow).
- Player corpse graveyard timer (`Corpse::Process`, `LoadPlayerCorpseDecayTime`): `Zone:GraveyardTimeMS` after death (less the time already spent for a loaded
  corpse, 3 s when none is left) the corpse moves to its zone's graveyard (`MovePlayerCorpseToGraveyard`: row, world spawn message, depop). Kept C++
  quirk: without a graveyard row the timer keeps running and moves nothing.

- Mounts (`horse.rs`): a mount buff restored at zone-in (`Client::CompleteConnect`) summons its horse again unless `Character:PreventMountsFromZoning` is on or the
  zone is indoors (then the buff fades); a rider that moves through water dismounts with `Character:DismountWater` (and the moving swimmer trains Swimming at
  -17, the C++ call). The horse is no pet of its rider (the C++ `Horse::owner` has no reader); `Mob::IsHorse` is kept: a mount is never a valid attack target (`IsAttackAllowed`, so no AE or melee hits it) and a zone depop or `#repop` skips it, as `EntityList::Depop`, which also skips the pets of players.
- A feared client (`client_fear.rs`) keeps its proximity events with `Character:ProcessFearedProximity`.
- `Skills:TrackingAutoRefreshSkillUps` also trains while moving: see above.
- Experience messages (`Client::SetEXP`): every gain (kills, group and raid shares, quest `AddEXP`) now sends its message: the stock "You gain experience!",
  party (group of two or more) or raid string, the hot zone wording, or with `Character:ShowExpValues` 1/2 the amount (and the percent of the level)
  as plain text; `AA:SoundForAAEarned` plays the AA sound when a point is earned. The resurrection gain ("You regain experience from resurrection."
  REZ_REGAIN, or the amount with `ShowExpValues`) and the loss line of a death ("You have lost experience.", with the amount and percent for
  `ShowExpValues` 1 and 2, yellow) are sent (`Server::send_exp_lost_message`, `add_resurrection_exp`). `QueryServ:PlayerLogAARate`: a gained AA point sends the
  `qs_player_aa_rate_hourly` upsert as `ServerOP_QSSendQuery` to world (`Server::qs_send_query`). **Kept C++ quirk:** the C++ world has no handler for
  `ServerOP_QSSendQuery`, so upstream drops the query too; only a world that relays it to queryserv records the row.
- Aggro: `Aggro:TunnelVisionAggroMod` (the TunnelVision ability scales hate for anyone but the current target, by its own percent or the rule) and
  `Aggro:InitialPetAggroBonus` (a charmed NPC's first hate) in both hate paths (swing and `npc_add_to_hate_list`); the initial bonus now joins the hate before
  Improved Taunt scales it, as in `Mob::AddToHateList`.
- `Character:UnmemSpellsOnDeath` (`Client::UnmemSpellAll` in `Client::Death`): the gems empty on death, the client is told only with `Character:RespawnFromHover`.

- Auto AFK and idle (`afk.rs`, `Character:EnableAutoAFK`, `SecondsBeforeIdle*Zone`, `SecondsBeforeAFK*Zone`, `AutoIdleFilterPackets`): `CheckAutoIdleAFK` on every position update, `SetAFK` ("You are now AFK." and the AFK appearance), the client's own /afk (appearance 24, 250 ms toggle timer), `ResetAFKTimer` on a spell cast (not a bard song in a zone without combat), a chat line that is not the automatic AFK reply, an item move and auto attack, `SyncWorldPositionsToClient` when idle ends, and the idle client's own `OP_ClientUpdate` queue filtered (`IsFilteredAFKPacket`). Traders, buyers and GMs do not go AFK, a GM in a combat zone does not go idle. Not ported: the C++ `ResetAFKTimer` calls of casting-from-item and the extended target window, and the idle client skipping the position broadcasts of others (only its own queue is filtered).
- Sneak pull (`NPC::AIYellForHelp`): with `Combat:EnableSneakPull` a sneaking attacker is heard by helpers only within the flat `Combat:SneakPullAssistRange`
  (kept C++ quirk: the range is not squared like the normal assist range, so it is far shorter than it reads) and not at all by a mob a client stands behind.
- Ranged and proc rules: `Combat:QuiverHasteCap` (a bow in the range slot takes the quiver haste, `Client::GetQuiverHaste`, but the shot delay never goes below the cap, default 1000 ms: kept C++ quirk, a bow faster than the cap is slowed to it), `Combat:MaxProcs` (the spell procs a mob holds, hard cap 11, an applied poison takes a slot; the proc lists are read off the buffs, so this cuts the list in buff order), `Combat:UseExtendedPoisonProcs` (a rogue's applied poison now procs: off, it fires once for sure off a one handed piercer and is used up; on, it stays and rolls its own chance). Nothing to port for NPCs (checked against 1d9cb5c, WP-LE): `POISON_PROC` (0xFFFE) is only ever passed by `Handle_OP_ApplyPoison` (a client), no spell, NPC or quest call carries it, so an NPC never holds a poison proc and a buff never has that base spell flag.
- Casting (`CastedSpellFinished`): a finished cast of a casting skill spell (Abjuration, Alteration, Conjuration, Divination, Evocation) trains that skill and Channeling (item clicks only with `Character:SkillUpFromItems`); `Character:PetsUseReagents` off lets a pet summon (SE_SummonPet, SE_NecPet) cast without its reagents. Not ported: bard song skill ups (`CheckSongSkillIncrease`), `CheckSpecializeIncrease`, the +5 channeling chance for regained concentration.
- Untargetable mobs: a mob of body type NoTarget (11) or NoTarget2 (60) can no longer be attacked or hit by spells (`IsAttackAllowed`, `SpellOnTarget`: "cannot hurt untargetable mobs"); with `Pets:UnTargetableSwarmPet` a swarm pet spawns as body type NoTarget but stays attackable and spellable (the swarm owner exception).
- Pet taunt (`NPC::DoClassAttacks`): a taunting pet with an owner (not a familiar or target lock pet) taunts a non-undead NPC within `Pets:PetTauntRange` every 5 s and tells its owner ("Taunting attacker, Master.").
- NPC item bonuses (`NPC::CalcBonuses`, `Mob::AddItemBonuses` for an NPC): what an NPC wears (loot, `equipment`) now gives item bonuses (stats, AC, ATK, haste, procs' effects read from the worn spell, and so on) when it is a pet or `NPC:UseItemBonusesForNonPets` (default on) is set; no equip, race, class or level checks and no caps (only clients, bots and mercs are capped), the recommended level scales a bonus down only with `Items:NPCUseRecommendedLevels`, a worn effect always counts, a focus item's effect only with `Spells:NPC_UseFocusFromItems`. The bonuses are cached per NPC and refreshed when its equipment, level or pet state changes. `NPC:UseBaneDamage` adds the weapon's bane damage (body type and race) to an NPC's melee base damage; kept: the `ElemDmgAmt` part (`ResistSpell`) of `NPC::Attack`, tribute and item faction bonuses are not ported for NPCs.
- Bard song skill-ups (`Client::CheckSongSkillIncrease`): casting a song trains Singing, or the instrument when the bard wears one that raises it and is trained in it ("Stick to singing until you learn to play this instrument." otherwise); kept C++ quirk: `CastedSpellFinished` calls it twice for a song that is not an item click, so the song trains twice.
- Backstab bane (`GetBaseSkillDamage`): a client's backstab with a one handed piercer adds the weapon's bane damage (body type and race) to the backstab base before the skill scaling, unless `Combat:BackstabIgnoresBane`; `Combat:BackstabIgnoresElemental` is still unread (the elemental part needs `ResistElementalWeaponDmg`, not ported).

### Lua names bound by W4g to W4i (2026-12-03 evening to 2026-12-04)

Sources: `gap_W4g_20261203.md`, `gap_W4h_20261203.md`; the ledger counts 4,186 of the 4,577 in-scope upstream names bound (91%) and 391 missing (2026-12-04).

- Lua (W4i batch 1, task sets): the `tasksets` table is read at task load (`TaskManager::LoadTaskSets`, ids 1..999, ordered by id then taskid, so a reload of the tasks reloads it); `eq.first_task_in_set` / `last_task_in_set` / `next_task_in_set` (no initiator needed), `enabled_task_count`, `active_tasks_in_set`, `completed_tasks_in_set` (-1 without the task system, an initiator or a set id inside 1..999), `eq.task_set_selector(set[, ignore_cooldown])` (a leading task id 0 in the set enables the whole set; a set holding a shared task goes whole to the shared selector; the offer rules are those of the quest selector), `eq.task_time_left`, `eq.uncomplete_task` and `Client:UncompleteTask` (deletes the `completed_tasks` row, answers whether it was held), `eq.are_tasks_completed` and `Client:AreTasksCompleted` (false without `TaskSystem:RecordCompletedTasks` or for an empty list). Kept as in the Rust quest selector: the request cooldown timer (`ignore_cooldown`) is accepted but not kept. Not ported: `Client:EndSharedTask` / `LockSharedTask`.
- Lua (W4i batch 2, key ring and cooldowns): `Client:GetKeyRing` (ascending item ids, as `KeyRingLoad`), `KeyRingList([client])` (the key names or, with `World:UseItemLinksForKeyRing`, links, in light blue; an item row that does not exist is skipped), `KeyRingRemove`, `KeyRingClear` (database-backed through `DataCall`, the zone keeps no list); `Client:GetItemCooldown`, `SetItemCooldown`, `ResetItemCooldown` (the character's item recast persistent timer and its `character_item_recast` row; the client gets the recast timer packet), `GetDisciplineTimer`, `ResetDisciplineTimer`, `ResetAllDisciplineTimers`, `ResetCastbarCooldownBySlot` / `ResetAllCastbarCooldowns` / `ResetCastbarCooldownBySpellID` (`quest_cooldowns.rs`). Not ported: the recast stamp of the copies of the item in the inventory is not rewritten and no item packet is sent (the client's own item window keeps its old stamp until the next item packet), the linked spell reuse timers of the castbar reset (the zone does not keep them), the `Added to keyring` message of `KeyRingAdd`. `Client:TrainDisc`, `UseDiscipline`, `GetLearnableDisciplines` stay missing.
- Lua (W4i batch 3, recipes, exp modifiers, PEQ zone flags): `eq.get_recipe_name`, `get_recipe_made_count` / `has_recipe_learned` (of the initiator), `Client:GetRecipeMadeCount` / `HasRecipeLearned`, `eq.get_recipe_{component,container,fail,salvage,success}_item_ids` and `get_recipe_{component,fail,salvage,success}_count` (an `int8` cast as upstream, -1 for a missing recipe or entry), `eq.enable_recipe` / `disable_recipe` (the UPDATE runs; **kept C++ quirk**: both answer false, the C++ `return RowsAffected() > 0` sits under `if (!Success())`). `character_exp_modifiers`: the character's (AA, exp) pair is read at zone-in (`Client::exp_mod`, `ZoneDatabase::LoadCharacterEXPModifier`), saved when the client is destroyed, and used by the kill/quest experience with `Character:EnableCharacterEXPMods` (`apply_exp`); `Client:Get/SetEXPModifier` and `Get/SetAAEXPModifier` (no argument: the loaded value, written to the row of this zone; zone id [, instance version]: the row, then the loaded value is read again), `Zones:Get/SetEXPModifier(client)`, `Get/Set*ByCharacterID` (loaded values; nothing for a character not in the zone), `eq.get/set_{,aa_}exp_modifier_by_char_id`. **Kept C++ quirks**: the row lookup orders by `zone_id` ascending (a zone 0 row beats the zone's own); `Zones:SetEXPModifier(client, v)` sets the AA modifier; the by-char-id setters write 1.0 for the other modifier of a character who is not in the zone; the disconnect save rewrites the row of the zone with the loaded pair. `Zone:LevelBasedEXPMods` (WP-LE): the `level_exp_mods` table is loaded at zone boot (only with the rule on, as `LoadLevelEXPMods`) and its entry for the client's level scales kill, group, raid and quest experience (`Zone::exp_zone`, the formulas already took it) and the experience lost on death (before `DeathKeepLevel`). **Kept C++ quirk:** a level without a row reads a zero `ExpMod`, so with the rule on that level loses nothing on death (the kill paths skip a zero entry). Not ported: `AddLevelBasedExp`'s own `ignore_mods` flag (quest percent experience always takes the level modifier). PEQ zone flags: `Client:HasPEQZoneFlag`, `GetPEQZoneFlags` (ascending), `SetPEQZoneFlag`, `ClearPEQZoneFlag`, `LoadPEQZoneFlags` (a no-op: the table is read each time, no per-client set is kept), `SendPEQZoneFlagInfo(to)` / `SendZoneFlagInfo(to)` (the `#show` code, to any client), `LoadZoneFlags`.
- Lua (W4i batch 4, small lookups and the account): `eq.get_item_comment` / `get_item_lore` (the C++ `INVALID ITEM ID IN GETITEM...` text for a missing item), `get_zone_id_by_long_name` / `get_zone_short_name_by_long_name` (first `zone` row with that long name by id; the C++ list order is the load order), `get_player_corpse_count_by_zone_id`, `get_currency_id` / `get_currency_item_id` (the `alternate_currency` rows, read each time), `get_inventory_slot_name` (possessions only), `get_zone_uptime`, `is_content_flag_enabled`, `is_disc_tome` (`IsDisciplineTome`), `count_item`, `is_summon_pet_spell`, `convert_money_to_string` (`Strings::Money`, commas); `Client:GetAccountFlag`, `GetAccountFlags` (sorted by flag, as the C++ map), `SetAccountFlag`, `ClearAccountFlag` (the `account_flags` table is the state, read each time: the C++ keeps a per-client map in step with it), `GetAccountAge`, `GetAutoLoginCharacterName` / `SetAutoLoginCharacterName([name])` and `eq.get/set_auto_login_character_name_by_account_id`.
- Lua (W4i batch 5, EVENT_LOOT_ADDED and the NPC focus): `event_loot_added` (`e.item`, `item_id`, `item_name`, `item_charges`, `augment_one`..`augment_six`) is raised for each item of an NPC's loot once the NPC is in the zone (the C++ raises it while the loot is rolled, before the NPC has an entity id: here just before EVENT_SPAWN) and for `NPC:AddItem`; the handler check is remembered per NPC type. `NPC:GetSpellFocusDMG` / `SetSpellFocusDMG` / `GetSpellFocusHeal` / `SetSpellFocusHeal` now change what an NPC caster does: `GetActSpellDamage`, `GetActDoTDamage` and `GetActReflectedSpellDamage` add the damage focus percent before the spell scale, `GetActSpellHealing` adds the heal focus and applies `healscale` (before this the heal scale was not applied at all). `NPC:GetScore` (`NPC::GetScore`, the integer division of the C++ kept). Not ported: `NPC:PickPocket`, `CheckNPCFactionAlly`, `DescribeSpecialAbilities`, `DisplayWaypointInfo`, `DoClassAttacks`, `RecalculateSkills`, `ReloadSpells` as Lua calls.

- Hate list ageing: `Aggro:NPCAggroMaxDistanceEnabled` (default on) gates the NPC's 6 s `hate_list_cleanup_timer` (hate older than 10 minutes, or a hater out of the zone's NPC aggro distance for two checks, is forgotten); when that empties the list the NPC's assist cap resets unless `Aggro:AllowTickPulling` (default off). Not ported: the same reset in `Mob::RemoveFromHateList`.
- Lua (W4i batch 6, Mob extras and the initiator's world calls): `Mob:GetRunspeed` (a client: `Client::GetRunspeed`; an NPC: its run speed), `GetWalkspeed` (NPC only; a client's is not computed, 0), `IsBerserk`, `IsTargeted` (true while a client has it targeted: the C++ counts the target commands), `SendWearChange(slot)` and `SetSlotTint(slot, r, g, b)` (clients and NPCs; the tint keeps the alpha byte when not black), `SetExtraHaste(haste[, save])` (clients: the haste, the `character_data` row unless `save` is false, the attack timers), `SetPetOrder` (a sit or feign remembers a follow or guard order) and `SetPetType` (an NPC pet's state). `eq.marquee` (to the initiator, three forms), `eq.zone` / `zone_group` / `zone_raid` (`MoveZone*` of the initiator, to the safe point), `eq.whisper` (`<name> whispers, '<text>'`, `Chat::EchoChat1`), `eq.rain` / `snow` / `set_sky` (the zone weather and `newzone_data.sky`, the packets to every client: `QueueClients(initiator, ..)` is not `ignore_sender`; the snow weather is stored as `weather + 1`, as upstream). Not ported: `IsHorse`, `HasProcs`, `GetCasterLevel`, `CloneAppearance`, `SetPet` / `RemovePet`, `eq.set_time`.

- Quest pause (`NPC::DoQuestPause`, before an NPC's say event): a walking NPC that does not hate the speaker stops for `NPC:SayPauseTimeInSec` seconds and faces the speaker; a standing one that is not sitting or dead faces the speaker; no NPC turns to a sneaking client, and an NPC whose base race is in `NPC:ExcludedFaceTargetRaces` never turns (`NPC::FacesTarget`). Not ported: the same pause for the emote hail and the Perl quest say.
- Karma (`KarmaUpdateTimer` of `Client::Process`): the account karma grows by one every `Chat:KarmaUpdateIntervalMS` (default 20 minutes) and is saved to `account.karma`.
- Lua (W4i batch 7, LDoN, AA and expedition lockouts of characters): `Client:AddLDoNWin` / `AddLDoNLoss` / `RemoveLDoNWin` / `RemoveLDoNLoss` (`UpdateLDoNWinLoss` and the stats row), `SetLDoNPoints` (the theme, the total and the update packet; no clamp, as the C++), `GetAAEXPPercentage`, `SetAAEXPPercentage` (the AA on / off line, clamped to 100, the AA stats and table), `RemoveAAPoints` (false without the points; EVENT_AA_LOSS), `TakePlatinum` (via `TakeMoneyFromPP`). Expedition lockouts of a character: `Client:AddExpeditionLockoutDuration`, `RemoveExpeditionLockout`, `RemoveAllExpeditionLockouts([expedition])`, `GetExpeditionLockouts([expedition])`, `GetLockoutExpeditionUUID` and `eq.add_expedition_lockout_by_char_id` / `add_expedition_lockout_all_clients` / `remove_expedition_lockout_by_char_id` / `remove_all_expedition_lockouts_by_char_id` / `get_expedition_lockout_by_char_id` / `get_expedition_lockouts_by_char_id`: the `character_expedition_lockouts` rows are the state (the zone keeps no per-client list, so there is no `ServerOP` to other zones; a client in this zone gets its lockout timers again). A duration change honors `Expedition:LockoutDurationMultiplier` and does not insert a lockout that is not there when it is negative. Not ported: `Client:CreateExpeditionFromTemplate`, `eq.get_expedition_*` of other kinds, `Expedition:Get/SetLootEvent*`.

- Task request cooldown (`Client::StartTaskRequestCooldownTimer`, `HasTaskRequestCooldownTimer`): accepting a task or showing a shared task selector starts the client's request timer for `TaskSystem:RequestCooldownTimerSeconds` (default 15; `OP_TaskRequestTimer` tells the client), and a task selector is refused with "you can't request another task for N minutes and S seconds" while it runs, unless the script says to ignore the cooldown; a GM has none and is told so.

#### Quest events never raised (WP-EV; `crates/zone`: death.rs, quest.rs, item_scripts.rs, merchant.rs, alt_currency.rs, augments.rs, gmcmd_rest26.rs, procs.rs, inventory.rs; `crates/eq-quest-lua`: lib.rs) - upstream 1d9cb5c, unit-tested

The night audit listed 22 events that the zone never raised. Raised now, at the point the C++ raises them, with the export fields of the `handle_*` functions of `lua_parser_events.cpp` (tests: `quest_events_raised.rs`, `augments.rs`, `procs.rs`, `alt_currency.rs`, `spell_effects.rs`, and one field test of every new table in `eq-quest-lua`):

- `EVENT_ATTACK` (`NPC::Damage`: the NPC's `attacked_timer`, 12 s, `CombatEventTimer_expire`; fires on a hit when none came in the last 12 s or since the spawn, `e.other` the attacker; gated by a script that mentions `event_attack`, the timer runs always) and `EVENT_AGGRO_SAY` (a client's say to the targeted NPC within `Range:Say` when the NPC is engaged: `e.message`, `e.language`; an engaged NPC gets it instead of `EVENT_SAY` and none of the hail follow-ups).
- `EVENT_ITEM_CLICK_CLIENT` / `EVENT_ITEM_CLICK_CAST_CLIENT` (the player script after the item's own event: `slot_id`, `item_id`, `item_name`, `spell_id`, `item`; for the cast form its answer replaces the item script's, so a non-zero answer stops the cast, as upstream).
- `EVENT_DESTROY_ITEM` and `EVENT_DESTROY_ITEM_CLIENT` (the item the client destroys on its cursor, and the lore duplicate `SendCursorBuffer` destroys; upstream's third site is the pre-RoF `SwapItem` path).
- `EVENT_WEAPON_PROC` (`Mob::ExecWeaponProc` of a client's weapon or augment proc: `e.target`, `e.spell`; non-zero stops the proc; the item is passed only by the two item proc callers, as upstream).
- `EVENT_AUGMENT_ITEM`, `EVENT_UNAUGMENT_ITEM`, `EVENT_AUGMENT_INSERT`, `EVENT_AUGMENT_REMOVE` (item scripts; `e.aug` / `e.item`, `slot_id`, `destroyed`) and `EVENT_AUGMENT_INSERT_CLIENT`, `EVENT_AUGMENT_REMOVE_CLIENT` (player script: `item`, `augment`, `item_id`, `item_slot`, `augment_id`, `augment_slot`, `destroyed`), from `OP_AugmentItem` (insert, swap, remove, destroy; the removal events run while the augment is still in the item) and the augmentation sealer. Kept C++ quirks: the sealer's removal path passes the variable `slot`, which is still -1, as the slot (4294967295), and raises no player event; the sealer's insert gives the player event the item slot -1. Fixed vs C++: the item event `EVENT_AUGMENT_REMOVE` of the `OP_AugmentItem` paths reads `destroyed` with `std::any_cast<bool*>` of a stored `bool` (upstream throws `bad_any_cast` there); here `destroyed` is the real flag.
- `EVENT_MERCHANT_BUY`, `EVENT_MERCHANT_SELL` (`npc_id`, `merchant_id`, `item_id`, `item_quantity`, `item_cost`), `EVENT_MERCHANT_PRESELL` (`slot_id`, `item_id`, `item_type`, `other`, `item`; an answer of -1 cancels the sale and sends the dummy `OP_ShopPlayerSell` with slot -1), `EVENT_ALT_CURRENCY_MERCHANT_BUY` / `_SELL` (`currency_id`, `npc_id`, `merchant_id`, `item_id`, `item_cost`; raised before the currency moves).
- `EVENT_SPELL_EFFECT_BUFF_TIC_CLIENT` / `_NPC` were raised already (`process_spell_ticks`); the ledger could not read their one-line mapping in `eq-quest-lua` (rustfmt puts a long arm's string into a block), which it does now.

Not raised, because upstream raises none: `EVENT_ITEM_TICK` ("Unused" in `event_codes.h`) and `EVENT_PET_COMMAND` (the Lua handler exists, no call site); both are `excluded` in `docs/ledger/evidence.tsv`. Not tested through the whole packet path: the three plain merchant events (their helpers are tested; the buy and sell lifecycle test needs a database and has no script directory).

- NPC level scaling (`NPC::LevelScale`, `NPC:NewLevelScaling` default on): a spawn that rolls a level above its type's gets the stats of that level, as the type is built: with a scale rate of 0 or a max level of 25 or less, 20 hit points per level (100 from level 48 outside the old world zones) and 2 maximum damage per level; otherwise hit points, damage, the seven stats and the five resists scale by `(roll / level - 1) * scalerate / 100`; with the rule off the old scaling (AC and ATK too, stats softened below level 26). Kept: the C++ `m_skip_auto_scale` condition (the NPC scale manager) is not consulted.
- Lua (W4i batch 8, graveyard, corpses, entity list): `Zones:HasGraveyard`, `GetGraveyardZoneID` / `X` / `Y` / `Z` / `Heading` (the `graveyard` row of the zone's `graveyard_id`, read per call: the zone does not keep it), `Corpse:Bury()` (the row is buried, the corpse goes: `Corpse::Bury`), `Corpse:Summon(client[, spell[, check_distance]])` (the call answers true for a valid client: the result of the C++ is not known when the script call returns), `EntityList:ClearFeignAggro(mob)`, `EntityList:OpenDoorsNear(npc)`. Not ported: `Zones:GetInstanceTimeRemaining` / `SetInstanceTimeRemaining`, `Zones:Signal`, `Despawn`, `ClearSpawnTimers`, `DisableRespawnTimers`, `IsSpecialBindLocation`, `ShowZoneGlobalLoot`, `EntityList:GetClientByWID` / `GetGroupByLeaderName` / `GetDoorsByID` / `ChannelMessage` / `FilteredMessageClose` / `GetCloseMobList` / `ClearClientPetitionQueue`.

- `NPC:SmartLastFightingDelayMoving` (default on): an NPC that starts to go home while feigned death hate is still on it sets its last fighting delay to 0, so it does not wait `NPC:LastFightingDelayMovingMin..Max` again the next time it loses its aggro (the C++ keeps this until the NPC is re-initialised).
- Backstab elemental damage (`Mob::ResistElementalWeaponDmg`): a client's backstab with an elemental weapon (or augment) also adds the elemental damage after the defender's resist rolls (each type rolls `Int(0, 200)` against its resist; chromatic uses the lowest of five resists, prismatic their average), unless `Combat:BackstabIgnoresElemental`. Not ported: the same elemental damage in the main hand melee `GetWeaponDamage` (the doc of `weapon_damage_against`).
- Lua (W4i batch 9, popups and guilds): `eq.popup_break` / `popup_indent` / `popup_center_message` (the spaces by the tag-free byte length, `53 - len * 0.80`) / `popup_link` / `popup_table` / `popup_table_row` / `popup_table_cell` / `popup_color_message` (`DialogueWindow`; **Fixed vs C++**: a break or indent count above 4096 is capped, the C++ appends without limit; the color name goes through the same table as `eq.get_hex_color_code`, which matches without case). `eq.create_guild(name, leader)` (the leader is found by name, an existing leader or a failure is told to the quest troupe, status 80, in yellow; **kept C++ quirk**: the new guild's leader rank is given to the *initiator*, not to the named leader) and `eq.set_guild(guild_id, rank)` (joins an existing guild: database row, client state, appearances, the world refresh; leaving with `GUILD_NONE` is not ported).

- Spell globals and buckets (`Spells:EnableSpellGlobals`, `Spells:EnableSpellBuckets`, both off by default): `LearnDisciplines` and `ScribeSpells` (the GM commands and the Lua calls that go through `client_learn_disciplines` / `client_scribe_spells`) skip a spell the character does not qualify for: with the globals rule on, a spell listed in `spell_globals` needs the character's quest global of that name at the listed value (a number: at least; else equal; a failed query or a missing global says no); with the buckets rule on (and the globals rule off or not failing) a spell listed in `spell_buckets` needs the character's data bucket to compare as the row's `bucket_comparison` says (`Zone::CompareDataBucket`, kept: "lesser" lets an equal value pass). Not ported: the Lua getters `GetLearnableDisciplines` / `GetScribeableSpells` (not bound in the Lua crate).
- eq-bot scenarios (`crates/eq-bot/tests/scenarios/gm_commands.rs`, bundled in `bundle_misc.rs`, WP-G7): 33 GM commands that no scenario named are now said by a GM bot and answer with their usage line (no arguments), and `#loc`, `#zonevariable` (set, delete, clear), `#entityvariable` (set, delete, clear) and `#countitem` answer what they did. The scenarios run in the Acceptance workflow (they skip without `EQEMU_SERVER_DIR`).
- Lua (W4i batch 10): `Client:GetLearnableDisciplines([min[, max]])` and `GetScribeableSpells([min[, max]])` (the spell ids, ascending: the class level window, the CHA hack, Tiger Claw, what is known; the scribeable list keeps the top rank of a spell group, taken from the loaded spells instead of the database). Not applied here: the `Spells:EnableSpellGlobals` / `EnableSpellBuckets` gates (they live in the GM-command paths `client_learn_disciplines` / `client_scribe_spells`).

- eq-bot scenarios (`crates/eq-bot/tests/scenarios/gm_events.rs`, bundled in `bundle_gm_events.rs`, WP-G7): a `global_player.lua` written into the stack's quest directory answers the quest events a GM session raises: `event_connect`, `event_gm_command`, `event_level_up` (`#set level`), the four spell book events (`#scribespell`, `#memspell`, `#unmemspell`, `#unscribespell`) and `event_disconnect` (a data bucket the scenario reads after the camp). Runs in the Acceptance workflow.


#### WP-LE leftovers (`feat/leftovers-le`)

- **Fixed vs the old port:** a finished cast trained the wrong skills (the id list was 14 / 15 / 17 / 18 / 19: Conjuration, Defense, Disarm Traps, Divination, Dodge). `IsCastingSkill` is Abjuration 4, Alteration 5, Conjuration 14, Divination 18, Evocation 24; Evocation, Abjuration and Alteration spells never trained and a cast could train Defense or Dodge.
- `Client::CheckSpecializeIncrease` (the matching Specialize skill 43 to 47 is tried after each casting skill), the +5 Channeling chance after a regained concentration, and the two regain lines ("You regain your concentration and continue your casting." and the others' "X regains concentration and continues casting.", `Range:SpellMessages`); an uninterruptible spell still regains and speaks, as `CastedSpellFinished`.
- Emotes (`OP_Emote` and the `/emote` channel) go through the receivers' social filter (`QueueCloseClients(..., FilterSocials)`).
- Nothing to port for: NPC poison procs (only `OP_ApplyPoison` carries `POISON_PROC`), the bard / rogue / ranger parts of `DoubleSpecialAttack` (`bot.cpp` only), shared task update messages (none per step upstream). Ported in WP-LE2 (see "Engine pieces behind the leftovers"): the Tiger Claw damage filter case, the elemental weapon damage of NPC weapon items and NPC item `HPRegen` / meditate mana. Left: `GetEnvironmentDamageModifier` (Lua only, belongs to the Lua worker).

- The scripts' `Client:GetLearnableDisciplines` / `GetScribeableSpells` go through the same `Spells:EnableSpellGlobals` / `EnableSpellBuckets` gates as the GM commands (`spell_gates::learnable`, applied on the quest engine thread with its own database handle; the answers of one script call share a two second cache while a gate is on).

- Evolving items: a trade hands the row over (`evolve_transfer_ownership`, tested against the scratch tables). The recast stamp of item copies and the linked spell reuse timers (`pTimerLinkedSpellReuseStart`) are ported in WP-LE2 (see "Engine pieces behind the leftovers").
- Lua (W4i batch 11): `Client:GetEnvironmentDamageModifier` / `SetEnvironmentDamageModifier` (a percent added to the damage of `OP_EnvDamage` in int32 math, applied before the fall reduction) and `GetInvulnerableEnvironmentDamage` / `SetInvulnerableEnvironmentDamage` (the report costs a point and nothing else, after the GM and invulnerable checks). Kept: the modifier is applied before the wrapped-negative fix of the Rust handler, the C++ applies it before the fall reduction and fixes the sign last.
- Lua (W4i batch 12, creators and inventory reads): `eq.create_door(model, x, y, z, heading[, open_type[, size]])` (type 58 and size 100 by default; the entity id is reserved before the call returns and the door made when the actions are applied; shortcut: the C++ also reloads every zone door, `RemoveAllDoors` + `LoadZoneDoors`, which is not done) and `eq.create_ground_object_from_model(model, x, y, z, heading[, type[, decay_time]])` (a world container object, `IT64_ACTORDEF` without a model, no decay by default) return that id; `Inventory:CheckNoDrop`, `SupportsContainers`, `FindFreeSlot(for_bag, try_cursor[, min_size[, is_arrow]])`, `HasItemByUse(use[, quantity[, where]])`, `HasSpaceForItem(item, quantity)`, `CanItemFitInContainer(item, container)` over the client's profile. **Not ported**: `Inventory:GetSlotByItemInst`, `PutItem`, `PushCursor`, `SwapItem`, `PopItem` (the mutators belong to another worker).
- Lua (W4i batch 13, `eq.create_npc`): `eq.create_npc(table, x, y, z, heading)` builds the NPC type from the table and adds the NPC (`new NPC(npc_type, nullptr, pos)` + `AddNPC`). **Kept C++ quirks** (`LuaCreateNPCParse`): a numeric field the table leaves out (or gives with the wrong Lua type) is not given its default: the macro writes the default into `size` (`npc_type->size = default_value`), so every missing field stays 0 (the type is memset), the NPC's size is the default of the *last* missing field (a `size` the table gave is overwritten by any later missing field), and `level`, `max_hp`, `runspeed` and the others the table forgets are 0. A bool field takes only a Lua boolean, a numeric field only a Lua number, a string field only a Lua string (else its default text); a number is cast through a 64-bit integer (the C++ cast of an out-of-range number is undefined; it wraps here), strings are cut to their buffer less one byte (**Fixed vs C++**, memory safety: `strncpy` into a full buffer leaves no end). Pinned by `create_npc_missing_fields_put_their_defaults_into_size` (eq-quest-lua) and `a_created_npc_has_the_tables_fields` (zone). Parsed and dropped (the zone has no member): `ranged_type`, `ammo_idfile`, `qglobal`, `mount_color`, `private_corpse`.

### Engine pieces behind the leftovers (WP-LE2)

- NPC items: an NPC's equipment (`Npc::equipment`, shared item data) now feeds what upstream reads from its item instances. `NPC::Attack`'s `ElemDmgAmt * ResistSpell(ElemDmgType, 0, this) / 100` is added to the base damage next to the bane damage (a pet, or any NPC with `NPC:UseItemBonusesForNonPets`; the resist roll is the ported `ResistSpell` with spell 0). `NPC::GetNPCHPRegen` adds the item `HPRegen` of the cached NPC item bonuses (`npc_regen_tick`). The NPC mana tick follows `NPC::Process`: `NPC:UseMeditateBasedManaRegen` gives 2 when engaged or without meditate skill, else `((meditate / 10 + (level - level / 4)) / 4) + 4` (the meditate skill is the class cap for its level, as `npc_mob` does), otherwise the sitting bonus of 3.
- Linked spell reuse timers (`linked_reuse.rs`): a gem cast of a spell with `timer_id` (`EndurTimerIndex`) 1 to 19 starts `pTimerLinkedSpellReuseStart + timer_id` for `recast_time / 1000` less the focus reduction, sends `OP_LinkedReuse`, and another spell of that timer id cannot be cast from a gem until it runs out (`CheckCastingReq`, silent as upstream). `ResetCastbarCooldownBy*` / `ResetAllCastbarCooldowns` clear the timer and send a 0 s one; `SE_FcTimerRefresh` clears it without a packet. Not ported: the bard song start path does not set the linked timer (songs use their own pulse start in `bard.rs`).
- Item recast stamps: `SetItemCooldown` / `ResetItemCooldown` rewrite the recast timestamp of every inventory copy with that id (or, as the C++ precedence reads, any item of the same linked recast type) and resend it as a charm update.
- Ring spells (`ST_Ring`): `Handle_OP_CastSpell` keeps the ground location (`m_TargetRing`) of the packet; a ring spell hits what stands around it (nearest first, the caster not hit, a detrimental one needs sight from the caster to the location unless `npc_no_los`), and an AE duration ring spell puts its beacon there. An NPC caster uses the zero vector (kept from C++). A script's area spell (`is_scripted`) still centers on the given mob.
- Tiger Claw: `Mob::CommonDamage` sends a spell hit of skill Tiger Claw to everybody near, the target too, under the spell damage filter, as an innate damage discipline (`send_damage_packet` takes the hit's skill).
- Lua (W4i batch 14): `eq.log_combat` / `log_spells` / `log(category, message)` (lines of the combat, spells and quest logs; any non-negative category of `eq.log` goes to the quest log here, the C++ also drops an id past its category list), `eq.count_spawned_npcs({npc type ids})` (the list ends at the first nil, a non-number is type 0), `eq.get_instance_ids(zone_name)` (the initiator's) and `eq.get_instance_ids_by_char_id(zone_name, character_id)` (`Database::GetInstanceIDs`; a character id of 0 asks for the initiator's).
- Lua (W4i batch 15, zone timers and client states): `Zones:Signal(id)` (a queue, one signal a zone pass is the zone script's EVENT_SIGNAL, as `m_zone_signals`), `Zones:SetInstanceTimeRemaining` / `GetInstanceTimeRemaining` (a plain number only a script sets, as upstream), `Zones:ClearSpawnTimers` and `eq.clear_spawn_timers` (the saved respawn rows of this instance), `Zones:DisableRespawnTimers` (every spawn point's respawn time becomes `u32::MAX`); `Client:SetAFK`, `SetFeigned`, `GetClientMaxLevel` / `SetClientMaxLevel`, `SetConsumption(hunger, thirst)` (the profile and OP_Stamina), `SetEXPEnabled` (the `character_data` row, the flag only when the write worked). Not ported: `Zones:Despawn`, `GetZoneDescription`, `IsSpecialBindLocation`, `ShowZoneGlobalLoot`, `Client:SetEXP`, `SetBindPoint`, `IsMedding`, `InZone`, the corpse reads.
- Lua (W4i batch 16): `Client:SetBindPoint([to_zone[, to_instance[, x[, y[, z]]]]])` (no argument: the zone and place the client is in; else the given zone, instance and place, the heading stays the client's, the bind saved at once; bind 0 only), `SetSkillPoints`, `IncreaseSkill(skill[, value])` (a skill past the table is ignored; the C++ indexes it unchecked: **Fixed vs C++**, memory safety), `SetBaseClass`, `GetCorpseCount`, `GetCorpseID(nth)` (the `character_corpses` rows, `LIMIT n, 1` without an order as the C++), `EntityList:GetDoorsByID(entity id)`, `GetGroupByLeaderName(name)`. Not ported: `Client:GetCorpseItemAt` (the C++ loads the corpse into the zone and depops it for the answer), `SetStats` / `IncStats` / `SetMaterial` / `SetEXP`, `EntityList:GetClientByWID`, `ChannelMessage`, `FilteredMessageClose`, `GetCloseMobList`, `ClearClientPetitionQueue`.
- Lua (W4i batch 17): `Client:TrainDisc(item_id)` (`TrainDiscipline`), `CountItemEquippedByID`, `CountAugmentEquippedByID`, `HasAugmentEquippedByID` (the worn slots 0 to 22, as the `Inventory` calls), `Zones:IsSpecialBindLocation(x, y, z, heading)` (the boxes of the zones that allow a bind outside a city; only x and y count, as upstream).
- Lua (W4i batch 18): `Client:CalcCurrentWeight` (`vitals::current_weight`: the weight of the possessions and bags with the bag reductions and Packrat).

## Beyond the C++

### Beyond the C++: metrics (`crates/eq-metrics`; `crates/zone/src/metrics.rs`, `crates/world/src/metrics.rs`) - Rust-only, no upstream counterpart

Not a port: an addition for operators (README "Metrics" has how to enable it and the series). Off by default.
- Enabled by the config key `server.metrics.port` (not a rule: the rule table mirrors upstream's). 0 or absent
  = off: no registry, no listener, no timing, no extra packets, and `#perf` does not exist (it is only added to
  the command list when metrics are on, so `command_settings` of a server without metrics is upstream's list).
  Every existing parity, oracle and itest suite runs with it off and is unchanged.
- world serves on the port itself, each zone on port + 1 + (its UDP port - `server.zones.ports.low`), 127.0.0.1
  only, GET /metrics, Prometheus text 0.0.4, no authentication. axum 0.8 (already used by the loginserver), no
  other new dependency.
- Counters, gauges and histograms are atomics with fixed buckets (100 us to 1 s), no per-sample storage. The Lua
  hook is a default no-op `QuestHost::timing_on` / `quest_timing` (a fork's host does not need to change).
- Cost: a 25 bot, 3 minute soak (`SOAK_BOTS=25 SOAK_MINS=3`, `SOAK_METRICS=1` for the run with metrics on),
  zone tick wall time p50 2218 us off / 1784 us on (start zone) and 346 / 367 us (neighbour zone); the
  differences are small and not in one direction; one run each, not a repeated A/B, and p95 and max are
  dominated by spikes (44 to 54 ms and 0.8 to 1.9 s in these runs).
  The 10 minute, 25 bot run (13 to 17 thousand ticks per zone): tick wall p50 2022 us off / 2000 us on (start zone),
  350 / 388 us (neighbour zone); p95 57.3 / 53.0 ms and 3.8 / 2.2 ms; the maxima are multi-second stalls in both
  modes (2.6 / 2.2 s and 3.3 / 4.4 s), so the tail is not attributable to metrics. The tick CPU
  series cannot resolve 1% (the OS thread timer ticks at 15.6 ms), so the cost was bounded by the work: per
  tick about nine phase observations plus nine gauge stores and a lock for the last-minute window, per packet one
  map lookup and three atomic adds, per Lua handler two map lookups; microseconds against a 32 ms tick.
- Not in v1: loginserver's own page (its link state is `world_login_link_up`), world aggregating the zones,
  a Grafana dashboard, alerts, per-player network statistics. `#perf` shows the last minute for the tick and
  totals since boot for opcodes and Lua scripts.
- Tests: unit tests for the format, buckets, label escaping and the localhost-only server; zone tests for the
  tick phases, gauges, opcode and Lua series, `#perf`, and that nothing listens with metrics off; the eq-bot
  full-flow scenario scrapes the zone pages with a bot logged in.

- Lua: `Mob:SetAppearance` (NPC appearance / a client sitting flag + the animation packet, values 0..4), `Mob:GetDefaultRaceSize([race[, gender]])`, `Client:CountItem` (live inventory, stack counts charges), `eq.get_owner()`, `Client:GetGMStatus` (= Admin).

- Client::SendToGuildHall as `Server::send_to_guild_hall(client)` (guild hall instance kept in bucket `guild-hall-instance-<guild>`, expiry `Instances:GuildHallExpirationDays`, arrival (-1,-1,3.34) in zone 345); upstream does not check that the client is in a guild.
- Lua: `Mob:SendSpellEffect` (OP_SpellEffect to the client, zone wide or close by; `perm_effect` / nimbus not kept).
- Lua: `eq.get_initiator`, `eq.check_title` / `eq.enable_title` (the initiator's `player_titlesets`), `Client:NotifyNewTitlesAvailable`.

- Extension points (default = stock behaviour): `ZoneHooks::transfer_check` (called from ground drop and pickup, the alt currency merchant handlers, parcel send/retrieve, trader on / trader shop click / bazaar-by-parcel buy, barter, guild bank and guild tribute donations), `corpse_loot_check` (OP_LootRequest, async), `tradeskill_supply` / `tradeskill_take_supply` (Object::HandleAutoCombine can take missing components from somewhere else, all or nothing); `CorpseLoot::kill_looters` remembers who had loot rights before the corpse unlocked.
- Lua: `eq.get_class_name(class[, level])` (GetClassIDName titles by level), `eq.item_link(id | ItemInst)` (no charges/augments in the link), `Mob:FindGroundZ(x, y[, z_offset])`.

- `NpcHooks` for forks (defaults = stock): `before_populate` (start of PopulateZoneSpawnList), `npc_type` (a spawn2 NPC is created from a replacement NpcType, e.g. scaled stats), `extra_spell_lists` (npc_spells lists whose entries for the NPC level are added to its own list, optionally only the best entry of a spell type).

- `NpcHooks::loot_item` / `loot_item_candidates` (defaults = stock): a drop may become another known item when an NPC is given its loot (the candidates are loaded before the roll).
- Lua (W4c): `eq.is_task_active`, `eq.is_task_activity_active` (the initiator), `eq.self_cast` (SpellFinished on the initiator), `Client:AddLevelBasedExp([pct[, max_level[, ignore_mods]]])` (shortcut: through the kill-experience path, `LevelBasedEXPMods` not applied), `Client:GetPVP` / `SetPVP` (flag, PVP_ON / order message, appearance, save), `Client:LearnRecipe` (REPLACE into `char_recipe_list`, learn message), `Client:GetCharacterFactionLevel`, `Client:GetModCharacterFactionLevel` (shortcut: the alliance-spell and item faction bonuses are 0).
- Lua (W4c batch 2): `eq.merchant_set_item` (the merchant's temporary list, class 41 only as in the C++), `NPC:ResumeWandering`, `Mob:NavigateTo`, `Client:GetClientVersion` (RoF2 = 5), `Expedition:AddReplayLockoutDuration([members_only])` (character lockouts through the repository, the expedition one saved and reloaded).
- Lua (W4c batch 3): `Mob:ChangeRace` / `ChangeGender` (the field only, as the C++ inline, no packet), `Mob:BuffFadeBySpellID`, `Mob:GetOwnerID`, `Mob:GetBaseGender` (shortcut: the current gender, the base is not in the snapshot).
- Lua (W4c batch 4): `Client:Save`, `NukeItem([where])`, `Get/Add/Remove/SetAlternateCurrencyValue` (the read is the saved balance), `SetBaseRace`, `SetDeity`, `HasClassID` (the class, or the fork class mask).
- Lua (W4c batch 5): `Client:CashReward` (coin + OP_CashReward), `ReturnItem` (the SummonItem path), `MaxSkill` (the class cap at the current level), `GuildID`, `Mob:GetWaypointX/Y/Z/H/ID/Pause`, `Mob:SetCurrentWP`.
- Lua (W4c batch 6): `Mob:GetSTR/STA/DEX/AGI/INT/WIS/CHA` (a client: pp base + item bonuses, shortcut: no spell bonuses; an NPC: the type values, STA/WIS/CHA are not kept: 0), `GetMR/FR/CR/PR/DR` (an NPC: the type values; shortcut: a client gets 0).
- Lua (W4c batch 7): `Mob:GetTexture` / `GetHelmTexture` (an NPC; a client reads 0), `ChangeTexture` (the field only), `NPC:GetFollowID`, `Client:HasExpeditionLockout(expedition, event)` (the unexpired character rows).
- Lua (W4c batch 8): `Mob:Kill` (an NPC: `NPC::Death` with itself as the killer; shortcut: a client is not killed), `EntityList:GetGroupByID` (the group of a client in the zone), `Mob:GetHairColor/HairStyle/BeardColor/LuclinFace`.
- Lua (W4c batch 9): `Client:GetCopper/Silver/Gold/Platinum` (carried), `GetCarriedMoney`, `GetAllMoney` (carried + bank + cursor + shared), `Mob:GetMaxMana/GetMaxEndurance`, `IsSitting`.
- Lua (W4c batch 10): `Mob:GetLastName/GetEyeColor1/GetEyeColor2/GetBeard/GetDrakkinHeritage/Tattoo/Details/IsRunning` (a client: the profile, an NPC: its type; a client's IsRunning is false), `Client:GetSpentAA/GetDeityBitmask/GetRaceBitmask`, `NPC:IsOnHatelist`, `EntityList:GetGroupByClient/GetCorpseByOwner`.
- Lua (W4c batch 11): `NPC:SetFollowID` (the field), `Mob:StopNavigation`, `Mob:SetGender` (an illusion with the gender and the race), `Client:SetEndurance` (capped at the maximum), `SetBaseGender`, `PlayMP3`, `SendColoredText` (512 bytes at most, as the C++), `Disconnect` (the kick path), `EntityList:MessageGroup` (within 100 or the same group, the C++ pointer comparison included).
- Lua (W4c batch 12): `eq.get_race_name`, `eq.get_zone_short_name_by_id`, `eq.get_zone_long_name_by_name`, `eq.get_zone_weather`, `eq.clock`.
- Lua (W4c batch 13): `Mob:StopTimer/PauseTimer/ResumeTimer/IsPausedTimer` (the mob's own timers), `Group:GetLowestLevel` (255 for none, as the C++).
- Lua (W4c batch 14): `Client:MemmedCount/GetMemmedSpells/HasSpellScribed/FindSpellBookSlotBySpellID/GetNextAvailableSpellBookSlot/HasDisciplineLearned` (reads of the saved profile; shortcut: IsValidSpell is "not 0 and below 65536", the spell table is not consulted), `Client:AddExpeditionLockout` (the character row and the timers).
- Lua (W4c batch 15): `Mob:GetHateClosestClient` (the nearest client on the hate list), `eq.get_spell_name`, `eq.is_beneficial_spell` (`SpellData::is_beneficial`; the other `is_*_spell` classifiers are not ported).
- Lua (W4c batch 16): `Client:CanHaveSkill`, `Mob:GetDeityName`, `Raid:GetGroupNumber(member_index)`.
- Lua (W4d batch 1, actions): `Mob:ChangeHairColor/BeardColor/EyeColor1/EyeColor2/HairStyle/LuclinFace/Beard/DrakkinHeritage/Tattoo/Details/HelmTexture` (the look field only, as the inline C++; a client's profile, shortcut: `ChangeHelmTexture` has no client field), `RestoreHealth/RestoreMana/RestoreEndurance/SetMana`, `Gate()` (`Mob::Gate(0)`: the bind, or an NPC's spawn point), `UnStun` (the stun timer ends, a client gets OP_Stun 0); `Client:SetAAPoints` (EVENT_AA_GAIN on a rise; shortcut: no EVENT_AA_LOSS event exists yet), `ResetAA/RefundAA`, `SetStartZone`, `CompleteTask/FailTask`, `SetHideMe`, `SetLanguageSkill/IncreaseLanguageSkill`, `AddSkill`, `MaxSkills`, `SetTint` (the C++ saves the inventory slot it was given as the row's slot, kept), `Undye`, `MemSpell/UnmemSpell*/ScribeSpell/UnscribeSpell*` (shortcut: update_client is always true; `UnscribeSpellBySpellID` saves the book at once, the C++ defers), `TrainDiscBySpellID/UntrainDisc*/LearnDisciplines` (the count of LearnDisciplines is not returned); `Group:SplitMoney(c, s, g, p, splitter)` (a random member gets the remainder and nobody the "shares" message, as the C++ share = false; the four argument form does nothing as upstream's default splitter is null). Still not ported: `TrainDisc(item)` (guildmaster tomes).
- Lua (W4e batch 1): `Group:SplitExp(exp, npc)`, `Group:SetLeader(client)`, `Group:CastGroupSpell(caster, spell)`, `Raid:SplitExp`, `Raid:CastGroupSpell(caster, spell, group)`, `Raid:SplitMoney(group, c, s, g, p[, splitter])`. `SplitExp` needs an NPC as `other` (its level is the con level; a client or none does nothing) and runs the zone's kill split. `SetLeader` is inline `leader = c` upstream (the pointer only, no save, no packet); shortcut: the zone keeps the leader by name, so the name changes too, for a member only. `CastGroupSpell` lands the spell on the caster and each member in the area range (`aoe_range`, else `range`, else 10; the group version also has the spell's `min_range`); shortcut: no bard song range bonus or `GetActSpellRange`, no pets (`GROUP_BUFF_PETS` is not defined upstream); a caster outside the group does nothing, as upstream. Still not ported: `BalanceHP`, `TeleportGroup`, `TeleportRaid`, `GetTotalGroupDamage`, `GetTotalRaidDamage`.
- Lua (W4e batch 2): `ItemInst:SetCharges/SetColor/SetAttuned/SetInstNoDrop/SetPrice/SetCustomData/DeleteCustomData/SetEvolveAmount/AddEvolveAmount/SetEvolveProgression` and `Inventory:DeleteItem(slot[, quantity])`. An instance from `Inventory:GetItem(slot[, bag])` knows its client and slot: the setter changes the script's copy and the slot of the live inventory, sends the item again (`OP_ItemPacket`) and saves the slot. Upstream changes the pointer into the inventory and sends and saves nothing (the client shows the old value until the next resend); the update is the difference, as the user decided. An instance without an owner (hand-in item, `Clone`, augment socket) changes only the copy. `SetInstNoDrop` is `SetAttuned` as in the C++ binding; shortcut: `SetCustomData` writes a float with Rust's shortest form, not `%g`. `DeleteItem` is `DeleteItemInInventory` (the client is told, the slot saved; upstream's profile call does neither). Still not ported: `SetExp/AddExp/SetScale/SetScaling` write-back (the shared cell goes to item events only), `SetTimer/StopTimer/ClearTimers`, `Inventory:PutItem/PushCursor/PopItem/SwapItem`.
- Lua (W4f batch 1, `act_api.rs` / `quest_act.rs`): `Client:MoveZone/MoveZoneGroup/MoveZoneRaid(short_name[, x, y, z[, heading]])` and `MoveZoneInstance/InstanceGroup/InstanceRaid(instance_id[, ...])` (safe coordinates when no point is given, the client is added to the instance first, the group or raid members in this zone follow, an unknown zone does nothing); `Mob:DamageHateList/Clients/NPCs` and the `Percentage` forms (the hate list of an NPC, eagle strike damage as upstream), `HalveAggro/DoubleAggro` (an entry already on the list only), `Stun`, `InterruptSpell` (shortcut: the spell id is not compared with the one being cast), `SendTo/SendToFixZ` (shortcut: no FindBestZ, the no-map `z + 0.1`), `ApplySpellBuff(spell[, duration[, level]])` (kept: the three argument form passes the level where the duration goes; shortcut: a set duration adds the buff slot only, the normal duration lands the spell), `SetBuffDuration`, `SetSeeInvisibleLevel/SetSeeInvisibleUndeadLevel`. Not ported: `Mesmerize` (the zone derives the mezzed flag from the buffs), `Spin`.
- Lua (W4e batch 3): the zone's timers: `Zone:SetTimer(name, ms)` (nothing when the timer exists), `StopTimer`, `PauseTimer` (a running timer only), `ResumeTimer`, `StopAllTimers`, `HasTimer`, `IsPausedTimer`, `GetTimerDuration`, `GetTimerRemainingTime`, `GetTimers`, `GetPausedTimers`; the zone script hears `event_timer` and `event_timer_start/pause/resume/stop` (with `e.timer`, `e.duration`, as `lua_parser_events.cpp`). A paused timer is out of the running list, so a second `SetTimer` of its name makes a new one, as upstream. `TeleportToPlayerByName/ByCharID` (shortcut: the lookup runs after the script, so the call answers true; upstream answers whether the player was found), `SetAATitle(title[, save])` (shortcut: never makes a title row), `SetTitleSuffix`, `Client:ChangeLastName`, `NPC:ChangeLastName/ClearLastName` (OP_GMLastName only; the NPC keeps its own last name, as upstream). Still not ported: `TeleportGroupToPlayer*`, `TeleportRaidToPlayer*`, the zone's graveyard (the table is read only by async code) and instance timer calls (`GetInstanceTimeRemaining`, `SetInstanceTimer`...), `Zone:Signal`, `Depop/Repop` (the ledger counts them as missing).
- Lua (W4f batch 1, `act_api.rs` / `quest_act.rs`): `Client:MoveZone/MoveZoneGroup/MoveZoneRaid(short_name[, x, y, z[, heading]])` and `MoveZoneInstance/InstanceGroup/InstanceRaid(instance_id[, ...])` (safe coordinates when no point is given, the client is added to the instance first, the group or raid members in this zone follow, an unknown zone does nothing); `Mob:DamageHateList/Clients/NPCs` and the `Percentage` forms (the hate list of an NPC, eagle strike damage as upstream), `HalveAggro/DoubleAggro` (an entry already on the list only), `Stun`, `InterruptSpell` (shortcut: the spell id is not compared with the one being cast), `SendTo/SendToFixZ` (shortcut: no FindBestZ, the no-map `z + 0.1`), `ApplySpellBuff(spell[, duration[, level]])` (kept: the three argument form passes the level where the duration goes; shortcut: a set duration adds the buff slot only, the normal duration lands the spell), `SetBuffDuration`, `SetSeeInvisibleLevel/SetSeeInvisibleUndeadLevel`. (`Mesmerize` and `Spin` are in W4g batch 1.)
- Lua (W4e batch 3): the zone's timers: `Zone:SetTimer(name, ms)` (nothing when the timer exists), `StopTimer`, `PauseTimer` (a running timer only), `ResumeTimer`, `StopAllTimers`, `HasTimer`, `IsPausedTimer`, `GetTimerDuration`, `GetTimerRemainingTime`, `GetTimers`, `GetPausedTimers`; the zone script hears `event_timer` and `event_timer_start/pause/resume/stop` (with `e.timer`, `e.duration`, as `lua_parser_events.cpp`). A paused timer is out of the running list, so a second `SetTimer` of its name makes a new one, as upstream. `TeleportToPlayerByName/ByCharID` (shortcut: the lookup runs after the script, so the call answers true; upstream answers whether the player was found), `SetAATitle(title[, save])` (shortcut: never makes a title row), `SetTitleSuffix`, `Client:ChangeLastName`, `NPC:ChangeLastName/ClearLastName` (OP_GMLastName only; the NPC keeps its own last name, as upstream). Still not ported: `TeleportGroupToPlayer*`, `TeleportRaidToPlayer*`, the zone's graveyard (the table is read only by async code) and instance timer calls (`GetInstanceTimeRemaining`, `SetInstanceTimer`...), `Zone:Signal`, `Depop/Repop`.
- Lua events (W4f batch 2): `EVENT_FEIGN_DEATH` (`ClearFeignAggro`: the player's script, then the NPC's; a non-zero answer keeps the aggro), `EVENT_AA_LOSS` (`Client:SetAAPoints` to a lower value; the other AA removals are not ported), `EVENT_USE_SKILL` (`CheckIncreaseSkill`, `skill_id` and `skill_level`; the other C++ raise points, `Client::GetSkill` in the mob special attacks, are not), `EVENT_CAST_BEGIN` (a client's gem or item cast; a non-zero answer cancels it and enables the spell bar again; shortcut: not raised for an NPC's or a quest's cast, a cancelled discipline keeps its timer), `EVENT_CONSIDER_CORPSE` (a non-zero answer ends the consider). Hot ones are gated by `Quests::event_mentioned`. Still not raised: `EVENT_ENTER_AREA/LEAVE_AREA` (zone areas), `LOOT_ADDED`, `ENTITY_VARIABLE_*` (no entity variables), `HATE_LIST`, `SPELL_BLOCKED`, `GROUP_CHANGE`.
- Lua (W4e batch 4, events): `EVENT_ENTITY_VARIABLE_SET` (a new variable), `_UPDATE` (`variable_name`, `old_value`, `new_value`) and `_DELETE` (`variable_name`, `variable_value`) of an NPC's or a client's own script, raised by `Mob:SetEntityVariable` / `DeleteEntityVariable` before the change (an empty name does nothing; shortcut: a handler that sets a variable more than 8 deep is not run). `EVENT_MERCHANT_OPEN` (`e.other` is the merchant, after the inventory is sent; gated by `Quests::event_mentioned`). Still not raised: `EVENT_ATTACK`, `AGGRO_SAY`, `HATE_LIST`, `SPELL_EFFECT_BUFF_TIC_*`, `GROUP_CHANGE`, `ITEM_TICK`, `DESTROY_ITEM*`, `WEAPON_PROC`, `AUGMENT_*`, `ENTER_AREA`/`LEAVE_AREA`, `ALT_CURRENCY_MERCHANT_*`, `MERCHANT_BUY/SELL/PRESELL`, `ITEM_CLICK*_CLIENT`, `LOOT_ADDED`, `SPELL_BLOCKED`, `PET_COMMAND`.
- Lua (W4e batch 5): `NPC:AddAISpellEffect(effect, base, limit, max)` (a zero effect does nothing), `RemoveAISpellEffect(effect)` (every entry of it), `HasAISpellEffect(effect)` over the NPC's effect list; shortcut: the list is kept, the stat bonuses are not recalculated from it (upstream `CalcBonuses`; the list is not read by the formulas yet). `NPC:HasSpecialAbilities`, `GetSpellScale`, `GetHealScale` (the type's values), `SetSp2` (the spawn group id). Still not ported from the NPC class: the waypoint helpers (`UpdateWaypoint`, `CalculateNewWaypoint`, `NextGuardPosition`, `SetSimpleRoamBox`, `DisplayWaypointInfo`), swarm (`SetSwarmTarget`, `StartSwarmTimer`), taunting, `SetSpellFocusDMG/Heal` and getters, `ScaleNPC`, `DoClassAttacks`, `PickPocket`, `ReloadSpells`, `RecalculateSkills`, `GetPetSpellID/SetPetSpellID`, `GetScore`.
- Lua (W4d batch 2): the `Database` class (`lua_database.cpp`): `Database()`, `Database(Database.Default | Database.Content[, flag])`, `Database(host, user, password, name, port)`, `prepare`, `close`, and the statement's `execute([args])`, `fetch` / `fetch_array` / `fetch_hash`, `num_rows`, `num_fields`, `rows_affected`, `insert_id`, `set_options`; the zone runs each statement on the quest thread through a pool of its own (`quest_sql.rs`), tiny / short / int24 / long / float / double columns come back as numbers, the rest as text (64-bit integers, dates and times as their text). Server scripts only, nothing a client sends reaches it. Shortcuts: the result is read whole at execute (the C++ streams it), `set_options` does nothing, `Content` is the same database as `Default`.
- Lua (W4b batch 1): `StatBonuses`: `Mob:GetItemBonuses` / `GetSpellBonuses` / `GetAABonuses` answer a read-only object with every one of the 257 getters of `lua_stat_bonuses.cpp` (`eq_formulas::stat_bonuses_lua`; an indexed getter outside its array answers 0, where the C++ reads out of bounds; `SkillDamageAmount(-1)` is the all-skills slot; `BlockNextSpell` is false as upstream). The rest of the C++ `StatBonuses` fields live in a boxed side struct (`StatBonusesMore`; the inline fields made the three bonus sets of every formulas `Mob` too big for the 512 KB stack test), so a field no ported effect writes yet reads 0. The item bonuses are the client's `ItemBonuses` plus the worn effects, the spell bonuses the buff bonuses, the AA bonuses the purchased ranks (NPCs: buff bonuses only; shortcut: the bonuses are those the combat formulas see, after a fork's adjustments).
- Lua (W4b batch 2): `Mob:BuffCount([beneficial[, detrimental]])`, `BehindMob([other[, x[, y]]])` (the C++ default point is 0, 0, kept), `CombatRange(other)` (shortcut: the reach test of `CombatRange` only; the NPCChaseDistance branch and a fleeing target's wider box are not part of it), `FindType(type[, offensive[, threshold]])` (the offensive value comes from the buff's formula without a random draw), `GetHateDamageTop(other)` (the zone's `damage_top`; the group and raid damage totals the C++ sums are not), `GetItemStat(item_id, identifier)` (through the item getters; `IDFile` answers its number).
- Lua (W4b batch 3): `Mob:Damage(from, damage, spell_id, skill)` (`apply_damage` with the hit; the `avoidable`, `buffslot` and `buff_tic` arguments are ignored), `HealDamage(amount[, caster])` (up to the maximum; shortcut: the heal messages and the Lua hook are not sent), `DamageArea` / `DamageAreaClients` / `DamageAreaNPCs` and the `Percentage` forms (`EntityList::DamageArea`: EagleStrike skill, no height test, bots and corpses are not touched), `SetDisableMelee` / `IsMeleeDisabled` (the flag only, as upstream: nothing in the C++ reads it), `AddNimbusEffect` / `RemoveNimbusEffect` / `RemoveAllNimbusEffects` / `GetNimbusEffect1..3` (the three slots and the add / remove packets; the spawn packet does not carry them yet).
- Lua (W4b batch 4): `Client:SetFactionLevel`, `SetFactionLevel2`, `RewardFaction` (the zone's faction hits; the char id, class, race and deity arguments are ignored), `MarkSingleCompassLoc` / `ClearCompassMark` (the quest compass entry joins the dynamic zone compass packet), `EnableAreaRegens` / `DisableAreaRegens` and the HP, mana and endurance forms (the appearance types 35 - 37 only, which is all the C++ does with them), `PushItemOnCursor(inst)` (shortcut: through the SummonItem path, so the lore and attune checks of a summon apply).
- Lua (W4g batch 1, `act_api.rs` / `quest_act.rs`): `Mob:GetEntityVariables` (sorted, a std::map upstream) and `ClearEntityVariables` (one `EVENT_ENTITY_VARIABLE_DELETE` each, from the script's own handler path; kept limit of the W4e events: a write by the cross zone messages, `#entityvariable` or `ModifyNPCStat` raises no event); `Mob:Attack(other[, hand])` (shortcut: returns true when the target is another mob, the engine decides the swing), `RangedAttack` / `ThrowingAttack` (a client's, and an NPC's ranged attack), `DoSpecialAttackDamage(other, skill, max[, min[, hate]])`, `AreaAttack(distance[, slot[, count[, from_spell[, rounds]]]])` (`ae_attack`), `DoKnockback(caster, back, up)` (a client only, as upstream; kept: the heading is read as `/ 256 * 360`), `Spin` (the fixed OP_Action for a client, a turn of 5 for an NPC), `Mesmerize` (the mezzed flag until the buffs are summed again, the cast breaks, the path stops). Not ported: the `Attack` options table (`armor_pen_flat`, `crit_flat`...), `is_strikethrough` / `from_riposte` / `is_from_spell`, `DoSpecialAttackDamage`'s `reuse_time`.
- Lua (W4g batch 2, `quest_act_npc.rs`, `quest_prox.rs`, `quest_act.rs`): `NPC:UpdateWaypoint`, `CalculateNewWaypoint`, `NextGuardPosition` (walks, or runs when the NPC runs, to the guard point; `moved` clears on it), `SetSimpleRoamBox(size[, distance[, delay]])`, `ScaleNPC(level[, override_special_abilities])` (a new level reloads the spell list, then the scale manager runs always; shortcut: `RecalculateSkills` is not ported, the skills stay), `SetSwarmTarget` / `StartSwarmTimer` (a temporary pet only), `SetTaunting` / `IsTaunting` (a client's pet also moves the client's taunt button). Zone areas: `eq.add_area(id, type, min_x, max_x, min_y, max_y, min_z, max_z)` (an id replaces the old area, swapped bounds are put in order), `eq.remove_area`, `eq.clear_areas`, `EVENT_ENTER_AREA` / `EVENT_LEAVE_AREA` (`area_id`, `area_type`) for a client's player script when it crosses a box (the client proximity check, after the NPC boxes) and for an NPC's script when its movement updates are delivered (shortcut: the NPC's first update is its baseline, so a first step out of an area raises nothing). `EVENT_HATE_LIST` (`other`, `joined`) and `EVENT_GROUP_CHANGE` (no fields) and `EVENT_SPELL_BLOCKED` (`blocking_spell_id`, `cast_spell_id`, `blocking_spell`, `cast_spell`; kept C++ bug: `cast_spell` is the blocking spell too; raised for the caster's script, then the target's when it is another mob). Shortcuts: the hate list change and the group change events are raised at the start of the next quest pass (`quest_process`), not at the change, and `EVENT_GROUP_CHANGE` fires when a client's group or raid state differs from the one seen last, not on every `SetGrouped`. Not ported: `GetSpellFocusDMG/Heal` and `SetSpellFocus*` (no consumer in the spell code), `GetPetSpellID` / `SetPetSpellID`, `DisplayWaypointInfo`, `PickPocket`, `GetScore`, `CheckNPCFactionAlly`, `DoClassAttacks`, `DescribeSpecialAbilities`, `RecalculateSkills`, `ReloadSpells`, `EVENT_LOOT_ADDED`.
- Lua (W4g batch 3): `Client:TeleportGroupToPlayerByName` / `ByCharID` and `TeleportRaidToPlayerByName` / `ByCharID` (`Client::GotoPlayerGroup` / `GotoPlayerRaid`: each member in this zone goes, the first that cannot stops the rest; like the single form they answer true before the lookup, shortcut), `Mob:AreaSpell(center, spell[, affect_caster[, resist_adjust[, max_targets]]])` and `EntityList:AreaSpell(caster, center, spell, ...)` (the spell lands, as an area spell, on the mobs `spell_target_list` finds around the center; shortcut: `resist_adjust` is not applied), `Mob:MassGroupBuff(center, spell[, affect_caster])` and `EntityList:MassGroupBuff` (`EntityList::MassGroupBuff`: the clients and the pets of clients in the area range of the center, the center skipped, a detrimental spell reaches nobody), `Client:AreaTaunt([range[, bonus_hate]])` and `EntityList:AreaTaunt(client, ...)` (`ae_taunt`), `EntityList:AreaAttack(attacker, distance, ...)` (`ae_attack`).
- Lua (W4h batch 1): the spell helpers of the `eq` table over a spell record (`quest_spell_preds.rs`, bodies of common/spdat.cpp; the host answers them through `spell_field`): `eq.is_*_spell` (stun, mez, charm, slow-free haste, nukes / AE / PBAE / rain nukes, heals by speed and by group, HoT, complete heal, cure, debuff, buff, pet, summon, teleport / gate / succor / translocate, rune, death save, bard song, discipline, TGB, virus, cast-restricted ...), `eq.get_spell_level`, `get_spell_minimum_level`, `get_spell_target_type`, `get_spell_resist_type`, the partial rune getters, the viral getters, `get_spell_proc_limit_timer`, `get_spell_furious_bash`, `get_spell_effect_index`, `get_spell_trigger_spell_id`, `calculate_*_counters`, `eq.is_effect_ignored_in_stacking` / `is_focus_limit` / `is_bard_only_stack_effect` and `eq.get_spell` (a `Spell`). Kept C++ quirks: `IsHasteSpell` is true for an attack-speed base under 100, `IsStunSpell` is `(valid && Stun) || SpinTarget`, `IsCastOnFadeDurationSpell` does not check the spell is valid, the heal checks follow the trigger spell of a spell with no HP effect. A missing spell answers false (`is_detrimental_spell` / `is_resistable_spell`: true, as `!IsBeneficialSpell`), `get_spell_level` / `get_spell_minimum_level` 255, `get_spell_effect_index` -1. Not ported: `eq.get_spell_stat`, `get_spell_resurrection_sickness_check`, `get_spell_nimbus_effect` is bound but `is_spell_usable_in_this_zone_type` reads the zone type of the running zone.
- Lua (W4h batch 2): `eq.get_zone_<name>(zone_id[, slot][, version])` for the 53 `ZoneStore::GetZone*` getters over the `zone` table row of any zone (`quest_zone_rows.rs`; the version falls back to 0 as `GetZoneVersionWithFallback`; the fog, rain and snow ones take the slot 1 - 4 first, slot 0 is the zone's own fog / the first weather slot; a zone that is not in the table answers the upstream defaults: gravity 0.4, clips 50 / 175, max level 255, idle when empty 1, shutdown delay 3600000 ...), and the constant tables `eq.get_class_bitmask`, `get_race_bitmask`, `get_deity_bitmask` (an unknown deity: all bits), `get_deity_name`, `get_gender_name`, `get_consider_level_name`, `get_environmental_damage_name`. Not ported: the graveyard point / `get_zone_description`, `get_zone_uptime`, `get_zone_id_by_long_name`, `get_zone_short_name_by_long_name`, the skill / language / body type / faction / inventory slot / pet / LDoN theme name getters.
- Lua (W4h batch 3): `Mob:GetMaxSTR/STA/DEX/AGI/INT/WIS/CHA` (a client: the `Client::GetMax*` formula; others: the plain stat, as `Mob::GetMaxSTR`), `Mob:IsBlind` (spell bonus), `GetPetTypeName` / `eq.get_pet_type_name` / `eq.get_pet_command_name`, `GetPetOrder`, `IsTargetLockPet`, `IsAnimation`, `IsTemporaryPet` (an NPC with a swarm owner), `NPC:GetPetSpellID` / `SetPetSpellID` (kept on the pet state, so only a pet remembers it, shortcut), `Client:IsAutoFireEnabled`, `GetDuelTarget`, `SetDuelTarget`, `SetDueling`, `AccountName`, `GetClassAbbreviation`, `GetRaceAbbreviation`, and the bot/merc probes `IsBot`, `IsMerc`, `IsPetOwnerBot` (false: bots and mercenaries are out of scope) with `IsOfClientBot`, `IsOfClientBotMerc` (true for a client) and `IsPetOwnerClientBot`.
- Lua (W4h batch 4): the `Zones` timer methods (`SetTimer`, `StopTimer`, `PauseTimer`, `ResumeTimer`, `HasTimer`, `IsPausedTimer`, `GetTimerDuration`, `GetTimerRemainingTime`, `GetTimers`, `GetPausedTimers`, `StopAllTimers`) were already bound through the `Zone` class table: the ledger now lists that table's functions under `Zones`. New: `Zones:Depop([start_spawn_timer])`, `Repop([forced])`, `SetIsHotzone`, `SetInstanceTimer`; `Spawn:GetX/GetY/GetZ/GetHeading` and `Spawn:SetTimer(ms)` (the spawn point's respawn timer); `Client:GoFish()`, `ForageItem()` (no guarantee, bait used), `Kick()` (reason "Lua Quest") and `WorldKick()`. Not ported: `Zones:Signal`, `Despawn`, `ClearSpawnTimers`, `DisableRespawnTimers`, the instance time remaining pair, the graveyard getters and the experience modifiers.
- Lua (W4h batch 5): the task calls of the `eq` table on the quest's initiator (`task_api.rs`, `quest_tasks.rs`): `eq.is_task_enabled`, `is_task_appropriate`, `is_task_completed` (1 or 0, an int upstream too), `get_task_activity_done_count`, `get_task_name`, `complete_task` (answers whether the client held the task), `fail_task`, `enable_task` / `disable_task` (count and table), `reset_task_activity`; all give the C++ default while `TaskSystem:EnableTaskSystem` is off. And the database lookups `eq.get_char_name_by_id`, `get_char_id_by_name`, `get_guild_id_by_char_id`, `get_guild_name_by_id`, `get_group_id_by_char_id`, `get_raid_id_by_char_id` (a character in more than one group or raid row gives 0, as upstream), `get_npc_name_by_id`, `get_clean_npc_name_by_id` (`DataCall::NameLookup`, tested against scratch tables). Not ported: `active_speak_task` / `active_speak_activity`, `end_dz_task`, `get_dz_task_id`.
- Lua (W4h batch 6): `EntityList:Message(guild_id, type, message)` (every client, or the guild's members) and `EntityList:Marquee(type, message)` (priority 510, 3000 ms), `Group:GetLeaderName`, `Raid:GetLeaderName`, `Raid:GetLowestLevel` (every named member row, 1000 for none), `Door:SetHeading`, `Corpse:IsLocked`. Not ported: `Corpse:Bury` / `Summon`, `EntityList:ChannelMessage` / `FilteredMessageClose` / `ClearFeignAggro` / `OpenDoorsNear` / `GetClientByWID` / `GetGroupByLeaderName` / `GetDoorsByID` / `GetCloseMobList`.
- Lua (W4h batch 7): the LDoN cross-zone and world-wide senders: `eq.cross_zone_add_ldon_loss|win|points_by_<target>` and `remove_ldon_loss|win` for `char_id`, `client_name`, `expedition_id`, `group_id`, `guild_id`, `raid_id` (theme id, points for the points form; `CZLDoNUpdate_Struct`, packed, read by `ldon.rs` on every zone) and `eq.world_wide_add_ldon_loss|win|points`, `remove_ldon_loss|win` (`WWLDoNUpdate_Struct`, with the optional status range); `Client:FindMemmedSpellBySlot`, `FindMemmedSpellBySpellID`, `FindEmptyMemSlot`, `GetDiscSlotBySpellID`, `GetNextAvailableDisciplineSlot`, `AutoSplitEnabled`, `GetBandolierName`, `GetBandolierItemName`, `GetBandolierItemIcon`, `GetPotionBeltItemName`, `GetPotionBeltItemIcon`. Fixed vs C++: `GetPotionBeltItemName` for a slot outside the belt builds a std::string from a null pointer upstream (a crash); here it is an empty name. Kept: the cross-zone packets of the other updates use the natural-alignment layout of `czww.rs` while the LDoN ones are packed as `ldon.rs` reads them (all zones are this server, so both ends agree).
- Lua (W4h batch 8): `eq.get_skill_name`, `get_language_name`, `get_body_type_name` ("UNKNOWN BODY TYPE" for an unknown id), `get_ldon_theme_name`, `get_hex_color_code` (the HTML color table, case-insensitive), `get_faction_name` (the `faction_list` row) and `Mob:GetActSpellDuration`, `GetActSpellCasttime`, `GetActSpellRange` (the eq-formulas focus adjustments of the mob). Not ported: `GetActSpellCost` (needs the buff-slot Reduce Mana Cost check and a random draw), `GetActSpellDamage` / `Healing` / `DoTDamage`, `eq.get_inventory_slot_name`.
- Lua (W4h batch 9): the constant tables `ExpSource`, `InventoryWhere` (the `invWhere*` bits) and `ExpeditionLockMessage`, the `Event` names `aa_gained`, `aa_exp_gained` and `read` that lua_general.cpp gives three events besides their handler names, the `valid` / `null` fields of `Door`, `EntityList` and `Expedition`, and `Client:LeaveGroup` (`client_leave_group`: a group of two or its leader leaving disbands).
- Lua (W4h batch 10): `eq.seconds_to_time`, `eq.time_to_seconds`, `eq.is_hotzone`, `eq.is_raining`, `eq.is_snowing`, `eq.set_hotzone`.
- Lua (W4h batch 11): no new code: `Database` and `MySQLPreparedStmt` (`database_api.rs`) were bound already and are now listed by the ledger (`api_list.rs` records both classes).
- Lua (W4h batch 12): `Client:GetHealAmount` and `GetSpellDamage` (the item bonuses' heal amount and spell damage, as `Client::GetHealAmt` / `GetSpellDmg`).
- Lua (W4b batch 5): `Lua_Object` (`EntityList:GetObjectList` / `GetObjectByID` / `GetObjectByDBID`; `GetID`, `GetDBID`, `GetType`, `GetIcon`, `GetItemID`, `GetModelName`, `GetX/Y/Z/Heading`, `IsGroundSpawn`, the position, type, icon, model and item setters (the clients get the object again, as upstream), `ClearUser`, `Close`, `StartDecay`, `Depop`/`Delete`, `Repop`, the entity variable calls), `Lua_Spawn` (`EntityList:GetSpawnList`, `Enabled`, `GetVariance` / `SetVariance`, `RespawnTimer` / `SetRespawnTimer`, `SpawnGroupID`, `CurrentNPCID` / `SetCurrentNPCID`, `GetSpawnCondition`, `GetKillCount`, `SetNPCPointer`), the `Lua_Door` getters (`GetDzSwitchID`, `GetNoKeyring`, `IsLDoNDoor`, `GetClientVersionMask`, `GetDoorParam`, `GetGuildID`, the destination getters; `IsDoorBlacklisted` is false: the NPC pathing that sets it is not ported) and setters (`SetX/Y/Z`, `SetLocation`, `SetSize`, `SetIncline`, `SetDoorName`, `SetInvertState` send the doors again like `DespawnAllDoors` + `RespawnAllDoors`; `SetNoKeyring`, `SetDisableTimer`), `Expedition:GetZoneName`, `GetUUID`, `GetLockouts`, `RemoveLockout`, `UpdateLockoutDuration`, `AddLockoutDuration`, `SetSwitchID`, `RemoveCompass`, and `Group` / `Raid:DoesAnyMemberHaveExpeditionLockout` (the members in this zone). Not ported: `Object:Save` / `VarSave` / `DeleteItem` / `SetID`, `Door:CreateDatabaseEntry`, `Spawn:LoadGrid`, the expedition loot events (`Get/SetLootEventBy*`), `Mob:TryMoveAlong`, `DoMeleeSkillAttackDmg` (needs `DoAttack`'s hit path with the chance modifier), `NPC:MultiQuestEnable` / `IsMultiQuestEnabled` (the multi-quest hand-in paths of `npc.cpp`) and `NPC:SetNPCFactionID` (the faction is read from the shared NPC type).
- Lua (W4c, the four deferred names with call sites): `NPC:MultiQuestEnable` / `IsMultiQuestEnabled` (also the `npc_types.multiquest_enabled` column): a multi-quest NPC keeps its hand-in bucket between trades, the held items matching a requirement (item and count) are flagged, a requirement is checked without using the counts up, a met requirement empties the bucket (`ResetMultiQuest`), returned coin clears the bucket's coin, and the flagged items (id, charges) go to the NPC (`HostAction::MultiQuestItems`) and are added to its loot on death when they are not NoDrop (`NPC::Death`). Kept difference: items of an earlier trade that no requirement matched are not kept (the zone destroys what a trade kept), so with `Items:AlwaysReturnHandins` off they are lost instead of returned with the next trade. `Mob:TryMoveAlong(distance, angle[, send])` of an NPC (FindClosestZ, `LineIntersectsZone`, `GetFixedZ`, then the movement manager's `Teleport`; a client is not moved). `Mob:DoMeleeSkillAttackDmg(other, weapon_damage, skill[, chance_mod[, focus[, can_riposte]]])` (`CanDoSpecialAttack`, skill 67 becomes offense, the focus raise, the bash shield hate, then `DoAttack` with `GetTotalToHit(skill, chance_mod)`; not ported: `GetSpellFuriousBash` and `TryCastOnSkillUse`). `NPC:SetNPCFactionID(id)` (the NPC gets its own copy of its type, so every faction read, the kill faction hit included, sees the new id) and `GetNPCFactionID`. Table-driven live getters and setters (`eq-quest-lua/src/get_api.rs`: one row per Lua name, answered by `QuestHost::mob_get` / `mob_get_str` / `mob_get_list` and changed by `MobOp::Set`, matched in `zone/src/quest_mob_get.rs`) carry the W4c batches: NPC state (`GetAccuracyRating`, `GetAvoidanceRating`, `GetRawAC`, attack delay and speed, follow distance and run flag, keeps-sold-items, spell list ids, prim/sec skill, LDoN trap and lock getters and setters, loot coin setters, `AddCash`, `GetNPCHate`, `GetMaxDamage` with the 40-49 band using the NPC's own level, `GetSwarmOwner/Target`...), Mob state (`GetAC`, `GetATK`, `GetDisplayAC`, `GetHaste`, `GetMana`, the invisibility and see-invisible levels, special ability reads, `GetResist`, class predicates, `CanThisClass*`, pet and owner reads, archetype / class / race plural names), Client profile reads (base stats, face, EXP and percent, AA points, hunger, thirst, money by type, bandolier and potion belt ids, spell book slot, zone flags, scribed spells, learned disciplines) and writes (crystals, platinum, PVP points, hunger, thirst), the Zone row reads (fog, rain and snow, sky lock, lava damage, underworld index, `HasMap`, `HasWaterMap`, `HasWeather`, `IsUCSServerAvailable`, `BuffTimersSuspended`, `IsWaterZone`), the Entity `Is*` and `CastTo*` calls, and the `EntityList` lookups (`GetClientByAccID`, `GetCorpseByName`, `GetDoorsByDBID`, `GetRandomMob/NPC`, `GetShuffledClientList`, `GetGroupByMob`, `GetRaidByID`), signals (`SignalAllClients`, `SignalMobsByNPCID`), `MessageStatus`, `RemoveNumbers`, `MakeNameUnique`, `Fighting`, `CanAddHateForMob`, `DoubleAggro`, `HalveAggro`, `RemoveFromHateLists`, `RemoveFromTargets`, `ReplaceWithTarget`, `DeleteNPCCorpses`, `DeletePlayerCorpses`. Kept C++ quirks: `EntityList:GetNPCsByIDs` answers the NPCs whose type is NOT in the list and `GetNPCsByExcludedIDs` the ones that are (the two upstream calls are swapped); `DoubleAggro` sets the entry's damage, not its hate, to twice the hate; `GetRandomMob/NPC` and the shuffle pick by the clock, not the zone's random. Fixed vs C++: `MakeNameUnique` ignores a name suffix over 299 (the C++ indexes a 300 entry array with it). Also bound in W4c: the `Lua_Spell` columns kept in a boxed `SpellExtra` (the casting texts, deities, distances, area and viral fields, `AEDuration`, `NimbusEffect`...; not bound: `DamageShieldType`, `PowerfulFlag`, the table kept here has no such column); `Lua_Buff` (`Mob:GetBuffs`, `FindBuffBySlot`, `GetBuffSlotFromType`; the root break chance, the virus spread time and the client update flag are not kept, they read 0); the `ItemInst` instance reads (`ItemInfo::ext`: color, attuned, custom data and its string, serial number, task delivered count, the evolving details, bag item count, evolving augment ids) and the type checks (`IsAmmo`, `IsWeapon`, `IsExpendable`, `IsAugmentable`, `IsType`, `IsEquipable`, `IsEvolving`, `GetItemScriptID`, `GetItemLink`, `Clone`); `Item:AugSlotType/AugSlotUnk2/AugSlotVisible(index)`; `Group:GetLeader`, `IsLeader`, `GetMemberRole`, `DisbandGroup`, `GroupMessage` and `Raid:GetLeader`, `IsLeader`, `IsGroupLeader`. Not bound: the calls that change an item instance (`SetCharges`, `SetColor`, `SetAttuned`, `SetCustomData`, `SetPrice`, the evolve setters; a script's item is a copy), `Group` / `Raid` `CastGroupSpell`, `SetLeader`, `SplitExp`, `SplitMoney`, `GetTotalGroupDamage`, `BalanceHP`. Events raised in W4c (where upstream raises them): `crystal_gain` / `crystal_loss` (the script's own crystal calls and the reclaim, with `is_reclaim`), `alt_currency_gain` / `alt_currency_loss` (add and set), `respawn` (the hover respawn into the same zone, with the option and `resurrect`), `charm_start` / `charm_end` (charm effect and fade), `read_item` (books and scrolls, not the item info window; gated by `Quests::event_mentioned`), `command` (an unknown `#command`, with the `say` fallback and the "not recognized" line only when no script answers) and `gm_command` (before a GM command runs), `payload` (the new `SendPayload` of NPCs, clients and the zone), and `timer_start` / `timer_pause` / `timer_resume` / `timer_stop` of a mob's own timers (also `StopAllTimers`; a handler that sets a timer from its own timer event nests at most 8 deep, the C++ has no limit). Also bound: the hate list reads (`CheckAggro`, `GetHateAmount`, the counts, `GetHateListClients/NPCs`, `GetShuffledHateList`, `GetHateTopClient/NPC`, `GetHateRandomClient/NPC`, `GetHateClosest(NPC)`) and the Mob timer reads (`HasTimer`, `GetTimers`, `GetPausedTimers`, `GetRemainingTimeMS`, `GetTimerDurationMS`). The data bucket expiry reads (`GetBucketExpires`, `GetBucketRemaining` of a mob, the account and the zone; a bucket that never expires reads as `0 - now` remaining, as upstream) and `NPC:GetSpawn` / `GetSpawnKillCount`. Client `Sit`, `Stand`, `Duck`, `Freeze`, `UnFreeze`, `SetAnon` (the appearance goes to everyone; the save and the who update of the C++ are not done), `SetHorseId`. Events still not raised (each needs a system the zone lacks or a hot-path hook): `cast_begin` (the cancel path), `hate_list`, `group_change`, `destroy_item(_client)`, `feign_death` (`ClearFeignAggro`), `weapon_proc`, `augment_*`, `enter_area` / `leave_area`, `use_skill`, `consider_corpse`, `merchant_*`, `alt_currency_merchant_*`, `loot_added` (the loot roll runs on a detached NPC), `item_click_client` / `item_click_cast_client`, `entity_variable_*`, `spell_blocked`, `pet_command`, `aggro_say`, `item_tick`, item timers.
- Lua (W4b batch 6, events): `EVENT_DAMAGE_GIVEN` (on the attacker) and `EVENT_DAMAGE_TAKEN` (on the target; a non-zero answer replaces the damage, a negative one makes it 0) with the C++ argument list (`entity_id damage spell_id skill_id is_damage_shield is_avoidable buff_slot is_buff_tic special_attack`, `other`), raised for the final damage in `apply_damage` (damage shields, buff slots and the tic flag are not told apart yet: 0 / -1 / false), `EVENT_CLICK_OBJECT` (player scripts, `e.object`), `EVENT_TARGET_CHANGE` (a client's target changed by `OP_TargetMouse`; `e.other` is the new target or a null mob), `EVENT_DROP_ITEM` (the item's script) and `EVENT_DROP_ITEM_CLIENT` (a non-zero answer from either keeps the item off the ground: it is gone) and `EVENT_NPC_SLAY` (the NPC, or the pet's owner, that killed an NPC or a player). The `EVENT_USE_SKILL`, `EVENT_DESTROY_ITEM_CLIENT` and `EVENT_TARGET_CHANGE` argument tables are filled too (nothing raises the first two yet: the zone has no `Client::UseSkill` and no destroy-item path with a script hook). Raising per hit and per target change is gated by whether any script under the quest directories mentions the event name (read once per name, forgotten at a reload), where the C++ asks `HasQuestSub`.
- Lua (W4b batch 7): `Lua_Corpse` (`GetCharID`, `GetDBID`, `GetOwnerName`, `GetDecayTime`, `IsRezzed`, `IsEmpty`, `CountItems`, `GetWornItem`, `GetItemIDBySlot`, `GetFirstSlotByItemID`, `GetLootList`, `CanMobLoot`; `Lock` / `UnLock` (a player corpse's flag), `SetDecayTimer`, `ResetDecayTimer`, `SetCash`, `RemoveCash`, `RemoveItemByID([quantity])`, `ResetLooter`, `AddLooter`, `AllowMobLoot`; not ported: `Corpse:Bury`, `Summon`), `Lua_Inventory` (`CalcSlotId`, `CalcBagIdx`, `CalcSlotFromMaterial`, `CalcMaterialFromSlot`, `CountItemEquippedByID`, `HasItemEquippedByID`, `CountAugmentEquippedByID`, `HasAugmentEquippedByID`, `GetAugmentIDsBySlotID` from the worn items of the snapshot; a stack in the ammo slot counts 1; not ported: `PutItem`, `PopItem`, `SwapItem`, `PushCursor`, `FindFreeSlot`, `HasSpaceForItem`, `HasItemByLoreGroup`, `HasItemByUse`, `CheckNoDrop`, `CanItemFitInContainer`, `SupportsContainers`, `GetSlotByItemInst`), `ItemInst:GetItemID`, `GetItemType`, `GetPrice` (the item's column), `GetAugmentType`, `GetAugmentItemID`, `GetAugmentIDs`, `IsAugmented`, `ContainsAugmentByID`, `CountAugmentByID`, and `Mob:BuffFadeBySlot` / `BuffFadeBeneficial` / `BuffFadeDetrimental` / `BuffFadeDetrimentalByCaster` / `BuffFadeSongs` and `GetBuffSpellIDs`.

### Beyond the C++: event feed (`crates/eq-events`; `crates/world/src/player_events.rs`) - Rust-only, no upstream counterpart

- Enabled by the config key `server.api.port` (0 or absent = off: nothing listens, `World::events` is
  `None`). Gameplay, packets to the client and the database are the same with it on or off: world publishes
  each ServerOP_PlayerEvent it decodes to the feed and then does with it what it did before (queue for
  `player_event_logs`, Discord webhook to UCS).
- `eq_events::Hub`: a ring of the last 10,000 events (`player_events::FEED_HELD`) and a tokio broadcast channel
  of 1,024; numbers from 1 per world run. A reader of `GET /events` (server-sent events) that falls more than
  1,024 behind is caught up from the ring, each event once and in order. `since=` / `Last-Event-ID` replay
  from the ring; a number the run has not reached counts as an earlier run and gets the whole ring.
- Routes: `GET /events`, `GET /events/recent`, `GET /events/info`; filters `type=`, `character=`, `zone=`.
  127.0.0.1 only, no authentication (the events carry account names and, with `Say` on, chat).
- Limits: only the types enabled in `player_event_log_settings` (16 of the 58 start off, `Killed NPC` 44
  among them); with `Logging:PlayerEventsQSProcess` on the zones send to queryserv and world's feed is empty.
- Tests: 6 in `crates/eq-events` (names, the JSON line, ring and filters, the two JSON pages and the stream
  over a real connection, a reader 3,000 events behind); 2 in world (the config key, a packet reaching the
  feed with the zone's names); the eq-bot scenario `group3_a_summoned_npcs_corpse_can_be_looted` reads the
  GM's two commands from the feed of the booted stack.

### Beyond the C++: bazaar pages (`crates/world/src/bazaar_api.rs`) - Rust-only, no upstream counterpart

- On `server.api.port`, next to the event feed: `GET /bazaar/listings`, `/bazaar/items`, `/bazaar/items/{id}`,
  `/bazaar/buylines`, `/bazaar/sales`. JSON, 127.0.0.1 only, no authentication.
- Read-only: 8 `SELECT` statements over `trader`, `items`, `character_data`, `buyer`, `buyer_buy_lines`,
  `buyer_trade_items` and `player_event_logs`. Text from the address goes into them through `Strings::Escape`
  (`eq_db_repos::escape`), with `%` and `_` of a name search taken as the characters.
- Sales come from `player_event_logs`: type 38 (the buyer's row of a trader purchase; 39 is the trader's row of
  the same sale and is not read) and type 53 with a status that starts `Successful`, the buyer's row only (one
  zone logs a barter sale for both sides). At most the newest 20,000 rows per request.
- Tests: 5 unit tests (the query string, quoting, the statements, an event row as a sale, the stats) and 1
  against scratch copies of the 7 tables over a real connection (it needs `EQEMU_SERVER_DIR`); the eq-bot
  scenarios `group2_bazaar_trader_buy` and `group4_barter_buy_line_and_sale_between_two_bots` read the
  listing, the buy line and the logged sale from the pages of the booted stack.

## Open items
- Tried and reverted: prefetching the OP_ZoneEntry reads when world admits the client (soak 25 bots, 3 min: no gain in the handler or the tick max).
- ServerOP_CZ*/WW* (`czww.rs`): message, marquee, signal, entity variable, move, spell (cast/remove, and the pet under Zone:AllowCrossZoneSpellsOnPets), dialogue window (`dialogue_window.rs`) and task update (assign, activity update/reset, enable, disable, fail, remove). Targets: character id, group, raid, guild, expedition (= the dynamic zone id), character name, NPC type; world wide by status range. Senders: every `eq.cross_zone_*` / `eq.world_wide_*` of lua_general.cpp (LDoN cross-zone/world-wide senders are also bound, see W4h batch 7), sent to world as the packet the C++ builds. Not ported: bots and mercenaries. Entity variables are kept in `quest_prox.npc_vars` (and read/cleared through `Mob:GetEntityVariable` / `GetEntityVariables` / `ClearEntityVariables`).
- Dialogue window (`dialogue_window.rs`, from dialogue_window.cpp and its color and animation tables): saylinks are plain `[text]` (like `eq.say_link`), a `]` before a `[` ends the bracket search (the C++ loops forever), and `OP_PopupResponse` is handled (see "Client opcodes of the second audit's first packages"): a button says the stored response and raises `event_popup_response`. `Client:DialogueWindow` / `DiaWind` Lua bindings are ported (W4i batch 20).
- Task enable/disable (`ClientTaskState::enabled_tasks`, loaded from character_enabledtasks): kept and saved; `eq.is_task_enabled` / `eq.enabled_task_count` are bound (W4h/W4i). Shared tasks are ported (see "Zone and world shared tasks"); `fail_task` handles task and quest slots only.
- ServerOP_CZMove: the C++ copies `std::string` members into the packet as raw bytes (undefined behavior across processes). Here the packet has a fixed layout (`czww::CZ_MOVE_SIZE`); a numeric client or zone name is ignored, but an empty one is not (the C++ drops every packet with an empty name, which would make the character kinds unusable).
- `worldops.rs`: ServerOP_ZonePlayer (was a no-op), GMGoto, KillPlayer (sends OP_GMKill), Revoke, FlagUpdate (reloads the account status), CameraShake, VoiceMacro, SpawnStatusChange, UpdateSpawn. QGlobalUpdate/Delete need nothing (quest globals are read from the table, not cached); SpawnPlayerCorpse, RefreshCensorship and RaidNote are ported (see "Profanity, garbling and raid notes"). Ported since: HotReloadQuests, Petition, LFG/LFP matches, parcels, bazaar/trader messaging, guild tribute, shared tasks and adventures (LDoN).
- Entity refactor, step 2 done: the NPC map lives in `EntityList` (`entity.npcs`; `NpcList` keeps the spawn limits and queue), clients, NPCs, corpses, doors and objects draw ids from the one `EntityList::get_free_id` (`get_free_id_with` and `add_client_with` are gone), and `Server::remove_entity(id, decay)` is the one removal path for a client, NPC or NPC corpse: out of the maps, `clear_combat_target` (targets, hate, casts, buffs, pets, trades), quest timers, spawn limit, the delete packet, and the id back to the pool once. Two-phase callers use `take_npc`/`detach_entity` then `release_entity_id` (was `delete_combat_spawn`) when a corpse takes the id over. Step 3 as a debug check: `assert_scrubbed` (debug builds) fails if a client or NPC still targets, hates or trades with a removed id; ids stay plain u16. World objects (ground spawns, temporary objects) go through `remove_entity` too; doors are never removed.
- Entity refactor, step 1 done: `MobState` (`mob.rs`) is the C++ `Mob` base class and is owned by `Client` and `Npc` (`c.mob`, with `Deref` so `c.position` still works): identity, position, HP/mana/endurance (current and max), `buffs`, the `casting` state (an NPC's spell-list cast is a `spells::Cast` too) and one `Combat` struct (target, hate list, attack/ability timers, stun, dead flag; a client uses no hate list, an NPC no faction cache). `EntityList::mob_ref/mob_mut` (and `Server::mob_mut`) reach it for either kind; `pp` is the wire/DB profile only: HP, mana and endurance are copied from the mob at save and the mob is set from `pp` at zone-in (no mirrored HP field). Collapsed: buffs access, heal HP, stun timer, the `clear_combat_target` scrub (`MobState::detach_entity`), the formula `Mob` snapshot's shared part, NPC spell casts.
- Entity refactor (steps 1 and 2, see "Entity refactor" above) is done: shared `MobState`, NPCs in `EntityList`, one id allocator, one
  `Server::remove_entity` path (clients, NPCs, corpses, world objects), debug-only `assert_scrubbed`. HP, mana, endurance, buffs, casting and combat
  state now live in `MobState` too (step 1 finished). What remains: client-only and NPC-only branches that mirror different upstream
  classes (melee tick, death, loot, pets, `spell_affects`) stay split; ids are plain u16 (no generation: the debug check is the only guard); doors are never removed; the `assert_scrubbed` list covers targets,
  hate and trades only (a new entity-holding subsystem must add itself to `clear_combat_target` and to that check). Standalone `rust-zone` keeps one zone per process (while `rust-server` hosts multiple zone threads in one process);
  new handlers that need the database use the `deferred`/`quest_pending` pattern instead of awaiting mid-handler.
- The public `shared_memory` writes the UPSTREAM layout. A server built from a different layout must use its own shared_memory (see `SharedLayout` in the README).

## Known test flakes
- world `servertalk_hub::hub_and_loginserver_link` fails often ("no message" from a fake connection after ~0.3 s); it also fails in about 3 of 8 runs alone (checked on pre-merge main babdfe8 as well), so it is a timing race in the test, not load. Rerun it. Not investigated yet.

## Upstream C++ bugs found while porting (not reported upstream)
- zone: `DoParcelSend` trusts the packet's quantity for a money parcel (coin creation) and for a stack (item creation), and
  sends an item the removal cannot reach (kept and sent); the evolve XP transfer accepts one item as both sides
  (duplicate).
- queryserv: LFGuild name/comment SQL injection.
- queryserv: expired LFGuild entries only removed when the DELETE fails.
- ucs: mail status changes do not check ownership.
- loginserver: password-hash upgrade is undone by a later save; the healthcheck never connects.
- eqlaunch: a dead zone process can call into a deleted zone object.
- common/net: DaybreakConnection::ProcessDecodedPacket recurses into Combined/AppCombined/Packet/
  Fragment payloads without a depth limit (stack overflow from an unauthenticated peer).
- world: hard character delete clears `guilds`/`instance_list_player` rows by the character id (fixed in the port: a delete could remove an unrelated guild);
  ghosted launchers are freed while their connection stays registered; unbounded `strcpy`s of
  names from zone packets; GetAccountIDFromLSID pastes the loginserver name unescaped.
- zone: ServerOP_KickPlayer with no name and no account id reads an uninitialized pointer;
  LoadCharacterSpellBook accepts slot 720 (past spell_book); GetMailKey throws on a short key;
  GetClosestZonePoint mixes squared and unsquared distances; a character load query that fails at
  zone-in (currency, binds, character data) leaves zeros in the profile that the next Save writes.
- zone: PathfinderNavmesh::FindPath passes 2048 as the size of 256-entry stack arrays (overrun on long paths); LineIntersectsZoneNoZLeaps can loop forever (|coord| > 32768); water V1 and Map V2 loaders trust every count/index in the file.
- zone formulas: `CalcSpellEffectValue_formula` 138 divides by zero; `Client::CheckDoubleAttack` reads the Speed of the Knight table out of bounds; `CheckTripleAttack` (classic) and `ResistSpell` (soft cap) read uninitialized locals.
- zone AA: `SendAlternateAdvancementPoints` writes one `aa_list` entry per purchased ability with no bound (240 in the emu struct); `LoadAlternateAdvancement` does the same into `m_pp.aa_array`; a looping `next_id` chain hangs `Zone::LoadAlternateAdvancement`.
- zone tradeskills: `Object::HandleCombine` for a transformation mold reads the instance it just deleted and logs a null instance for an empty mold.
- zone items: `InventoryProfile::SwapItem` between a container and one of its own bag slots frees
  the bag while its content is still mapped (use-after-free) or destroys it; `DeleteItem`/`PutItem`
  on `slotCursor` pop and leak the next queued cursor item; `Client::SwapItem` from a world slot
  with no tradeskill container dereferences a null source after destroying the destination item;
  `SaveCursor` stores queued cursor items in the slots of the cursor bag's contents;
  `RemoveDuplicateLore` and `IsAugmentSlotAvailable` shift by more than the type width (UB); a
  failed inventory query at zone-in looks like an empty inventory, and later saves overwrite the
  stored rows.

- Tests bind loopback only: every test and helper uses 127.0.0.1; every program has one optional, Rust-only bind address (default 0.0.0.0 like C++): loginserver `general.bind_address`, world `server.world.bind_address` (servertalk TCP and client UDP), zone `server.zones.bind_address`, ucs `server.ucs.bind_address`, queryserv `server.queryserver.bind_address`. Tests and harness configs set 127.0.0.1.

## Synchronous mutable queries of the quest thread

A script's `Mob` call that draws from the zone's random numbers or changes the zone (`GetActSpellDamage`,
`GetActDoTDamage`, `GetActSpellHealing`, `GetActReflectedSpellDamage`, `CheckAggroAmount`,
`CheckHealAggroAmount`, `IsImmuneToSpell`) runs on the zone thread while the script waits
(`Back::AskMut`, `QuestHost::mob_query_mut`, `Server::quest_mob_query_mut`), so each draw takes its turn in the
zone's random stream as in the C++. The actions the script queued before the call are handed over with it and
go through `quest_apply` first (chat lines, variables, tasks apply at once; the `Action::Do` host actions,
AddExp and Summon still wait for the flush after the event, as for every other read). An event raised
while such a call is answered is skipped (`Quests::in_ask_mut`), so the two threads cannot wait for each
other. `Server.quests` is an `Arc<Quests>` so the event code can pass `&mut Server` to the round trip.
Not ported: `from_buff_tic` of `GetActDoTDamage` / `GetActSpellHealing` (the tick flag is fixed as in the zone's own casts).
- Lua (W4i batch 19): `Client:IsMedding`, `InZone`, `GetAggroCount`, `GetGuildPublicNote`, `SetGMStatus` (the account status, then `UpdateAdmin(true)`), `UpdateAdmin([from_database])` (the status read back into the client; the GM queue and `UpdateWho` have no zone counterpart to call).
- Lua (W4i batch 20): `Client:DialogueWindow` / `DiaWind` (`dialogue_window`), `SendWebLink` (OP_Weblink), `BreakInvis` (`Client::BreakInvis`: the invisible kinds, hiding and the others' SpawnAppearance), `ResetLeadershipAA`, `ResetAlternateAdvancementRank`, `UseDiscipline` (the OP_CastSpell path of the discipline slot, `UseDiscipline` itself: the Lua call returns whether the discipline is learned, the checks and the cast run after the script, so a refusal by the checks is not in the return value), `SetEXP(set_exp, set_aaxp[, isrezzexp])` (the AA points, level and message part of `Client::SetEXP` is `death::set_exp_and_aa`, shared with AddEXP). Kept C++ quirk: the gained amounts of the SetEXP message are unsigned differences, so an AA gain together with an experience loss shows a huge experience amount with `Character:ShowExpValues` on.
- Lua (W4i batch 21): `Client:SetStats` / `IncStats` (OP_IncreaseStats; kept C++ quirk: `IncStats` adds in uint32, so a decrease below zero wraps and lands on 255), `ClearXTargets` (`clear_xtargets`, shared with `#clearxtargets`), `ResetTrade` (the cancel path of `finish_trade`), `SetMaterial`, `DyeArmorBySlot` (4 or 5 arguments), `SetPrimaryWeaponOrnamentation` / `SetSecondaryWeaponOrnamentation`, `ApplySpellRaid`, `SetSpellDuration` / `Group` / `Raid` (the list of `Client::GetApplySpellList` without bots; the buff level is not passed on, as in `ApplySpell`), `TGB`, `GetTargetRingX/Y/Z`, `GetRawItemAC`, `CalcATK`.
- Lua (W4i batch 22): `Client:GetInventorySlots`, `GetCorpseItemAt` (the saved corpse's item of the equipment slot), `GetAugmentIDsBySlotID`, `GetRaidOrGroupOrSelf([clients_only])`, `CanEnterZone(short_name[, instance_version])` (the name is looked up beside the zone, `can_enter_zone_id`), `Escape` (`client_escape`: the NPCs drop the client from their hate and the client turns invisible).
- Lua (W4i batch 23): `Client:LockSharedTask`, `EndSharedTask` (ServerOP_SharedTaskLock / SharedTaskEnd to world, nothing without an active shared task), `QuestReadBook`, `ReadBookByName` (OP_ReadBook with window 255; the books table's text garbled by the language skill), `SendToInstance` (the bucket "<type>_<owner>_<identifier>_<zone>" holds the instance id; written over `eq.create_instance`, `AssignToInstance` and `MovePCInstance`; one failure message for both of the C++'s).
- Lua (W4i batch 24): `Client:CalcPriceMod(other[, reverse])` (Fixed vs C++, memory safety: `CalcNewPriceMod` casts `other` to an NPC unchecked, a null or non NPC other gets 1.0, or the classic formula's 0.8 base), `CheckIncreaseSkill`, `CheckSpecializeIncrease`, `GetSkillTrainLevel` (Kept C++ quirk: `SkillCaps::GetSkillTrainLevel` looks up the same key in every pass of its loop, so it answers 1 when the class has a cap row for the skill at `Character:MaxLevel` and 0 otherwise), `OpenLFGuildWindow`, `SendOPTranslocateConfirm`, `UpdateGroupAAs`, `SendGMCommand` (queued, run by the main loop after the quests: the Lua call returns true for a text, the C++'s answer, that the command was found and allowed, is not known when the script runs), `ReloadDataBuckets` (true: every bucket call reads the table, there is no cache).
- Hooks (ranged skill): `ZoneHooks::ranged_skill(client, range_item)` names the skill whose value a client's ranged shot reads (to-hit), skills up and caps on instead of Archery's (damage, crits and per-skill bonuses stay Archery's); `ZoneHooks::extra_skills()` adds skill ids past `HIGHEST_SKILL` (the profile has 100 slots) that training, `#set skill`, `#showskills`, `#myskills`, `#maxskills` and `check_increase_skill` then accept (`Server::highest_skill`). Stock: none, Archery as C++.
- NPC::MoveTo (fixed, a port bug): the destination z is fixed with `GetFixedZ(dest)` at its default z_find_offset of 5 (it was 0): a script that walks an NPC to `FindGroundZ` (a spot that is already ground z) put it on the floor under that floor in a zone with levels one above another.
