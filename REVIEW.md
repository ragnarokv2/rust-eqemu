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
| Tests, bot scenarios, docs, tools | One reviewer; skim |

The first two rows are the risky ones. The owner does not approve them one by one; the review carries the weight:
- Two reviewers that did not write the change and do not see each other's findings: `parity-reviewer`, and
  `unsafe-auditor` for unsafe, layout or concurrency, else a second `parity-reviewer`.
- Each tries to break it (malformed input, a crash between two writes, a repeat, a missing row) and names the test that
  covers each case. A case with no test gets one, or goes under "Not checked".
- It reaches main only with every Blocking finding fixed, the fix reviewed again, and the checks green on that commit.
  A risk that stays under "Not checked" is told to the owner in the report, in plain words.

## Order
1. First the changes to `.github/`, `.claude/`, `docs/ledger/ratchet.tsv`, ignored or deleted tests and test
   fixtures: a check that got weaker blocks the change until its reason is given.
2. Then the behaviour, against the C++, the commit messages ("Rejected: ...") and the evidence (test output, bot
   scenarios, the C++/Rust differential), not the diff alone.

## Every review ends with
- The commit it looked at. After a fix, the checks and the review of what the fix touched run again on the new commit.
- "Not checked": what could not be verified or reproduced, and why. "Nothing" is an answer; leaving it out is not.

## Limits
- At most 3 nitpicks per review.
- At most 3 review rounds. A Blocking finding still open after the third keeps the change off main: start it over.

## Skip
- docs/ledger/** (generated) except ratchet.tsv and evidence.tsv, Cargo.lock
