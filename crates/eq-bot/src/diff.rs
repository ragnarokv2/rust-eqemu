//! The differential harness's comparison: two packet traces (from the C++ and the Rust servers) and
//! two sets of database rows, compared per opcode with masks for what is allowed to differ (session
//! ids, keys, timestamps, RNG). Every mask carries a reason; whatever is left is "unexplained".

use std::collections::BTreeMap;

use crate::net::Captured;

/// One packet of a trace, with its opcode named.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub link: &'static str,
    pub sent: bool,
    pub op: String,
    pub body: Vec<u8>,
}

/// Name a capture: world and zone opcodes through eq-rof2's table, login opcodes by number.
pub fn trace(cap: &[Captured]) -> Vec<Entry> {
    cap.iter()
        .map(|c| Entry {
            link: c.link,
            sent: c.sent,
            op: if c.link == "login" {
                format!("login:{:#06x}", c.wire)
            } else if c.wire == 0 {
                "OP_0(unmapped)".to_string()
            } else {
                let e = eq_rof2::opcodes().eq_to_emu(c.wire);
                if e.0 == 0 {
                    format!("wire:{:#06x}", c.wire)
                } else {
                    e.name().to_string()
                }
            },
            body: c.body.clone(),
        })
        .collect()
}

/// A part of a packet that may differ, and why.
#[derive(Clone, Copy, Debug)]
pub struct Mask {
    pub op: &'static str,
    /// byte range [from, from+len) is ignored; `len == usize::MAX`: the whole body (and its length)
    pub from: usize,
    pub len: usize,
    /// `from` counts from the end of the body's leading NUL terminated name (spawn packets)
    pub after_name: bool,
    /// instead of a byte range: a function that blanks what may differ (item serial numbers...)
    pub custom: Option<fn(&mut [u8])>,
    pub why: &'static str,
}

#[derive(Debug, Default, PartialEq)]
pub struct OpDiff {
    pub count_a: usize,
    pub count_b: usize,
    pub identical: usize,
    /// equal once the masks are applied
    pub explained: usize,
    /// (occurrence index, first differing offset or None for a length difference, len a, len b, up to 16
    /// bytes of each from that offset, as hex)
    pub unexplained: Vec<(usize, Option<usize>, usize, usize, String, String)>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub ops: BTreeMap<String, OpDiff>,
}

