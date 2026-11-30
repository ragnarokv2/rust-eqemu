//! The character-select packets world builds, as emu structs (layouts from world.pdb) and through
//! eq-rof2's encoders (pinned to the C++ rof2.cpp by its own oracle vectors).

use eq_rof2::{Context, encode, ops as op};
use rust_world::charsel;
use rust_world::pod::{size, to_vec, zeroed};
use rust_world::structs::emu as w;

fn wire(o: eq_rof2::EmuOp, d: &[u8]) -> (u16, Vec<u8>) {
    let mut p = encode(&Context::default(), o, d).expect("encode");
    assert_eq!(p.len(), 1, "{o:?} encodes to one packet");
    let p = p.remove(0);
    (p.wire, p.data)
}

fn u32at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

#[test]
fn world_and_rof2_emu_layouts_agree() {
    // world's structs come from world.pdb, eq-rof2's from zone.pdb: the same C++ headers
    use eq_rof2::structs::emu as r;
    let pairs = [
        (
            size::<w::CharacterSelect_Struct>(),
            eq_rof2::pod::size::<r::CharacterSelect_Struct>(),
        ),
        (
            size::<w::CharacterSelectEntry_Struct>(),
            eq_rof2::pod::size::<r::CharacterSelectEntry_Struct>(),
        ),
        (
            size::<w::Membership_Details_Struct>(),
            eq_rof2::pod::size::<r::Membership_Details_Struct>(),
        ),
        (
            size::<w::Membership_Struct>(),
            eq_rof2::pod::size::<r::Membership_Struct>(),
        ),
        (
            size::<w::LogServer_Struct>(),
            eq_rof2::pod::size::<r::LogServer_Struct>(),
        ),
        (
            size::<w::ExpansionInfo_Struct>(),
            eq_rof2::pod::size::<r::ExpansionInfo_Struct>(),
        ),
        (
            size::<w::ZoneServerInfo_Struct>(),
            eq_rof2::pod::size::<r::ZoneServerInfo_Struct>(),
        ),
        (
            size::<w::CharCreate_Struct>(),
            eq_rof2::pod::size::<r::CharCreate_Struct>(),
        ),
        (
            size::<w::GroupJoin_Struct>(),
            eq_rof2::pod::size::<r::GroupJoin_Struct>(),
        ),
    ];
    for (a, b) in pairs {
        assert_eq!(a, b);
    }
}

#[test]
fn membership_details_bytes() {
    let emu = charsel::membership_details();
    assert_eq!(emu.len(), 1052);
    // emu: count 66, then (index, id, value) triples; gold values per setting id
    assert_eq!(u32at(&emu, 0), 66);
    assert_eq!(
        &emu[4..16],
        &[0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]
    );
    let (wire_op, data) = wire(op::OP_SendMembershipDetails, &emu);
    assert_eq!(
        wire_op,
        eq_rof2::opcodes().emu_to_eq(op::OP_SendMembershipDetails)
    );
    // RoF2: 72 settings, then the race/class entries at their own offsets
    assert_eq!(data.len(), 1124);
    assert_eq!(u32at(&data, 0), 72);
    // setting 6 (index 0) is 1 for gold
    let s = 4 + 18 * 12;
    assert_eq!(
        (u32at(&data, s), u32at(&data, s + 4), u32at(&data, s + 8)),
        (0, 6, 1)
    );
    let races = 4 + 72 * 12;
    assert_eq!(u32at(&data, races), 15);
    assert_eq!(
        (u32at(&data, races + 4), u32at(&data, races + 8)),
        (1, 0x1ffff)
    );
    assert_eq!(
        (u32at(&data, races + 12), u32at(&data, races + 16)),
        (90287, 4110)
    );
}

#[test]
fn membership_and_log_server() {
    let m = charsel::membership();
    assert_eq!(m.len(), size::<w::Membership_Struct>());
    assert_eq!(
        (u32at(&m, 0), u32at(&m, 4), u32at(&m, 8), u32at(&m, 12)),
        (2, 0x1ffff, 0x1ffff, 21)
    );
    let (_, d) = wire(op::OP_SendMembership, &m);
    assert_eq!(d.len(), 116);
    let l = charsel::log_server("worlddev", true, false, 0, true, false);
    let (_, d) = wire(op::OP_LogServer, &l);
    assert!(d.windows(6).any(|x| x == b"worlddev"));
}

#[test]
fn char_info_entries_are_variable_length() {
    // one character: RoF2 OP_SendCharInfo is CharCount + per-character variable records
    let mut cs: w::CharacterSelect_Struct = zeroed();
    cs.CharCount = 1;
    cs.TotalChars = 12;
    let mut e: w::CharacterSelectEntry_Struct = zeroed();
    rust_world::pod::set_cstr(&mut e.Name, b"Tester");
    e.Class = 1;
    e.Race = 1;
    e.Level = 5;
    e.Zone = 2;
    e.Enabled = 1;
    let mut emu = to_vec(&cs);
    emu.extend(to_vec(&e));
    let (_, d) = wire(op::OP_SendCharInfo, &emu);
    assert_eq!(u32at(&d, 0), 1);
    assert!(d.windows(7).any(|x| x == b"Tester\0"));
    // the name is written as a C string, not a 64-byte array
    assert!(d.len() < emu.len());
    // zero characters: just the count
    let mut cs0: w::CharacterSelect_Struct = zeroed();
    cs0.TotalChars = 12;
    let (_, d0) = wire(op::OP_SendCharInfo, &to_vec(&cs0));
    assert_eq!(u32at(&d0, 0), 0);
}

#[test]
fn unsupported_and_passthrough() {
    let u = charsel::unsupported_client("Missing Files [x]");
    assert_eq!(u.len(), 8 + size::<w::CharacterSelectEntry_Struct>());
    let (_, d) = wire(op::OP_SendCharInfo, &u);
    assert!(d.windows(17).any(|x| x == b"Missing Files [x]"));
    let a = charsel::approve_world();
    let (_, d) = wire(op::OP_ApproveWorld, &a);
    assert_eq!(d, a, "OP_ApproveWorld has no RoF2 translator");
}
