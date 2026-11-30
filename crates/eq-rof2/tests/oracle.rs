//! Golden test: every vector recorded by the C++ oracle (harness/, upstream EQEmu's real rof2.cpp
//! compiled with MSVC) must be reproduced byte-for-byte by the Rust port.

use eq_rof2::buf::R;
use eq_rof2::item::ItemInstance;
use eq_rof2::{Context, EmuOp, decode_emu, encode, pod};
use std::collections::HashMap;

fn unhex(s: &str) -> Vec<u8> {
    if s == "-" {
        return vec![];
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn op(name: &str) -> EmuOp {
    EmuOp::from_name(name).unwrap_or_else(|| panic!("unknown opcode {name}"))
}

fn parse_item(r: &mut R) -> ItemInstance {
    let data = pod::read(
        r.take(pod::size::<eq_rof2::structs::emu::ItemData>())
            .unwrap(),
    )
    .unwrap();
    let mut it = ItemInstance::new(data);
    it.serial_number = r.i32().unwrap();
    it.charges = r.u16().unwrap() as i16;
    it.price = r.u32().unwrap();
    it.merchant_slot = r.u32().unwrap();
    it.merchant_count = r.i32().unwrap();
    it.attuned = r.u8().unwrap() != 0;
    it.scaling = r.u8().unwrap() != 0;
    it.exp = r.u32().unwrap();
    it.ornament_icon = r.u32().unwrap();
    it.ornament_idfile = r.u32().unwrap();
    it.ornament_hero_model = r.u32().unwrap();
    it.recast_timestamp = r.u32().unwrap();
    it.evolve_unique_id = r.u64().unwrap();
    it.evolve_final_item_id = r.u32().unwrap();
    it.evolve_current_amount = r.u64().unwrap();
    it.evolve_required_amount = r.u64().unwrap() as i64;
    it.evolve_activated = r.u8().unwrap() != 0;
    for _ in 0..r.u8().unwrap() {
        let idx = r.u8().unwrap();
        it.contents.insert(idx, parse_item(r));
    }
    it
}

#[test]
fn oracle_vectors() {
    let text = include_str!("vectors/rof2.txt");
    let mut items: HashMap<u64, ItemInstance> = HashMap::new();
    let (mut n_enc, mut n_dec, mut fails) = (0, 0, vec![]);
    let mut per_op: std::collections::BTreeMap<String, usize> = Default::default();
    for (lineno, line) in text.lines().enumerate() {
        let mut f = line.split(' ');
        match f.next() {
            Some("I") => {
                let ptr = u64::from_str_radix(f.next().unwrap(), 16).unwrap();
                let rec = unhex(f.next().unwrap());
                items.insert(ptr, parse_item(&mut R::new(&rec)));
            }
            Some(kind @ ("E" | "D")) => {
                let name = f.next().unwrap();
                let input = unhex(f.next().unwrap());
                assert_eq!(f.next(), Some("|"));
                let rest: Vec<&str> = f.collect();
                *per_op.entry(format!("{kind} {name}")).or_default() += 1;
                let ok = if kind == "E" {
                    n_enc += 1;
                    let ctx = Context {
                        now: 1_700_000_000,
                        items: Some(&items),
                        ..Default::default()
                    };
                    let got = encode(&ctx, op(name), &input);
                    let want: Option<Vec<(EmuOp, Vec<u8>)>> = if rest[0] == "X" {
                        None
                    } else {
                        Some(
                            rest[1..]
                                .iter()
                                .map(|p| {
                                    let (o, h) = p.split_once(':').unwrap();
                                    (op(o), unhex(h))
                                })
                                .collect(),
                        )
                    };
                    let r = match (&got, &want) {
                        (Err(_), None) => true,
                        (Err(_), Some(w)) => w.is_empty(),
                        (Ok(g), Some(w)) => {
                            g.iter()
                                .map(|p| (p.emu, p.data.clone()))
                                .collect::<Vec<_>>()
                                == *w
                        }
                        (Ok(g), None) => g.is_empty(),
                    };
                    if !r {
                        fails.push(format!(
                            "line {} E {name}: got {:?}\n    want {:?}",
                            lineno + 1,
                            got.map(|v| v
                                .into_iter()
                                .map(|p| (p.emu, hexs(&p.data)))
                                .collect::<Vec<_>>()),
                            want.map(|v| v
                                .into_iter()
                                .map(|(o, d)| (o, hexs(&d)))
                                .collect::<Vec<_>>())
                        ));
                    }
                    items.clear();
                    r
                } else {
                    n_dec += 1;
                    let got = decode_emu(op(name), &input);
                    let r = if rest[0] == "X" {
                        got.is_err()
                    } else {
                        let (wop, wdata) = (op(rest[0]), unhex(rest[1]));
                        match &got {
                            Err(_) => wop == op("OP_Unknown") && name != "OP_Unknown",
                            Ok((g, d)) => *g == wop && *d == wdata,
                        }
                    };
                    if !r {
                        fails.push(format!(
                            "line {} D {name}: got {:?}\n    want {} {}",
                            lineno + 1,
                            got.map(|(o, d)| (o, hexs(&d))),
                            rest[0],
                            rest.get(1).unwrap_or(&"")
                        ));
                    }
                    r
                };
                let _ = ok;
            }
            _ => {}
        }
    }
    eprintln!(
        "oracle: {n_enc} encode vectors, {n_dec} decode vectors, {} opcodes covered",
        per_op.len()
    );
    if !fails.is_empty() {
        let only = std::env::var("ORACLE_ONLY").unwrap_or_default();
        for f in fails.iter().filter(|f| f.contains(&only)).take(25) {
            eprintln!("{f}");
        }
        let mut by: std::collections::BTreeMap<String, usize> = Default::default();
        for f in &fails {
            *by.entry(
                f.split(':')
                    .next()
                    .unwrap()
                    .split(' ')
                    .skip(2)
                    .collect::<Vec<_>>()
                    .join(" "),
            )
            .or_default() += 1;
        }
        panic!(
            "{} of {} vectors differ: {by:?}",
            fails.len(),
            n_enc + n_dec
        );
    }
}

fn hexs(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}
