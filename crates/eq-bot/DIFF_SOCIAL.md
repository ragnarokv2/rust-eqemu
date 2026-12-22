# DIFF_SOCIAL: NPC AI, groups, raids, guilds and tasks, C++ against Rust

`tests/diff_social/` (in the `diff_cpp` test binary) plays scripted bot scenarios against the vanilla C++ servers
(upstream 1d9cb5c) and the Rust servers, one stack after the other on the same scratch database, and compares what
every bot received **per step** (and the database rows afterwards). It needs the same variables as the other
`diff_cpp` scenarios (`EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN`, `EQBOT_CPP_SRC`; see `DIFF.md`) and skips without them.

```
cargo test -p eq-bot --test diff_cpp diff_social:: -- --nocapture --test-threads 1
```

A scenario is a list of steps (`Scenario`, `Ctx::step(label)` in `tests/diff_social/mod.rs`). A step ends with a wait
for the servers to answer and cuts every bot's packet capture; the packets of a step are compared per opcode with
`diff::compare` and the masks of `diff_cpp.rs` plus the ones in `social_masks()`. What is not a packet (where an NPC
stood, whether it hit the bot) is recorded with `Ctx::note` and compared as text. A step whose label starts with `~` is
printed and not judged. `Scenario::open` lists the steps with a **known, unfixed** divergence (printed as `OPEN`; a
listed step that agrees fails the test, so the list cannot go stale). Knobs: `EQBOT_SOCIAL_ONLY=rust|cpp` (one stack),
`EQBOT_SOCIAL_KEEP=1` (keep the C++ folder with its logs), `EQBOT_SOCIAL_LOG_CATS="3, 80"` (the C++ zone logs aggro and
hate list), `EQBOT_SOCIAL_DUMP=<dir>` (the first differing packet of each opcode, both sides, as `.bin`). The report of an
unexplained difference prints the packet order of both sides (`word:length:last letter`) and the text of message packets.

## Masks and ignored packets (each with its reason)

- `NOISE`: `OP_ClientUpdate`, `OP_HPUpdate`, `OP_ManaUpdate`, ... timing and regeneration, spawn/despawn traffic, target
  change packets (`OP_TargetHoTT`, `OP_TargetBuffs`).
- `OP_MobManaUpdate`, `OP_MobEnduranceUpdate`, `OP_MobHealth`: counted only in steps whose label has `join` (the
  group sends them on purpose there); elsewhere a member's regeneration moves them when its own timer says.
