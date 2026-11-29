# eq-rof2

A port of EQEmu's RoF2 client patch layer, `common/patches/rof2.cpp` with `rof2_ops.h`,
`rof2_structs.h`, `eq_packet_structs.h` and `emu_oplist.h`. It converts the server's internal ("emu")
packet structs to the RoF2 client's wire format and back. The spec is the public NMS-Release tree
(github.com/tunaria/NMS-Release, `Release-NMS-Server`, commit 4d9f2224).

- `encode(ctx, emu_op, bytes)` returns the packets `RoF2::Strategy::Encode` queues (zero, one or several).
- `decode(wire_op, bytes)` / `decode_emu(emu_op, bytes)` returns the emu opcode and struct bytes.
- `opcodes()` is `utils/patches/patch_RoF2.conf` (in `data/`), read the way `RegularOpcodeManager` reads it.

It ports all 113 `ENCODE`s and 70 `DECODE`s, plus `SerializeItem` and the slot converters.

## Extensions

A server fork with its own opcodes keeps them in its own crate and calls `eq_rof2::register(&EXT)`
once at startup, before any other call into this crate. The `Extension` it registers gives:
- extra opcode names, numbered after the stock ones (`EmuOp(ops::MAX_EMU_OPCODE + i)`);
- their `patch_RoF2.conf` lines;
- an encoder and a decoder that run before the stock ones (return `None` to fall through);
- the item `Placeable` flag (stock rof2.cpp always sends 0).

By default nothing is registered.

## How it is tested

- `tests/oracle.rs`: 3,506 vectors (2,336 encode, 1,170 decode, 193 opcodes). The C++ oracle in `harness/`
  recorded them by running the real rof2.cpp on generated inputs. The Rust output is byte-for-byte the same.
- `tests/robust.rs`: random and truncated input never panics, and the slot and move-item converters
  round-trip.
- `src/structs.rs` is generated from `zone.pdb` with compile-time size and offset asserts.
  `structs_extra.rs` checks those sizes against `sizeof` as printed by the oracle.

## Regenerating

You need MSVC 2022 and a built EQEmu server tree (`Build\bin\RelWithDebInfo\common.lib`, vcpkg export).

```
set EQEMU_CPP_DIR=<tree whose common/ is compiled>
set EQEMU_BUILD_TREE=<tree with Build\, vcpkg\, submodules\, libs\>   (default: EQEMU_CPP_DIR)
python tools/gen_consts.py              -> harness/oracle_consts.inc
harness\build.bat                       -> harness/build/oracle.exe
oracle.exe consts > data/consts.txt
python tools/gen_consts_rs.py           -> src/consts.rs
oracle.exe tests/vectors/rof2.txt
python tools/gen_ops.py                 -> src/ops.rs (from data/emu_oplist.h + mail_oplist.h)
```

`oracle.exe` needs the vcpkg `bin` DLLs (libssl, libcrypto, libmariadb, libsodium, zlib) on `PATH` or
next to it. `common.lib` must be built from the same `ruletypes.h` that you compile. If it is not,
`RuleManager` differs between `common.lib` and the oracle, and the oracle corrupts its heap on exit.
rof2.cpp reads no rules, so if your `common.lib` comes from a fork that adds rules, compile with that
fork's `ruletypes.h`.

The build folders (`harness/build`, `tools/pdbgen/target`) are not committed.
