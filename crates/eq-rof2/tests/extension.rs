//! The extension point: a fork's opcode gets a number, a wire opcode and an encoder, and
//! stock opcodes still reach the stock handlers. Own test binary: registration is per process.

use eq_rof2::{Context, EmuOp, Extension, decode, encode, opcodes, ops, register};

static EXT: Extension = Extension {
    names: &["OP_TestExtra"],
    conf: "OP_TestExtra=0x7abc\n",
    encode: |_, op, d| {
        (op.name() == "OP_TestExtra").then(|| Ok(vec![(op, d.iter().rev().copied().collect())]))
    },
    decode: |op, d| (op.name() == "OP_TestExtra").then(|| Ok((op, d.to_vec()))),
    placeable: |_| false,
};

#[test]
fn extension_adds_opcodes_and_handlers() {
    register(&EXT).unwrap();
    assert!(register(&EXT).is_err());
    let op = EmuOp::from_name("OP_TestExtra").unwrap();
    assert_eq!(op, EmuOp(ops::MAX_EMU_OPCODE));
    assert_eq!(opcodes().emu_to_eq(op), 0x7abc);
    let p = encode(&Context::default(), op, &[1, 2, 3]).unwrap();
    assert_eq!((p[0].wire, p[0].data.clone()), (0x7abc, vec![3, 2, 1]));
    assert_eq!(decode(0x7abc, &[9]).unwrap(), (op, vec![9]));
    // stock opcodes are untouched
    assert_eq!(
        opcodes().emu_to_eq(EmuOp::from_name("OP_SendLoginInfo").unwrap()),
        0x7a09
    );
    let p = encode(&Context::default(), ops::OP_ClientUpdate, &[1, 2]).unwrap();
    assert_eq!(p[0].data, vec![1, 2]);
}
