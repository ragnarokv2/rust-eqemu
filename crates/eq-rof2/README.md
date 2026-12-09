# eq-rof2

A port of EQEmu's RoF2 client patch layer, `common/patches/rof2.cpp` with `rof2_ops.h`,
`rof2_structs.h`, `eq_packet_structs.h` and `emu_oplist.h`. It converts the server's internal ("emu")
packet structs to the RoF2 client's wire format and back. The spec is upstream EQEmu
(github.com/EQEmu/EQEmu) at commit 1d9cb5c.

- `encode(ctx, emu_op, bytes)` returns the packets `RoF2::Strategy::Encode` queues (zero, one or several).
- `decode(wire_op, bytes)` / `decode_emu(emu_op, bytes)` returns the emu opcode and struct bytes.
- `opcodes()` is `utils/patches/patch_RoF2.conf` (in `data/`), read the way `RegularOpcodeManager` reads it.

It ports all 113 `ENCODE`s and 70 `DECODE`s, plus `SerializeItem` and the slot converters. It is
live-tested: every real RoF2 client session against rust-world and rust-zone runs through it.

## Extensions

A server fork with its own opcodes keeps them in its own crate and calls `eq_rof2::register(&EXT)` at
startup, before any other call into this crate. Several extensions can be registered (a fork on top of a
fork): their opcode names are numbered after the stock ones in registration order, and their encoders and
decoders are tried in that order before the stock handlers. The first encode, decode or opcode lookup fixes
the set; later `register` calls return `Err`.

An `Extension` is written `Extension { names, conf, ..Extension::NONE }` and can give:
- extra opcode names and their `patch_RoF2.conf` lines;
- an encoder and a decoder (return `None` to fall through). `encode_stock`, `decode_stock` and
  `decode_emu_stock` skip the extensions, for an extension that wraps a stock handler;
- `item_fixup`, called at the end of the `ItemBodyStruct` fill in `SerializeItem`;
- `say_link_body_size` (stock 56), `saylink_item_id` (stock `0xFFFFF`), `placeable` (the item
  `Placeable` flag; stock sends 0).

`Context::extra_aa` carries PlayerProfile AA entries `ec::MAX_PP_AA_ARRAY..rc::MAX_PP_AA_ARRAY` for a
server whose emu struct holds fewer than RoF2's 300 (the stock server sends zeros there).

By default nothing is registered.

## How it is tested

- `tests/oracle.rs`: 3,875 vectors (2,476 encode, 1,170 decode, 229 opcodes). The C++ oracle in `harness/`
  recorded them by running upstream's real rof2.cpp on generated inputs. The Rust output is byte-for-byte
  the same. The vectors include evolving items (every packet type, with and without a cached
  `required_amount`) and OP_MercenaryDataUpdate with several mercenaries and stances.
- `tests/extension.rs`: two registered extensions (opcode numbering, handler order, the stock entry points,
  `item_fixup`, `say_link_body_size`) and `Context::extra_aa`.
- `tests/robust.rs`: random and truncated input never panics, and the slot and move-item converters
  round-trip.
- `src/structs.rs` is generated from a header dump (below) with compile-time size and offset asserts.
  `structs_extra.rs` checks those sizes against `sizeof` as printed by the oracle.

## Regenerating

Everything comes from an upstream checkout and the scratch build of its `common` library (a CMake build
of the `common` target with vcpkg; nothing is installed). You need MSVC 2022 and Python.

```
set EQEMU_CPP_DIR=<upstream source tree>
set EQEMU_BUILD=<its CMake build dir, with bin\RelWithDebInfo\common.lib and vcpkg_installed>
python tools/gen_consts.py              -> harness/oracle_consts.inc
harness\build.bat                       -> harness/build/oracle.exe  (patch_rof2.py zeroes one struct, see there)
oracle.exe consts > data/consts.txt
python tools/gen_consts_rs.py           -> src/consts.rs
oracle.exe tests/vectors/rof2.txt
cp <tree>/common/emu_oplist.h <tree>/common/mail_oplist.h <tree>/utils/patches/patch_RoF2.conf data/
python tools/gen_ops.py                 -> src/ops.rs (from data/emu_oplist.h + mail_oplist.h)
python tools/names.py <tree>/common/patches/rof2.cpp > tools/names.txt
tools/pdbgen --json dump.json src/structs.rs $(cat tools/names.txt)
```

`dump.json` is the header dump of a layout harness: a header-only MSVC program that prints `sizeof`,
`offsetof` and the field types of the structs in `names.txt` (no server code is built or linked). The
field names and order come from the headers, the offsets from the compiler. `pdbgen` also reads a PDB
(`tools/pdbgen <zone.pdb> ...`).

`oracle.exe` needs the vcpkg DLLs (fmt, libssl, libcrypto, libmariadb, uv, zlib), which `build.bat` copies
next to it. `common.lib` must be built from the same `ruletypes.h` that you compile. If it is not,
`RuleManager` differs between `common.lib` and the oracle, and the oracle corrupts its heap on exit.
rof2.cpp reads no rules.

The oracle zero-fills every allocation, and `patch_rof2.py` zeroes the one stack struct (the evolving item
struct's unknown005[4]) that the C++ sends uninitialised, so bytes the C++ leaves undefined are 0, which is what
the Rust port writes.

The build folders (`harness/build`, `tools/pdbgen/target`) are not committed.