- `OP_TaskDescription` start time (the time of acceptance, each stack's own clock); `acceptedtime`, `cur_hp`, `mana`,
  `endurance` columns.
- AI scenarios also ignore the packets of a fight (`OP_Damage`, `OP_Stun`, `OP_AggroMeter*`, `OP_PlayerState*`,
  `OP_MoveDoor`, the GM window a target opens): the damage rolls are random, the notes say who hit whom.
- The group masks of `diff_cpp.rs` (the leadership update shares one buffer in the C++) stay as they are.

## Scenarios and results

| scenario (test) | what it does | result |
|---|---|---|
| groups (`cpp_and_rust_agree_on_group_membership`) | 3 bots: invite, decline, accept, invite a member, group say, make leader (by a member, by the leader), kick with a target, leave, leader leaves a group of 2 and of 3, leader leaves with itself targeted, leader disbands | **agrees** on every step and in the database rows (after the fixes below) |
| raids (`cpp_and_rust_agree_on_a_raid`) | a group joins a raid by invite, lock, unlock, loot types, looters, move to a group, groupless, assist and marker delegation, make leader (by a member, by the leader), remove, leave | **agrees** on every step and in the database rows |
| guilds (`cpp_and_rust_agree_on_guild_membership`) | `#guild create`, invite, decline, accept, guild chat, promote, demote (and by a recruit), leader change, remove, leave, `#guild delete` | the **database rows agree** (guild, members, ranks); the packets are **open** in 12 steps |
| tasks (`cpp_and_rust_agree_on_tasks`) | a Lua giver offers a quest and a task (`eq.task_selector`), accept (not offered, offered, twice), speak-with activity, abandon, `AssignTask`, a shared task offer, invite, leader, quit | **agrees** after the fixes below; see the limits |
| aggro (`cpp_and_rust_agree_on_who_aggros`) | 10 NPCs around a standing bot: KOS in range, out of range, gray, green and red cons, no faction, `always_aggro`, an ally, a radius edge from both sides | **agrees**: the same NPCs hit the bot (in range and not gray), no other |
| social aggro (`cpp_and_rust_agree_on_social_aggro`) | the bot hits an ally NPC; which of 7 neighbours come: same faction near, far, other faction, no faction, level 60, gray, "no assist" ability | **agrees** (same four come, same four stay) |
| flee (`cpp_and_rust_agree_on_fleeing`) | `#damage` an NPC to 40 %, then 30 % or (the two that do not flee there) 20 %: default, `FleePercent`, `AlwaysFlee`, `FleeingImmunity` | agrees above the flee threshold; **fleeing itself is not measured** (below) |
| leash and tether (`cpp_and_rust_agree_on_leash_and_tether`) | KOS NPCs pull, the bot walks 360 units away: plain, `Leash 100`, `Tether 100` | **agrees**: the plain one follows, the leashed and tethered stay home |

### Rust bugs found and fixed (each with a unit test in `crates/zone`)

1. **A group join sent the wrong packets** (`Client::GroupFollow`, client.cpp:5052; `Group::AddMember`,
   groups.cpp:288). C++: the members already there get a join packet (with the leader's ranks); the inviter and the
   joiner each get `ZoneDatabase::RefreshGroupFromDB` (`OP_GroupUpdate`/`OP_GroupUpdateB`, the roles and
   **`OP_SetGroupTarget`**), the joiner's percents come twice, and no leadership-only update goes out
   (`SendLeadershipAAUpdate` is not on the join path). Rust sent the whole group to every member and no
   `OP_SetGroupTarget`. Fixed in `handle_group_follow`; the refresh reads the group from memory because the zone's group
   writes are queued (`refresh_group_from_memory`, `gmcmd_gap_a.rs`). Test:
   `a_join_sends_what_add_member_and_the_group_refresh_send` (groups.rs).
2. **Leaving a group or raid sent no `OP_XTargetResponse`**. `Client::LeaveGroupXTargets` / `LeaveRaidXTargets`
   (client.cpp:7869, 7885) call `RemoveAutoXTargets`, which sends one packet for each of the five auto slots, held or not.
   New `remove_auto_xtargets` (xtargets.rs) at the group leave, group disband and raid remove. Test:
   `leaving_a_group_clears_every_auto_xtarget_slot_on_the_wire`. A member that stays also got a leadership update after a
   leave; upstream's `DelMember` sends the others only the leave packet (removed).
3. **A raid leader change did not resend the ranks** (`Handle_OP_RaidCommand` `RaidCommandMakeLeader`,
   client_packet.cpp:13120-13128: `SendAllRaidLeadershipAA`). The raid sync sent them only when they had changed.
4. **Accepting a task**: `AcceptNewTask` opens the task window (`SendSingleActiveTaskToClient(..., true)`,
   task_client_state.cpp:2212) and says `YOU_ASSIGNED_TASK` (3472) as a string id with the title (2214); Rust left the
   window shut and sent a plain text line. **A finished activity** sends "Task Stage Completed" and then the whole task
   again (description and every activity, 907-911); Rust sent the activity packets only. Test:
   `an_accepted_task_opens_the_window_and_a_done_activity_resends_the_task` (task_manager.rs).
5. **`OP_SharedTaskAddPlayer` without a shared task** is answered with the system line "You could not use this command
   because you are not currently assigned to a shared task" (client_packet.cpp:16572); `RemovePlayer` and `MakeLeader`
   stay silent (16520, 16612). Rust was silent for all three. Test: `member_commands_are_relayed_to_world` (extended).

### Open (differences found and not fixed)

- **Guild notifications.** The database agrees (guild, members, ranks, leader), the packets do not. In the run:
  `#guild create` sends the C++ creator only the "Guild Created" line, Rust adds `OP_GuildMOTD` x2, `OP_GuildMemberList`,
  248 `OP_GuildUpdate`, 4 `OP_GuildsList`, tribute packets and others, and 2 `OP_GuildsList` to the other players. A
  join: C++ sends each existing member one `OP_GuildMemberAdd` and the new member its guild once (`OP_GuildMOTD` 1,
  `OP_GuildMemberList` 1, `OP_GuildUpdate` 250); Rust sends no `OP_GuildMemberAdd`, and the new member gets
  `OP_GuildMOTD` 3, `OP_GuildMemberList` 2, `OP_GuildMemberDetails` 3, `OP_GuildUpdate` 498 while each existing member
  gets a refresh too. A rank change (`promote`, `demote`): C++ `OP_SetGuildRank` only, Rust `OP_SetGuildRank` plus
  `OP_GuildMOTD`, `OP_GuildMemberList` and 2 `OP_GuildUpdate`. A removal: C++ `OP_GuildMemberDelete` to the guild,
  Rust a refresh. `#guild delete`: C++ `OP_GuildDeleteGuild`. So Rust refreshes the whole guild where the C++ sends the
  member packet. Not a bug, listed for completeness: guild chat goes through the UCS in the C++ (not started by the
  harness; the speaker gets a string id) and is delivered by the zone in Rust. A port of this means moving the Rust
  guild code from "refresh all" to the C++ per-event packets (`guild_mgr`, `Client::SendGuild*`); not done in this pass.
- **Fleeing is not measured.** The scenario keeps every NPC that can flee at or above `Combat:FleeHPRatio` (25 %): the
  harness loads no zone maps, and the C++ zone crashes when an NPC starts to flee without one (`Mob::CalculateNewFearpoint`,
  fearpath.cpp:370, `zonemap->FindCeiling` on a null map); the Rust NPC runs off. The `FleePercent` and
  `FleeingImmunity` NPCs go to 20 % and stay: `GetFleeRatio` takes the ability's level (1), not its parameter
  (fearpath.cpp:29). The scenario proves `#damage`, the hit point reports, those two and that the stacks agree above the
  threshold, not that fleeing agrees.
- **Tasks: not reached.** The shared task offer (`eq.task_selector({shared task})`) answers with a message on both stacks
  and creates no task, so the shared invite, leader and quit steps ran against "no shared task" (equal on both now,
  after fix 5). The reward path (explore box, cash and experience) and the completed-task list are not played.
  Raising the bot's level or group may be what the shared offer wants (level limits of the task row).
- **Hate list order** (two players on one NPC) is covered statistically by `DIFF_COMBAT.md` area 4; no separate
  scenario here.
- **Raid rank packets outside the played steps.** Upstream also resends the ranks to everybody when the raid leader
  zones in (client_packet.cpp:605) and on a leadership AA purchase that changes nothing (12249); Rust does not
  resend them there.
- The raid `RaidMOTD` / `RaidNote`, group roles (tank, assist, puller) and marking, extended-target requests and
  group mentoring were not played.

## Harness notes

- The scenario NPCs are clones of a stock NPC of the zone with `underwater = 0` (the stock first NPC of qcat is a
  fish: an underwater-only NPC never aggros a land player; found when the first aggro run showed no NPC aggroing on
  either stack).
- `eq.task_selector`, the quest giver and the GM bots need the quest folder of both stacks (`write_quests`) and the
  Rust copy's extra tables (`extra_tables`); a GM bot logs in again after its account status is set (the Rust world
  reads it at the login).
- `findi` is not defined without the stock `lua_modules`; the giver's script uses `string.find`.
- The tests take 4 to 5 minutes each (two stacks, a database copy); the whole module is about 50 minutes.
