# ADR 0003: a client's clicks are handled when they arrive

Status: Accepted
Date: 2026-12-22

## Context
A zone takes client packets once per 32 ms tick (`Server::process`), and a stream holds a small answer to the next
60 Hz tick (`Net::tick`). A click on a loot window, a merchant, a door or an NPC is answered 25 ms after it arrives
on average and up to 45 to 50 ms at the worst (measured with 1500 idle NPCs or none: the same). The handlers take
well under that: the time is the waiting. Affects `zone` only.

## Decision
When a datagram arrives, the zone handles the packets at the head of its sender's stream that are clicks, up to the
first packet that is not one, and sends the answer at once. No handler runs beside the tick: it is the same loop, the
same packet loop of Client::Process and the same handlers.

A click (`is_click`, `crates/zone/src/zoning.rs`):

| Packet | Why the tick does not pace it |
|---|---|
| OP_TargetMouse, OP_TargetCommand | picks a target, precedes a loot or a merchant; combat reads the target on the tick |
| OP_ChannelMessage, not starting with `#` or `^` | hail and say; the commands include a bot's `^attack` and `^cast` |
| OP_ClickDoor, OP_ClickObject, OP_ClickObjectAction, OP_GroundSpawn | the world answers a hand |
| OP_LootRequest, OP_EndLootRequest | the corpse is dead already |
| OP_MoveItem, OP_MoveCoin, OP_DeleteItem, OP_BankerChange | the client's own inventory and bank |
| OP_ShopRequest, OP_ShopPlayerBuy, OP_ShopPlayerSell, OP_ShopEnd | the merchant window |

Everything else waits for the tick, a packet nobody listed included: melee, ranged, casting, abilities, taunt, pet
commands, movement, sitting (OP_SpawnAppearance), consider, item clicks (OP_ItemVerifyRequest may cast), food. Taking
an item from a corpse (OP_LootItem) too: a corpse refuses one within 10 ms of the last and ends the looting, and a client
that gets its answer at once can send the next by then.

## Consequences
- Order within a client is unchanged: a click never passes an earlier packet. Movement or combat queued before it
  holds it, and all behind it, for the tick. A running player's click so waits as before when a position update is
  ahead of it in the queue.
- A client gets 8 clicks between two ticks (`CLICKS_PER_TICK`); the rest waits, and the tick drains the whole queue
  as before. The limit bounds the work a fast sender puts between the ticks, not what it may do.
- A client that is not yet in the zone, zoning or waiting for world, linkdead or kicked, or one in a zone that is not
  loaded: the tick, as before (ADR 0002 for the entry and the zone request).
- So does a client that casts: the tick ends a cast that is due before it reads the packets, and an item moved in a cast
  kicks.
- A kick or a death by a click is dealt with as after the tick's packets; spawns and deaths of others are cleaned up
  by the next tick.
- What a click starts (a quest script's cast, a door timer, the attack timers of a swapped weapon) starts when it
  arrives, up to one tick earlier than before. The clock is set when the datagram is read, so no timer is shorter.
- A packet that becomes paced by the tick must not be in `is_click`.

## Rejected
- A shorter tick: every client and NPC pays for it, and a timer rate is visible in what the zone rolls and sends.
- Every packet on arrival: combat timing and its comparison with the C++ would change (ADR 0002).
- Clicks passing queued movement or combat: the order of one client's packets is what its state is built on.
- A second handler path for clicks: two places to keep right.
- Handlers beside the tick: the state of a zone has one owner, so nothing runs while a tick does.
