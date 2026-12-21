# ADR 0001: Entities are ids into the zone's entity maps

Status: Accepted (records the model the zone already uses)
Date: 2026-12-13

## Context
The C++ zone keeps every entity in `EntityList` keyed by a 16-bit entity id, under an inheritance tree
(Entity, Mob, Client, NPC, Corpse...) with pointers across entities: target, hate list, group, owner
and pet. Every zone port depends on how Rust holds these.

## Decision
`crates/zone/src/entity.rs` `EntityList` holds one `BTreeMap<u16, _>` per kind (clients, npcs, corpses,
doors, objects) keyed by the same entity id the client sees; code refers to another entity by that id.

## Consequences
- A reference to another entity is a `u16` id, looked up when needed; never a borrowed reference or an
  `Rc` held across a call. A lookup can fail (the entity despawned) and the caller handles `None`.
- A change to two entities reads what it needs from one, then takes the other mutably.
- The rule for AGENTS.md: "Another entity is its u16 id into `EntityList`; never hold a reference to it".

## Rejected
- Trait objects mirroring the C++ tree (`Rc<RefCell<dyn Mob>>`): runtime borrow panics and RefCell everywhere.
- ECS or an actor per entity: both reorder work inside a tick, so packets drift from the C++ order.
