# ADR 0004: an idle zone asks world before it shuts down

Status: Accepted
Date: 2026-12-23

## Context
World routes a player by its own list of booted zones, and a zone counts only the clients connected to it
(`Zone::Process`, `ZSList`, `ZoneServer::SetZone`). A player sent to a zone while it decides to sleep, or while its
shutdown saves run, never arrives: nothing answers and nothing is logged. Upstream has the same race. Affects
`zone` and `world`.

## Decision
The zone and world agree on the end of a zone with one Rust-only message, `ServerOP_ZoneEnding` (0x5A5A, one byte:
0 staying, 1 ending and then asleep, 2 ending and then gone).

- An idle zone sends 1 or 2 and waits for world to echo it. The link is FIFO, so everything world sent before is
  there by then: somebody on the way keeps the zone up, and it sends 0.
- From that message world holds the zone's clients. It lets them in when the zone reports that it let go
  (`SetZone(0)`, or the link closes), which boots the zone again.
- A zone that has shut down ignores `ServerOP_ZoneIncClient` until the next `ServerOP_ZoneBootup`, and disconnects
  a client that still connects. C++ (`zone/worldserver.cpp:642-646`) boots the zone in place instead. World may have
  sent the message before it read that the zone was ending, and may have booted the zone in another process since:
  a boot here would make a second copy.

## Consequences
- A client is held no longer than `World:ZoneAutobootTimeoutMS`, then it gets "zone unavailable".
- A world that does not answer in 10 s (stalled, or the C++ world) is not waited for.
- A forced shutdown (`#zoneshutdown`, signals) does not wait. World admits again the character-select logins it got
  no answer for. A zone-to-zone client already on its way gets no zone: it is disconnected, or, if the zone's
  process is gone, times out on its own.

## Rejected
- Booting the zone again in place when a client arrives: world has already heard that it sleeps and can boot a
  second copy elsewhere.
- A longer `zone.shutdowndelay`: it only moves the moment.
