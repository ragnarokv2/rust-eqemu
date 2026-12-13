# Review guide

Read by `/code-review` and the `parity-reviewer` subagent.

## What failure looks like here
- A client desyncs, disconnects or crashes on a packet we send (RoF2).
- Items, coin or experience are created, lost or duplicated.
- Character or account data is written differently from the C++ server (EQEmu/Server 1d9cb5c).
- A zone or world crashes, stalls or overflows its stack on a malformed client packet or a missing row.
- Fork behaviour lands on public main (public is vanilla upstream; forks use hooks).

## How hard to look
| Change touches | Review |
| --- | --- |
| eq-stream, eq-rof2 packet structs, login and auth, unsafe | Read the code against the C++ line by line |
| Database writes, items, coin, trades, loot, corpses | Read the code; the receiver's write comes before the giver's |
| Zone gameplay with a test per behaviour | Read the C++ it names and the tests; skim the rest |
| Tests, bot scenarios, docs, tools | Agent review only |

An agent's approval never counts as the owner's.

## Limits
- At most 3 nitpicks per review.
- At most 3 review rounds, then the owner decides.

## Skip
- docs/ledger/** (generated), Cargo.lock
