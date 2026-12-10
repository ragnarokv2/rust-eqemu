# B2: the Bot mob

C++ 1d9cb5c: `zone/bot.cpp` (`Bot::Bot` 39-485, `FillNPCTypeStruct` 671, `Spawn` 3617, `FillSpawnStruct` 3816,
`LoadBot` 3890, `Camp` 6981, `Depop` 3595, `Save` 1399), `zone/bot_database.cpp` (`LoadBot`, `SaveBot`,
`LoadStance`, `SaveStance`).

Layout: `crates/zone/src/bot/` (`mod.rs` BotState, `db.rs`, `spawn.rs`). A bot is an `Npc` with
`bot: Some(Box<BotState>)` (C++ `Bot : NPC`), in `entity.npcs`; `Npc::fill_spawn_struct` applies
`Bot::FillSpawnStruct` when `bot` is set. Commands go in `bot/commands/` (the commands worker).

Done: BotState, NPC type from `bot_data` (the saved stats are not read back: upstream quirk), load, spawn
(owner check, position, spawn packet, "saved."), save (`bot_data` update + `bot_stances` replace), camp, depop.
Not yet: group/raid on spawn and zoning (B7), worn items in the spawn packet and `GenerateBaseStats` (B4),
spell list and pet (B6/B7), buffs/timers/settings save, zone with the owner.
