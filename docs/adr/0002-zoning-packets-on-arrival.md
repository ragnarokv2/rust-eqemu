# ADR 0002: a zoning client's packets are handled when they arrive

Status: Accepted
Date: 2026-12-22

## Context
The C++ world and zone take client packets once per 32 ms loop, and a stream holds small answers to the next
60 Hz tick. A zoning is a row of round trips (`eq-bot`'s `zoning_latency` lists them), so these waits were most of
its time: about 240 ms into a running zone, about 35 ms without them. Affects `zone`, `world`, `eq-stream`.

## Decision
World handles every client's packets when the datagram arrives; a zone does so only for a client that is entering
(its whole queue), or whose queue holds OP_ZoneChange (up to that packet), and both send the answer without holding
it for the stream tick. A datagram looks at its sender's stream only.

## Consequences
The order of the packets of one stream is unchanged. What the slow loop ordered by time between a client, its old
zone, world and the next zone has to be ordered by rule now:
- a zone takes OP_ZoneEntry early only when world's admission for that name is there and unused (handled
  without one, it is dropped for good); otherwise the tick takes it, as before;
- while world has not answered the zone request (5 s at most), the old zone leaves OP_DeleteSpawn and what
  follows it in the stream: its OP_LogoutReply ends the client, and world's OP_ZoneChange would have no client;
  another OP_ZoneChange in that time is ignored;
- once OP_ZoneChange with success is queued, the client leaves as a zoning client however the old zone sees its
  end first (OP_DeleteSpawn, the stream closing, world's drop): the disconnect branches would take it out of its
  group. Before that an end is handled as in the C++, as world may still refuse;
- the zone saves the whole character, not only the row, before it asks world for the next zone: the next zone
  no longer starts late enough for the save of the client's removal to be in time. A save that the database
  is not taking is given up on after 6 s and logged; a slow one is waited for.

## Rejected
- A shorter tick: every client and NPC pays for it, and a timer rate is visible in what the zone rolls and sends.
- Every packet of every client on arrival in a zone: combat timing and its comparison with the C++ would change.
