//! Client input is untrusted: decoders must never panic, whatever the bytes. Also round trips
//! for the converters that exist in both directions.

use eq_rof2::slots::*;
use eq_rof2::{Context, EmuOp, decode, decode_emu, encode, has_decoder, has_encoder, ops};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n)
            .map(|_| {
                if self.next().is_multiple_of(4) {
                    0
                } else {
                    self.next() as u8
                }
            })
            .collect()
    }
}

fn vector_inputs(kind: &str) -> Vec<(EmuOp, Vec<u8>)> {
    include_str!("vectors/rof2.txt")
        .lines()
        .filter(|l| l.starts_with(kind))
        .map(|l| {
            let mut f = l.split(' ').skip(1);
            let op = EmuOp::from_name(f.next().unwrap()).unwrap();
            let h = f.next().unwrap();
            let b = if h == "-" {
                vec![]
            } else {
                (0..h.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
                    .collect()
            };
            (op, b)
        })
        .collect()
}

#[test]
fn decoders_never_panic_on_random_input() {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let decoders: Vec<EmuOp> = (0..ops::MAX_EMU_OPCODE)
        .map(EmuOp)
        .filter(|o| has_decoder(*o))
        .collect();
    assert_eq!(decoders.len(), 70); // D(...) lines of rof2_ops.h
    for op in &decoders {
        for _ in 0..300 {
            let n = (r.next() % 600) as usize;
            let mut d = r.bytes(n);
            if d.len() >= 4 && r.next().is_multiple_of(2) {
                // steer into the action switches
                d[..4].copy_from_slice(&((r.next() % 40) as u32).to_le_bytes());
            }
            let _ = decode_emu(*op, &d);
        }
    }
    // every truncation / extension of every recorded client packet
    for (op, d) in vector_inputs("D") {
        for n in 0..d.len() {
            let _ = decode_emu(op, &d[..n]);
        }
        let mut e = d.clone();
        e.extend(r.bytes(8));
        let _ = decode_emu(op, &e);
        let mut f = d.clone();
        for b in f.iter_mut() {
            if r.next().is_multiple_of(16) {
                *b = 0xff;
            }
        }
        let _ = decode_emu(op, &f);
    }
    // and through the wire-opcode front door
    for w in 0..=0xFFFFu16 {
        let n = (r.next() % 64) as usize;
        let _ = decode(w, &r.bytes(n));
    }
}

#[test]
fn encoders_never_panic_on_garbage() {
    // server input is trusted, but a bad emu packet must still be an Err, not a crash
    let mut r = Rng(42);
    let ctx = Context {
        now: 0,
        items: None,
        ..Default::default()
    };
    let encoders: Vec<EmuOp> = (0..ops::MAX_EMU_OPCODE)
        .map(EmuOp)
        .filter(|o| has_encoder(*o))
        .collect();
    assert_eq!(encoders.len(), 113); // E(...) lines of rof2_ops.h
    for op in &encoders {
        for _ in 0..100 {
            let n = (r.next() % 2000) as usize;
            let _ = encode(&ctx, *op, &r.bytes(n));
        }
    }
    for (op, d) in vector_inputs("E") {
        for n in (0..d.len()).step_by(7) {
            let _ = encode(&ctx, op, &d[..n]);
        }
    }
}

fn server_slots() -> Vec<u32> {
    let mut v: Vec<u32> = (0..34).collect(); // possessions
    v.extend(4010..6210); // general + cursor bags
    v.extend(400..405); // tribute
    v.extend(450..452); // guild tribute
    v.extend(2000..2024); // bank
    v.extend(6210..11010); // bank bags
    v.extend(2500..2502); // shared bank
    v.extend(11010..11410); // shared bank bags
    v.extend(3000..3008); // trade
    v.extend(11410..13010); // trade bags
    v.extend(4000..4010); // world
    v.push(1000); // tradeskill experiment combine
    v
}

#[test]
fn slot_round_trip() {
    for s in server_slots() {
        assert_eq!(rof2_to_server_slot(server_to_rof2_slot(s)), s, "slot {s}");
        if s < 34 || (4010..6210).contains(&s) {
            assert_eq!(
                rof2_to_server_typeless_slot(server_to_rof2_typeless_slot(s, 0), 0),
                s,
                "typeless {s}"
            );
        }
    }
    for s in 23..=56 {
        assert_eq!(
            rof2_to_server_corpse_main_slot(server_to_rof2_corpse_main_slot(s)),
            s
        );
    }
    assert_eq!({ server_to_rof2_slot(u32::MAX).Type }, -1);
    for c in [0u32, 5, 11, 22, 23, 255] {
        assert_eq!(
            rof2_to_server_casting_slot(server_to_rof2_casting_slot(c)),
            c
        );
    }
}

#[test]
fn move_item_round_trip() {
    let ctx = Context::default();
    for (from, to) in [(22u32, 4015u32), (2005, 6300), (33, 0), (11020, 3001)] {
        let mut emu = Vec::new();
        for v in [from, to, 7] {
            emu.extend_from_slice(&v.to_le_bytes());
        }
        let wire = encode(&ctx, ops::OP_MoveItem, &emu).unwrap();
        assert_eq!(wire.len(), 1);
        assert_eq!(wire[0].wire, eq_rof2::opcodes().emu_to_eq(ops::OP_MoveItem));
        let (op, back) = decode(wire[0].wire, &wire[0].data).unwrap();
        assert_eq!(op, ops::OP_MoveItem);
        assert_eq!(back, emu);
    }
}

#[test]
fn opcode_map_matches_conf() {
    let m = eq_rof2::opcodes();
    // a few values straight from patch_RoF2.conf
    assert_eq!(
        m.emu_to_eq(EmuOp::from_name("OP_SendLoginInfo").unwrap()),
        0x7a09
    );
    assert_eq!(
        m.emu_to_eq(EmuOp::from_name("OP_SendCharInfo").unwrap()),
        0x00d2
    );
    assert_eq!(
        m.eq_to_emu(0x578f),
        EmuOp::from_name("OP_EnterWorld").unwrap()
    );
    // untranslated opcodes pass through unchanged
    let p = encode(
        &Context::default(),
        EmuOp::from_name("OP_ClientUpdate").unwrap(),
        &[1, 2, 3],
    )
    .unwrap();
    assert_eq!(p[0].data, vec![1, 2, 3]);
}

const EXTREME: [u32; 20] = [
    0,
    1,
    2,
    0xFF,
    0x100,
    0x7FFF,
    0x8000,
    0xFFFF,
    0x1_0000,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFE,
    0xFFFF_FFFF,
    23,
    33,
    251,
    2000,
    9999,
    1_000_000,
    0x0FFF_FFFF,
];

/// Every recorded packet with some of its 32 bit words (at any 2 byte offset: counts, slots, lengths, ids)
/// replaced by values that break arithmetic, an allocation size or an index: a decoder returns an error or
/// a value; an encoder too, and neither may panic, hang or allocate what the packet merely claims.
#[test]
fn extreme_field_values_never_panic_the_decoders_or_the_encoders() {
    let mut r = Rng(0x0005_eed0_fea7);
    let ctx = Context {
        now: 0,
        items: None,
        ..Default::default()
    };
    for kind in ["D", "E"] {
        for (op, d) in vector_inputs(kind) {
            if std::env::var("ROBUST_TRACE").is_ok() {
                eprintln!("{kind} {op:?} len {}", d.len());
            }
            for _ in 0..30 {
                let mut m = d.clone();
                let mut at = 0;
                while at + 4 <= m.len() {
                    if r.next().is_multiple_of(5) {
                        let v = EXTREME[(r.next() % EXTREME.len() as u64) as usize];
                        m[at..at + 4].copy_from_slice(&v.to_le_bytes());
                    }
                    at += if r.next().is_multiple_of(4) { 2 } else { 4 };
                }
                match r.next() % 6 {
                    0 => m.truncate((r.next() % (m.len() as u64 + 1)) as usize),
                    1 => {
                        let n = (r.next() % 64) as usize;
                        m.extend(r.bytes(n));
                    }
                    _ => {}
                }
                if kind == "D" {
                    let _ = decode_emu(op, &m);
                } else {
                    let _ = encode(&ctx, op, &m);
                }
            }
        }
    }
}

/// A count in a server packet that names more entries than the packet holds is an error, never an
/// allocation of that many entries (found by the extreme value fuzz: 100 GB).
#[test]
fn a_count_larger_than_the_packet_is_an_error_not_an_allocation() {
    let ctx = Context::default();
    // OP_AltCurrency populate: opcode 8, count u32::MAX, no entries
    let mut d = 8u32.to_le_bytes().to_vec();
    d.extend(u32::MAX.to_le_bytes());
    assert!(encode(&ctx, ops::OP_AltCurrency, &d).is_err());
    // OP_Barter buyer search results (sub action 16): a count of u32::MAX with one entry
    let mut d = 16u32.to_le_bytes().to_vec(); // action
    d.extend(16u32.to_le_bytes());
    d.extend(u32::MAX.to_le_bytes()); // count
    d.extend(1u64.to_le_bytes()); // one entry (cereal size)
    d.extend([0u8; 76]);
    assert!(encode(&ctx, ops::OP_Barter, &d).is_err());
}