impl Report {
    /// Differences that no mask explains: count mismatches and body mismatches.
    pub fn unexplained(&self) -> usize {
        self.ops
            .values()
            .map(|d| d.unexplained.len() + d.count_a.abs_diff(d.count_b))
            .sum()
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "unexplained": self.unexplained(),
            "ops": self.ops.iter().map(|(k, d)| serde_json::json!({
                "op": k, "cpp": d.count_a, "rust": d.count_b, "identical": d.identical,
                "explained": d.explained,
                "unexplained": d.unexplained.iter().map(|(i, off, la, lb, ha, hb)| serde_json::json!({
                    "n": i, "first_diff": off, "len_cpp": la, "len_rust": lb, "cpp": ha, "rust": hb})).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}

/// The body with the masked parts blanked.
pub fn masked(op: &str, body: &[u8], masks: &[Mask]) -> Vec<u8> {
    let mut b = body.to_vec();
    for m in masks.iter().filter(|m| m.op == op) {
        if let Some(f) = m.custom {
            f(&mut b);
            continue;
        }
        if m.len == usize::MAX {
            return vec![];
        }
        let base = if m.after_name {
            body.iter().position(|&c| c == 0).map_or(0, |n| n + 1)
        } else {
            0
        };
        for x in b.iter_mut().skip(base + m.from).take(m.len) {
            *x = 0;
        }
    }
    b
}

/// Compare per (link, direction, opcode): the n-th occurrence on one side against the n-th on the other.
/// `unordered` opcodes are compared as sets: both sides' (masked) bodies sorted before pairing.
pub fn compare(a: &[Entry], b: &[Entry], masks: &[Mask], unordered: &[&str]) -> Report {
    let key = |e: &Entry| format!("{} {} {}", e.link, if e.sent { ">" } else { "<" }, e.op);
    let mut groups: BTreeMap<String, (Vec<&Entry>, Vec<&Entry>)> = BTreeMap::new();
    for e in a {
        groups.entry(key(e)).or_default().0.push(e);
    }
    for e in b {
        groups.entry(key(e)).or_default().1.push(e);
    }
    let mut r = Report::default();
    for (k, (mut xa, mut xb)) in groups {
        let op = xa
            .first()
            .or(xb.first())
            .map(|e| e.op.clone())
            .unwrap_or_default();
        if unordered.contains(&op.as_str()) {
            let key = |e: &&Entry| masked(&op, &e.body, masks);
            xa.sort_by_key(key);
            xb.sort_by_key(key);
        }
        let d = r.ops.entry(k).or_default();
        d.count_a = xa.len();
        d.count_b = xb.len();
        if unordered.contains(&op.as_str()) {
            // a set: the entries both sides have are matched first, so one extra entry (a random spawn
            // pick) does not shift every pair after it; only the leftovers are paired up
            let mut rest_b = xb.clone();
            xa.retain(|p| {
                let mp = masked(&op, &p.body, masks);
                match rest_b
                    .iter()
                    .position(|q| masked(&op, &q.body, masks) == mp)
                {
                    Some(j) => {
                        if p.body == rest_b[j].body {
                            d.identical += 1;
                        } else {
                            d.explained += 1;
                        }
                        rest_b.remove(j);
                        false
                    }
                    None => true,
                }
            });
            xb = rest_b;
        }
        for (i, (p, q)) in xa.iter().zip(&xb).enumerate() {
            if p.body == q.body {
                d.identical += 1;
                continue;
            }
            let (mp, mq) = (masked(&op, &p.body, masks), masked(&op, &q.body, masks));
            if mp == mq {
                d.explained += 1;
            } else {
                let off = mp.iter().zip(&mq).position(|(x, y)| x != y);
                let hex = |b: &[u8]| -> String {
                    b.iter()
                        .skip(off.unwrap_or(0))
                        .take(8)
                        .map(|x| format!("{x:02x}"))
                        .collect()
                };
                // the differing byte runs, "offset+length"
                let mut runs: Vec<String> = vec![];
                let mut j = 0;
                while j < mp.len().min(mq.len()) && runs.len() < 12 {
                    if mp[j] != mq[j] {
                        let st = j;
                        while j < mp.len().min(mq.len()) && mp[j] != mq[j] {
                            j += 1;
                        }
                        runs.push(format!("{st}+{}", j - st));
                    }
                    j += 1;
                }
                d.unexplained.push((
                    i,
                    off,
                    p.body.len(),
                    q.body.len(),
                    hex(&p.body),
                    format!("{} | {}", hex(&q.body), runs.join(",")),
                ));
            }
        }
    }
    r
}

/// The result of comparing spawn packets by spawn point instead of by order.
#[derive(Debug, Default, PartialEq)]
pub struct SpawnReport {
    /// same spawn point, same NPC (name without its number): bodies equal after masking ids/numbers
    pub same: usize,
    /// same spawn point, a different NPC: the spawn group's random pick (explained by RNG)
    pub rng_pick: usize,
    /// a spawn point only one side has (a spawn chance below 100 rolled differently)
    pub only_cpp: usize,
    pub only_rust: usize,
    /// same spawn point and NPC, different bytes: (name, first differing offset, len cpp, len rust, runs)
    pub unexplained: Vec<(String, usize, usize, usize, String)>,
}

fn base_name(n: &str) -> &str {
    n.trim_end_matches(|c: char| c.is_ascii_digit())
}

/// A spawn body with its id and the number at the end of the name zeroed.
fn spawn_norm(body: &[u8]) -> Vec<u8> {
    let mut b = body.to_vec();
    if let Some(n) = b.iter().position(|&c| c == 0) {
        let mut i = n;
        while i > 0 && b[i - 1].is_ascii_digit() {
            i -= 1;
            b[i] = b'0';
        }
        for x in b.iter_mut().skip(n + 1).take(4) {
            *x = 0;
        }
    }
    b
}

/// Compare OP_ZoneEntry / OP_NewSpawn bodies keyed by position (rounded to a unit) and NPC name.
type SpawnGroups<'a> =
    std::collections::BTreeMap<(i32, i32, i32), Vec<(crate::wire::SpawnInfo, &'a Entry)>>;

fn group_spawns(v: &[Entry]) -> SpawnGroups<'_> {
    let mut m = SpawnGroups::new();
    for e in v.iter().filter(|e| e.op == "OP_ZoneEntry" && !e.sent) {
        if let Some(s) = crate::wire::spawn(&e.body) {
            m.entry((s.x.round() as i32, s.y.round() as i32, s.z.round() as i32))
                .or_default()
                .push((s, e));
        }
    }
    for l in m.values_mut() {
        l.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    }
    m
}

pub fn compare_spawns(cpp: &[Entry], rust: &[Entry]) -> SpawnReport {
    let (ga, gb) = (group_spawns(cpp), group_spawns(rust));
    let mut r = SpawnReport::default();
    for (k, la) in &ga {
        let Some(lb) = gb.get(k) else {
            r.only_cpp += la.len();
            continue;
        };
        let mut used = vec![false; lb.len()];
        let mut rest = vec![];
        for (sa, ea) in la {
            let hit = lb
                .iter()
                .enumerate()
                .find(|(i, (sb, _))| !used[*i] && base_name(&sb.name) == base_name(&sa.name));
            match hit {
                Some((i, (_, eb))) => {
                    used[i] = true;
                    let (x, y) = (spawn_norm(&ea.body), spawn_norm(&eb.body));
                    if x == y {
                        r.same += 1;
                    } else {
                        let off = x.iter().zip(&y).position(|(p, q)| p != q).unwrap_or(0);
                        let mut runs = vec![];
                        let mut j = 0;
                        while j < x.len().min(y.len()) && runs.len() < 8 {
                            if x[j] != y[j] {
                                let st = j;
                                while j < x.len().min(y.len()) && x[j] != y[j] {
                                    j += 1;
                                }
                                runs.push(format!("{st}+{}", j - st));
                            }
                            j += 1;
                        }
                        let hx = |b: &[u8]| -> String {
                            b.iter()
                                .skip(off)
                                .take(4)
                                .map(|v| format!("{v:02x}"))
                                .collect()
                        };
                        runs.push(format!("cpp {} rust {}", hx(&x), hx(&y)));
                        r.unexplained.push((
                            sa.name.clone(),
                            off,
                            x.len(),
                            y.len(),
                            runs.join(","),
                        ));
                    }
                }
                None => rest.push(sa),
            }
        }
        let free = used.iter().filter(|u| !**u).count();
        let paired = rest.len().min(free);
        r.rng_pick += paired;
        r.only_cpp += rest.len() - paired;
        r.only_rust += free - paired;
    }
    for (k, lb) in &gb {
        if !ga.contains_key(k) {
            r.only_rust += lb.len();
        }
    }
    r
}

/// Rows of the tables a scenario touched: table -> rows (column -> value as text).
pub type Rows = BTreeMap<String, Vec<BTreeMap<String, String>>>;

/// Compare two row sets, ignoring `volatile` columns (ids, timestamps...). Returns one line per
/// unexplained difference.
pub fn compare_rows(a: &Rows, b: &Rows, volatile: &[&str]) -> Vec<String> {
    let canon = |rows: &Vec<BTreeMap<String, String>>| {
        let mut v: Vec<BTreeMap<String, String>> = rows
            .iter()
            .map(|r| {
                r.iter()
                    .filter(|(c, _)| !volatile.contains(&c.as_str()))
                    .map(|(c, x)| (c.clone(), x.clone()))
                    .collect()
            })
            .collect();
        v.sort_by_key(|r| (r.get("name").cloned(), format!("{r:?}")));
        v
    };
    let mut out = vec![];
    for t in a
        .keys()
        .chain(b.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        let (ra, rb) = (
            canon(a.get(t).unwrap_or(&vec![])),
            canon(b.get(t).unwrap_or(&vec![])),
        );
        if ra.len() != rb.len() {
            out.push(format!(
                "{t}: {} row(s) in C++, {} in Rust",
                ra.len(),
                rb.len()
            ));
        }
        for (i, (x, y)) in ra.iter().zip(&rb).enumerate() {
            for c in x
                .keys()
                .chain(y.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                if x.get(c) != y.get(c) {
                    // the row's identity, where the table has one (id, skill_id, ...), so a position is not all there is
                    let key: String = ["id", "skill_id", "name"]
                        .iter()
                        .filter_map(|k| x.get(*k).map(|v| format!(" {k}={v}")))
                        .collect();
                    out.push(format!(
                        "{t}[{i}].{c}: C++ {:?} vs Rust {:?}{key}",
                        x.get(c),
                        y.get(c)
                    ));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(op: &str, body: &[u8]) -> Entry {
        Entry {
            link: "zone",
            sent: false,
            op: op.into(),
            body: body.to_vec(),
        }
    }

    #[test]
    fn masks_explain_and_the_rest_is_reported() {
        let a = [e("OP_X", &[1, 2, 3]), e("OP_Y", &[1]), e("OP_Z", &[9])];
        let b = [e("OP_X", &[1, 9, 3]), e("OP_Y", &[2]), e("OP_W", &[0])];
        let m = [Mask {
            op: "OP_X",
            from: 1,
            len: 1,
            after_name: false,
            custom: None,
            why: "test",
        }];
        let r = compare(&a, &b, &m, &[]);
        assert_eq!(r.ops["zone < OP_X"].explained, 1);
        assert_eq!(
            r.ops["zone < OP_Y"].unexplained,
            vec![(0, Some(0), 1, 1, "01".to_string(), "02 | 0+1".to_string())]
        );
        // OP_Z only in C++, OP_W only in Rust: count mismatches
        assert_eq!(r.unexplained(), 3);
    }

    #[test]
    fn a_set_with_one_extra_entry_is_not_shifted() {
        let a = [e("OP_S", &[1]), e("OP_S", &[2]), e("OP_S", &[3])];
        let b = [
            e("OP_S", &[3]),
            e("OP_S", &[1]),
            e("OP_S", &[0]),
            e("OP_S", &[2]),
        ];
        let r = compare(&a, &b, &[], &["OP_S"]);
        let d = &r.ops["zone < OP_S"];
        assert_eq!((d.identical, d.count_a, d.count_b), (3, 3, 4));
        assert!(d.unexplained.is_empty());
    }

    #[test]
    fn rows_ignore_volatile_columns() {
        let row =
            |id: &str, x: &str| BTreeMap::from([("id".into(), id.into()), ("x".into(), x.into())]);
        let a = Rows::from([("t".into(), vec![row("1", "5")])]);
        let b = Rows::from([("t".into(), vec![row("7", "5")])]);
        assert!(compare_rows(&a, &b, &["id"]).is_empty());
        let c = Rows::from([("t".into(), vec![row("7", "6")])]);
        assert_eq!(compare_rows(&a, &c, &["id"]).len(), 1);
    }
}
