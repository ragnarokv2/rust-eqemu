# ADR 0002: a zoning client's packets are handled when they arrive

Status: Accepted
Date: 2026-12-22

## Context
The C++ world and zone take client packets once per 32 ms loop, and a stream holds small answers to the next
60 Hz tick. A zoning is a row of round trips (`eq-bot`'s `zoning_latency` lists them), so these waits were most of
its time: about 240 ms into a running zone, about 35 ms without them. Affects `zone`, `world`, `eq-stream`.

## Decision
World handles every client's packets when the datagram arrives; a zone does so only for a client that is entering,
or whose queue holds OP_ZoneChange, and both send the answer without holding it for the stream tick.

## Consequences
The order of the packets of one stream is unchanged; these rules make up for the order between sources and must stay:
- a zone takes OP_ZoneEntry early only when world's admission for that name is there and unused (handled
  without one, it is dropped for good); otherwise the tick takes it, as before;
- a client still in a zone is served early for its OP_ZoneChange only, so that the OP_LogoutReply that
  answers its OP_DeleteSpawn stays behind world's OP_ZoneChange reply;
- the zone saves the whole character, not only the row, before it asks world for the next zone: the next zone
  no longer starts late enough for the save of the client's removal to be in time;
- a client whose zone change was granted leaves as a zoning client however the old zone sees its end first
  (OP_DeleteSpawn, the stream closing, world's drop): world answers faster than the old zone's tick, and the
  disconnect branches would take it out of its group.

## Rejected
- A shorter tick: every client and NPC pays for it, and a timer rate is visible in what the zone rolls and sends.
- Every packet of every client on arrival in a zone: combat timing and its comparison with the C++ would change.
