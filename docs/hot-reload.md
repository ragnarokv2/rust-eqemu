# Hot reload

Not in the C++. Nothing reloads unless asked. For a GM or a modder: `#reload quests` loads the quest scripts again in the
running zone (Lua timers survive, nobody is disconnected), `#reload quests reset` also drops the timers,
`#reload quests hard` is the C++ behaviour (script thread rebuilt), and `global` after any of them asks world to do it in
every zone. For a server owner: [docs/modding.md](modding.md). Setting `server.zones.quest_watch` to `true` in `eqemu_config.json` makes a zone reload a quest script
as soon as its file changes. `#reload rules|spells|items|npctypes` swap that content live (also with `global`), `#reload status` says what is running. What reloads and what still needs a restart: see "Hot reload" in
[PORTING_STATUS.md](https://github.com/ragnarokv2/rust-eqemu/blob/main/PORTING_STATUS.md).
