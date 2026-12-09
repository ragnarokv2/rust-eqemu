//! The extension point: several extensions get consecutive opcode numbers in registration order,
//! wire opcodes, encoders and decoders, and stock opcodes still reach the stock handlers. Own test
//! binary: registration is per process.

use eq_rof2::pod::{self, zeroed};
use eq_rof2::structs::emu;
use eq_rof2::{
    Context, EmuOp, Extension, ItemInstance, decode, decode_stock, encode, encode_stock,
    extensions, opcodes, ops, register, say_link_body_size, saylink_item_id,
};
use std::collections::HashMap;

static FIRST: Extension = Extension {
    names: &["OP_TestA", "OP_TestB"],
    conf: "OP_TestA=0x7abc\nOP_TestB=0x7abd\n",
    encode: |_, op, d| {
        (op.name() == "OP_TestA").then(|| Ok(vec![(op, d.iter().rev().copied().collect())]))
    },
    decode: |op, d| (op.name() == "OP_TestA").then(|| Ok((op, d.to_vec()))),
    // a server-style Races/Deity override
    item_fixup: |_, ibs| {
        ibs.Races = 0xBEEF;
        ibs.Deity = 0x77;
    },
    say_link_body_size: Some(77),
    saylink_item_id: Some(0xF423F),
    ..Extension::NONE
};

static SECOND: Extension = Extension {
    names: &["OP_TestC"],
    conf: "OP_TestC=0x7abe\n",
    encode: |_, op, d| (op.name() == "OP_TestC").then(|| Ok(vec![(op, [d, &[0xee]].concat())])),
    // also claims OP_TestA's decode, which FIRST already handles: the first extension wins
    decode: |op, d| {
        matches!(op.name(), "OP_TestA" | "OP_TestC").then(|| Ok((op, vec![d.len() as u8])))
    },
    placeable: |id| id == 7,
    say_link_body_size: Some(99),
    saylink_item_id: Some(1),
    ..Extension::NONE
};

#[test]
fn two_extensions_in_registration_order() {
    register(&FIRST).unwrap();
    register(&SECOND).unwrap();
    assert!(register(&SECOND).is_err(), "twice");
    assert_eq!(extensions().len(), 2);
    assert!(
        register(&Extension::NONE).is_err(),
        "late: the first lookup froze the set"
    );

    let (a, b, c) = (
        EmuOp::from_name("OP_TestA").unwrap(),
        EmuOp::from_name("OP_TestB").unwrap(),
        EmuOp::from_name("OP_TestC").unwrap(),
    );
    assert_eq!(
        (a, b, c),
        (
            EmuOp(ops::MAX_EMU_OPCODE),
            EmuOp(ops::MAX_EMU_OPCODE + 1),
            EmuOp(ops::MAX_EMU_OPCODE + 2)
        )
    );
    assert_eq!(
        [a, b, c].map(|o| opcodes().emu_to_eq(o)),
        [0x7abc, 0x7abd, 0x7abe]
    );

    // a patch_RoF2.conf read from disk: the extensions' opcodes it lacks keep theirs, a line of the file wins
    let from_file =
        eq_rof2::OpcodeMap::parse_with_extensions("OP_TestB=0x0101\nOP_Unrelated=0x0202\n");
    assert_eq!(
        [a, b, c].map(|o| from_file.emu_to_eq(o)),
        [0x7abc, 0x0101, 0x7abe]
    );

    let ctx = Context::default();
    let p = encode(&ctx, a, &[1, 2, 3]).unwrap();
    assert_eq!((p[0].wire, p[0].data.clone()), (0x7abc, vec![3, 2, 1]));
    let p = encode(&ctx, c, &[1]).unwrap();
    assert_eq!((p[0].wire, p[0].data.clone()), (0x7abe, vec![1, 0xee]));
    assert_eq!(
        decode(0x7abc, &[9]).unwrap(),
        (a, vec![9]),
        "first extension wins"
    );
    assert_eq!(decode(0x7abe, &[9, 9]).unwrap(), (c, vec![2]));
    // the stock entry points skip the extensions
    assert!(decode_stock(0x7abc, &[9]).is_ok_and(|(o, d)| o == a && d == [9]));
    assert_eq!(encode_stock(&ctx, a, &[1, 2]).unwrap()[0].data, vec![1, 2]);

    // stock opcodes are untouched
    assert_eq!(
        opcodes().emu_to_eq(EmuOp::from_name("OP_SendLoginInfo").unwrap()),
        0x7a09
    );
    assert_eq!(
        opcodes().emu_to_eq(EmuOp::from_name("OP_MercenarySwitch").unwrap()),
        0x1b37
    );
    let p = encode(&ctx, ops::OP_ClientUpdate, &[1, 2]).unwrap();
    assert_eq!(p[0].data, vec![1, 2]);

    assert_eq!(
        say_link_body_size(),
        77,
        "the first extension that sets it wins"
    );
    assert_eq!(
        saylink_item_id(),
        0xF423F,
        "the first extension that sets it wins"
    );

    fixup_and_extra_aa_reach_stock_encoders();
}

// item_fixup and extra_aa reach the stock encoders (run from the test above: registration is
// per process).
fn fixup_and_extra_aa_reach_stock_encoders() {
    // OP_ItemPacket: Races, Deity in the item body come from the fixup (item itself has 0, 0)
    let mut isi: emu::InternalSerializedItem_Struct = zeroed();
    isi.inst = 0x1000;
    let mut items = HashMap::new();
    items.insert(0x1000u64, ItemInstance::new(zeroed()));
    let mut d = 0x64i32.to_le_bytes().to_vec(); // ItemPacketCharInventory
    d.extend_from_slice(pod::bytes(&isi));
    let ctx = Context {
        items: Some(&items),
        ..Context::default()
    };
    let p = encode(&ctx, ops::OP_ItemPacket, &d).unwrap();
    let needle = [0xEF, 0xBE, 0, 0, 0x77, 0, 0, 0];
    assert!(p[0].data.windows(8).any(|w| w == needle));

    // OP_PlayerProfile: AA entries 240..299 are the server's extra_aa, zeros when absent
    let pp = vec![0u8; pod::size::<emu::PlayerProfile_Struct>()];
    let stock = encode(&Context::default(), ops::OP_PlayerProfile, &pp).unwrap();
    let mut aa: emu::AA_Array = zeroed();
    (aa.AA, aa.value, aa.charges) = (0x0102_0304, 0x0506_0708, 0x090a_0b0c);
    let extra = [aa];
    let ctx = Context {
        extra_aa: &extra,
        ..Context::default()
    };
    let with = encode(&ctx, ops::OP_PlayerProfile, &pp).unwrap();
    let (a, b) = (&stock[0].data, &with[0].data);
    assert_eq!(a.len(), b.len());
    // bytes 1..4 are the CRC the encoder puts in front of the profile
    let diff: Vec<usize> = (4..a.len()).filter(|&i| a[i] != b[i]).collect();
    assert_eq!(
        diff.len(),
        12,
        "exactly the one extra entry differs: {diff:?}"
    );
    assert_eq!(diff[11] - diff[0] + 1, 12);
    assert_eq!(b[diff[0]..diff[0] + 4], [4, 3, 2, 1]);
}
