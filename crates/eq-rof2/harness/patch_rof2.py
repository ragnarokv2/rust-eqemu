"""patch_rof2.py <upstream rof2.cpp> <out>: the oracle's one change to the real rof2.cpp.

SerializeItem writes `RoF2::structs::EvolvingItem_Struct evotop;` to the client with unknown005[4]
uninitialised (stack garbage, different on every run). The oracle zeroes the
struct so the vectors are deterministic; the Rust port writes zeros there.
"""
import sys

src = open(sys.argv[1], encoding="utf-8", errors="surrogateescape", newline="").read()
old = "RoF2::structs::EvolvingItem_Struct evotop;"
assert src.count(old) == 1, "EvolvingItem_Struct evotop declaration not found exactly once"
src = src.replace(old, old + " memset(&evotop, 0, sizeof(evotop));")
open(sys.argv[2], "w", encoding="utf-8", errors="surrogateescape", newline="").write(src)
