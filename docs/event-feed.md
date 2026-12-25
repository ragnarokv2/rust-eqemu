# Event feed

Not in the C++, and nothing in the game changes with it: world can publish every player event it receives
from the zones (the same events upstream writes to `player_event_logs`) as a live feed over HTTP, so that a
tool outside the server can react while it happens. It is **off by default**; with no port configured nothing
listens. It is set in the server config file (the same port serves the [bazaar pages](bazaar-pages.md)):

```json
{ "server": { "api": { "port": 9200 } } }
```

| Route | Answer |
|---|---|
| `GET /events` | server-sent events: one `id:` (the event's number) and one `data:` (a JSON object) per event, as they happen |
| `GET /events/recent` | a JSON array of the events world still holds, oldest first (`limit=` keeps the newest N, 100 without it) |
| `GET /events/info` | `{"stream", "next_seq", "held", "capacity", "listeners"}` |

Filters, on `/events` and `/events/recent`: `type=` (names or numbers, comma separated: `type=LOOT_ITEM,31`),
`character=` and `zone=` (short name), without regard to case. `since=N` on `/events` first sends the held
events after number N; a reader that reconnects with the `Last-Event-ID` header (a browser's `EventSource`
does) gets what it missed the same way. World holds the last 10,000 events in memory; numbers start at 1
when world starts, and `stream` (world's start time) tells a reader that they started again.

One event:

```json
{"seq":7,"time":1796350489,"type":"LOOT_ITEM","type_id":14,"type_name":"Loot Item","account_id":3,
 "account":"someaccount","character_id":12,"character":"Soandso","guild_id":0,"guild":"","zone_id":45,
 "zone":"qcat","zone_name":"The Qeynos Aqueduct System","instance_id":0,"x":-371.0,"y":329.0,"z":-38.2,
 "heading":0.0,"data":{"item_id":1001,"item_name":"Cloth Cap","charges":1,"npc_id":45001,"corpse_name":"a_rat"}}
```

`data` is the body the zone made for that type, the one upstream stores in `player_event_logs.event_data`.
`type` is `type_name` in capitals with `_` between the words.

```sh
curl -N 'http://127.0.0.1:9200/events?type=LOOT_ITEM,DEATH'
```

Three limits:

- Only event types that are switched on reach the feed, as with the log: of the 58 types, 16 start off
  (among them `Say` 29, `Skill Up` 23 and `Killed NPC` 44; `Killed Named NPC` 45 and `Killed Raid NPC` 46
  start on). The switch is `event_enabled` in `player_event_log_settings`.
- With the rule `Logging:PlayerEventsQSProcess` on (off by default) the zones send their events to queryserv
  and not to world, and the feed stays empty.
- The feed is bound to 127.0.0.1 only and has no authentication: it carries account names and, when `Say`
  is on, what players say. A tool on another machine needs a reverse proxy that adds the access control.

The code is `crates/eq-events` (a ring of the last events and a broadcast channel; axum, as the metrics
page) and `World::player_event` in `crates/world/src/player_events.rs`.
