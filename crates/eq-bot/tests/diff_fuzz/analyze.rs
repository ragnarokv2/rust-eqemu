//! What a fuzz run found: the windows of every episode on both stacks, compared two ways, then clustered.
//!
//! (a) deterministic: when a window has the same outcome tokens on both stacks (the same opcodes, the same message
//!     ids, the same kinds of swing), its packets are compared with `diff::compare` and the masks of the harness;
//! (b) random outcomes: over every episode of the run, the rate of each token (a message, an opcode, a kind of
//!     swing) per cell (the action and its spell or skill) and the mean of the damage are tested between the stacks
//!     (two-proportion z, Welch z), and a difference is real only with |z| above `Z_MIN` and enough samples.
//!
//! No database, no bot: a function of what the windows hold, so it is tested with made-up windows.

use std::collections::{BTreeMap, BTreeSet};

use eq_bot::diff::{self, Entry, Mask};

use super::episode::{Action, Episode};

/// |z| a rate or a mean must exceed (p about 6e-5 for one test)
pub const Z_MIN: f64 = 4.0;
/// samples (windows, swings, hits) each side needs for a rate
pub const MIN_N: u64 = 8;
/// samples each side needs for a mean
pub const MIN_MEAN_N: u64 = 30;
/// the smallest difference of two rates, or of two means relative to the larger, worth a report
pub const MIN_RATE_GAP: f64 = 0.10;
pub const MIN_MEAN_GAP: f64 = 0.05;

/// Ops whose number per window is a roll or a timer: the deterministic compare does not count them.
const COUNT_FREE: &[&str] = &[
    "OP_Damage",
    "OP_Animation",
    "OP_HPUpdate",
    "OP_MobHealth",
    "OP_ExpUpdate",
    "OP_Buff",
    "OP_ManaChange",
    "OP_SimpleMessage",
    "OP_FormattedMessage",
    "OP_SpecialMesg",
    "OP_DeleteSpawn",
    "OP_Death",
    "OP_SpawnAppearance",
];

/// One action of an episode as one stack showed it to the bot.
#[derive(Clone, Debug, Default)]
pub struct WinRec {
    pub kind: &'static str,
    pub cell: String,
    /// outcome tokens: "op:OP_Action", "msg:173", "swing:hit", "spelldmg:292"
    pub tokens: BTreeSet<String>,
    /// my swings: (outcome, damage)
    pub swings: Vec<(&'static str, i32)>,
    /// the damage of my spells that landed
    pub spell_dmg: Vec<i32>,
    /// what the mates of a group saw (their own tokens): judged as rates only, never part of the byte compare's branch
    pub mate_tokens: BTreeSet<String>,
    pub entries: Vec<Entry>,
    /// the entity ids of the actors of the window on this stack: (what it is, its spawn id)
    pub ids: Vec<(u8, u16)>,
}

#[derive(Clone, Debug, Default)]
pub struct EpRes {
    pub err: Option<String>,
    pub wins: Vec<WinRec>,
    /// rows the character left in the database, one string each
    pub rows: Vec<String>,
    /// the character died: the actions after it were not done
    pub died: bool,
    /// a spell of the episode uses a reagent or makes an item: what it carries is left to the dice too
    pub items_roll: bool,
}

#[derive(Clone, Debug)]
pub struct Pair {
    pub ep: Episode,
    pub cpp: EpRes,
    pub rust: EpRes,
}

impl Pair {
    /// both stacks ran it without a harness error (a character that died has the windows up to its death; the first zone-in is a window too)
    pub fn ok(&self) -> bool {
        let done = |r: &EpRes| r.err.is_none() && (r.died || r.wins.len() >= self.ep.actions.len());
        done(&self.cpp) && done(&self.rust)
    }
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap()))
}
fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2)
        .map_or(0, |x| u16::from_le_bytes(x.try_into().unwrap()))
}

/// the text of a message with its numbers taken out: "You have slain a_gnoll_pup3!" -> "you have slain a_gnoll_pup#"
fn normalized(b: &[u8]) -> String {
    let s: String = String::from_utf8_lossy(b)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || " _.,!'-".contains(*c))
        .map(|c| {
            if c.is_ascii_digit() {
                '#'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    let mut out = String::new();
    for c in s.trim().chars() {
        if !(c == '#' && out.ends_with('#')) {
            out.push(c);
        }
    }
    out.chars().take(48).collect()
}

/// Episodes whose rows were left out of the compare because a roll took the stacks different ways (a death, a level-up...).
pub fn rows_skipped(pairs: &[Pair]) -> usize {
    pairs
        .iter()
        .filter(|p| p.ok() && !(same_dice(p) && same_hits(p)))
        .count()
}

/// What a mate (another character of the group) saw in the window: its tokens go into the leader's `mate_tokens`.
pub fn add_mate_tokens(w: &mut WinRec, mate: WinRec) {
    w.mate_tokens.extend(mate.tokens);
}

/// Casts of the NPC (OP_BeginCast: spell u32, caster u16 at 4): when and what it casts is its AI's timers and rolls, so each is
/// `npccast:<spell>` and counts as a dice outcome of the episode.
pub fn add_npc_casts(w: &mut WinRec, npc: u16) {
    let casts: Vec<String> = w
        .entries
        .iter()
        .filter(|e| e.op == "OP_BeginCast" && u16_at(&e.body, 4) == npc)
        .map(|e| format!("npccast:{}", u32_at(&e.body, 0)))
        .collect();
    w.tokens.extend(casts);
}

/// The ids of an opcode's body that say who it is about: (op, byte offsets of a u16 spawn id). Everyone near sees the packets
/// of the other characters playing at the same time; only the ones about this episode's actors are its window.
const ACTORS: &[(&str, &[usize])] = &[
    ("OP_Damage", &[0, 2]),
    ("OP_Action", &[0, 2]),
    ("OP_BeginCast", &[4]),
    ("OP_InterruptCast", &[0]),
    ("OP_DeleteSpawn", &[0]),
    ("OP_Death", &[0]),
    ("OP_WearChange", &[0]),
    ("OP_SpellEffect", &[0]),
    ("OP_SpawnAppearance", &[0]),
    ("OP_ChangeSize", &[0]),
    ("OP_Illusion", &[0]),
];

/// Is this packet about the episode (its character, its NPC, its pet), or about no one in particular?
/// `names` are the lower-case names of the character and the NPC: a message that names another fuzz character or NPC is not.
pub fn about_us(e: &Entry, ids: &[u16], names: &[String]) -> bool {
    // a wire opcode the capture could not name: nothing to say about it
    // (the doors of a zone are the door scenarios' business, and their order is not fixed)
    if e.op.starts_with("OP_0(") || e.op.starts_with("wire:") || e.op == "OP_SpawnDoor" {
        return false;
    }
    if let Some((_, at)) = ACTORS.iter().find(|(op, _)| *op == e.op) {
        return at.iter().any(|o| ids.contains(&u16_at(&e.body, *o)));
    }
    if matches!(
        e.op.as_str(),
        "OP_FormattedMessage" | "OP_SpecialMesg" | "OP_ChannelMessage"
    ) {
        let text = String::from_utf8_lossy(&e.body).to_lowercase();
        let other = text.contains("fzmob") || text.contains("fz");
        return !other || names.iter().any(|n| text.contains(n.as_str()));
    }
    true
}

/// The window as the runner takes it: of the packets since the action began, those that concern the actors. `me_before` is
/// our id before the action: a death and its zone-in inside the window give another, and the OP_Death names the old one.
pub fn window(
    action: &Action,
    me_before: u16,
    actors: &[u16],
    names: &[String],
    mut entries: Vec<Entry>,
) -> WinRec {
    let mut mine = actors.to_vec();
    mine.push(me_before);
    entries.retain(|e| about_us(e, &mine, names));
    record(action, me_before, entries)
}

/// Our ids for `unify`: the one we have after the action is 0; the one before it, when a zone-in changed it, is 7, so a
/// stack that still names the old one differs.
pub fn own_ids(me_before: u16, me: u16) -> Vec<(u8, u16)> {
    let mut ids = vec![(0, me)];
    if me_before != me {
        ids.push((7, me_before));
    }
    ids
}

/// The record of one window: the packets the zone sent the bot (noise filtered by the caller) and who the bot is.
pub fn record(action: &Action, me: u16, entries: Vec<Entry>) -> WinRec {
    let mut w = WinRec {
        kind: action.kind(),
        cell: action.cell(),
        ..WinRec::default()
    };
    for e in &entries {
        // which damage-over-time spells tick hangs on the resist and interrupt rolls: a token of its own, no part of the branch
        if let Some(spell) = tick_spell(e) {
            w.tokens.insert(format!("dot:{spell}"));
            continue;
        }
        w.tokens.insert(format!("op:{}", e.op));
        match e.op.as_str() {
            "OP_SimpleMessage" => {
                w.tokens.insert(format!("msg:{}", u32_at(&e.body, 0)));
            }
            "OP_FormattedMessage" => {
                let id = u32_at(&e.body, 4);
                w.tokens.insert(format!("fmsg:{id}"));
            }
            "OP_SpecialMesg" => {
                w.tokens.insert(format!(
                    "smesg:{}",
                    normalized(e.body.get(11..).unwrap_or(&[]))
                ));
            }
            // CombatDamage_Struct: target u16, source u16, type u8, spell u32 at 5 (0xFFFF: none, a melee swing; 0: a damage shield), damage i32 at 9
            "OP_Damage" if e.body.len() >= 13 => {
                let (src, spell) = (u16_at(&e.body, 2), u32_at(&e.body, 5));
                let (melee, shield) = (spell == 0xFFFF, spell == 0);
                let dmg = i32::from_le_bytes(e.body[9..13].try_into().unwrap());
                if shield {
                    // a damage shield (spell id 0, not a swing): its own kind
                    w.tokens.insert(format!(
                        "ds:{}:{}",
                        if src == me { "mine" } else { "theirs" },
                        outcome(dmg)
                    ));
                } else if src != me {
                    // the NPC's swings at us (and everybody else's): only the kinds
                    if melee {
                        w.tokens.insert(format!("theirs:{}", outcome(dmg)));
                    }
                } else if melee {
                    w.swings.push((outcome(dmg), dmg));
                    w.tokens.insert(format!("swing:{}", outcome(dmg)));
                } else {
                    w.tokens.insert(format!("spelldmg:{spell}"));
                    if dmg > 0 {
                        w.spell_dmg.push(dmg);
                    }
                }
            }
            _ => {}
        }
    }
    // another's death is a kill; our own is not
    if entries
        .iter()
        .any(|e| e.op == "OP_Death" && u32_at(&e.body, 0) != u32::from(me))
    {
        w.tokens.insert("kill".into());
    }
    // our own death (OP_Death naming us) puts us at the bind point by a zone-in of its own: what follows is the dice's, not a
    // byte compare's. (OP_PreLogoutReply cannot be the sign: RoF2 has no number for it. A profile without a death is no death
    // either: `det_diffs` reports it)
    if entries
        .iter()
        .any(|e| e.op == "OP_Death" && u32_at(&e.body, 0) == u32::from(me))
    {
        w.tokens.insert("respawn".into());
        // and a death the server sends no zone-in after never brings the player home (the bot's own dead flag cannot tell: the
        // bind zone is not booted here)
        if !entries
            .iter()
            .any(|e| !e.sent && e.op == "OP_ZonePlayerToBind")
        {
            w.tokens.insert("stranded".into());
        }
    }
    w.entries = entries;
    w
}

/// The spell of a damage-over-time line (YOUR_HIT_DOT, string 9072, which names it last).
fn tick_spell(e: &Entry) -> Option<String> {
    if e.op != "OP_FormattedMessage" || e.body.len() < 12 || u32_at(&e.body, 4) != 9072 {
        return None;
    }
    let mut args = e.body[12..].split(|&b| b == 0);
    args.rfind(|a| !a.is_empty())
        .map(|a| String::from_utf8_lossy(a).into_owned())
}

fn outcome(dmg: i32) -> &'static str {
    match dmg {
        d if d > 0 => "hit",
        0 => "miss",
        -1 => "block",
        -2 => "parry",
        -3 => "riposte",
        -4 => "dodge",
        _ => "invulnerable",
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// (b) the statistics
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Tally {
    pub k: u64,
    pub n: u64,
    pub sum: f64,
    pub sumsq: f64,
}

pub type Tallies = BTreeMap<(String, String), Tally>;

/// The dice-driven outcomes of a whole episode that make the state it leaves (gems, corpses, experience, buffs) not comparable:
/// a death, a level-up, a kill, a fizzle, a resist, a cast cut short.
pub fn dice(r: &EpRes) -> BTreeSet<&'static str> {
    let mut d: BTreeSet<&'static str> = r.wins.iter().flat_map(window_dice).collect();
    if r.died {
        d.insert("died");
    }
    d
}

/// A `cut` whose end is the character's own death (`Action::Cut`: the last digit is how).
fn asked_to_die(w: &WinRec) -> bool {
    w.kind == "die" || w.kind == "rez" || (w.kind == "cut" && w.cell.ends_with('1'))
}

/// The dice of one window (see `dice`).
fn window_dice(w: &WinRec) -> BTreeSet<&'static str> {
    let mut d = BTreeSet::new();
    for (tok, name) in [
        ("op:OP_LevelUpdate", "levelled up"),
        ("kill", "a kill"),
        ("msg:173", "fizzled"),
        ("msg:180", "fizzled"),
        // TARGET_RESISTED (spells.cpp:4492, 5188): no buff on the NPC, and no recourse on the caster
        ("fmsg:425", "resisted"),
        ("op:OP_InterruptCast", "interrupted"),
        ("died", "died"),
        ("respawn", "died"),
    ] {
        if w.tokens.contains(tok) {
            d.insert(name);
        }
    }
    // (a death the episode asked for is no roll)
    if asked_to_die(w) {
        d.remove("died");
    }
    // what the NPC does of its own accord: its casts (an NPC debuff lands in the buffs, even while the character camps) and
    // its swings, which a live NPC starts when it aggros
    if w.tokens.iter().any(|t| t.starts_with("npccast:")) {
        d.insert("the NPC cast");
    }
    if w.tokens.iter().any(|t| t.starts_with("theirs:")) {
        d.insert("the NPC swung");
    }
    d
}

/// Did the dice go the same way on both stacks, window by window (a fizzle of the first cast on one and of the third on the
/// other leaves other buffs and gems, though both "fizzled")? Only then is the state the episode leaves compared.
pub fn same_dice(p: &Pair) -> bool {
    let seq = |r: &EpRes| r.wins.iter().map(window_dice).collect::<Vec<_>>();
    p.cpp.died == p.rust.died && seq(&p.cpp) == seq(&p.rust)
}

/// Did the same spells hit? A proc of a weapon on one stack leaves buffs the other never had: only the buffs are not
/// compared then. (Whether a spell ever procs on a stack is the rates' to say: `window has spelldmg:<id>`)
pub fn same_hits(p: &Pair) -> bool {
    let hit = |r: &EpRes| -> BTreeSet<String> {
        let tokens = r.wins.iter().flat_map(|w| w.tokens.iter());
        tokens
            .filter(|t| t.starts_with("spelldmg:"))
            .cloned()
            .collect()
    };
    hit(&p.cpp) == hit(&p.rust)
}

fn tally_side(pairs: &[&Pair], rust: bool) -> Tallies {
    let mut t = Tallies::new();
    for p in pairs {
        let res = if rust { &p.rust } else { &p.cpp };
        // the episode as one sample: how often a character dies, levels, kills or fizzles, per class and over all
        for cell in [
            "episode:*".to_string(),
            format!("episode:class{}", p.ep.class),
        ] {
            let mut add = |metric: String, k: u64, n: u64| {
                let e = t.entry((cell.clone(), metric)).or_default();
                e.k += k;
                e.n += n;
            };
            add("windows".into(), 1, 1);
            for d in dice(res) {
                add(format!("window has {d}"), 1, 0);
            }
        }
        for w in &res.wins {
            let kind_cell = format!("{}:*", w.kind);
            let cells: Vec<&str> = if w.cell == kind_cell {
                vec![&w.cell]
            } else {
                vec![&w.cell, &kind_cell]
            };
            for c in cells {
                let mut add = |metric: String, k: u64, n: u64, x: f64| {
                    let e = t.entry((c.to_string(), metric)).or_default();
                    e.k += k;
                    e.n += n;
                    e.sum += x;
                    e.sumsq += x * x;
                };
                add("windows".into(), 1, 1, 0.0);
                for tok in &w.tokens {
                    add(format!("window has {tok}"), 1, 0, 0.0);
                }
                for tok in &w.mate_tokens {
                    add(format!("window has mate:{tok}"), 1, 0, 0.0);
                }
                for (o, d) in &w.swings {
                    add("swings".into(), 1, 1, 0.0);
                    add(format!("swing is {o}"), 1, 0, 0.0);
                    if *d > 0 {
                        add("damage of a hit".into(), 1, 1, f64::from(*d));
                    }
                }
                if !w.swings.is_empty() {
                    let n = w.swings.len() as f64;
                    add("swings per window".into(), 1, 1, n);
                }
                for d in &w.spell_dmg {
                    add("damage of a spell".into(), 1, 1, f64::from(*d));
                }
            }
        }
    }
    t
}

/// Signed z of a pooled two-proportion test.
pub fn z_prop(k1: u64, n1: u64, k2: u64, n2: u64) -> f64 {
    if n1 == 0 || n2 == 0 {
        return 0.0;
    }
    let (a, b) = (n1 as f64, n2 as f64);
    let p = (k1 + k2) as f64 / (a + b);
    let se = (p * (1.0 - p) * (1.0 / a + 1.0 / b)).sqrt();
    if se == 0.0 {
        return 0.0;
    }
    (k1 as f64 / a - k2 as f64 / b) / se
}

/// Signed z of Welch's test on two means.
pub fn z_mean(a: &Tally, b: &Tally) -> f64 {
    if a.n < 2 || b.n < 2 {
        return 0.0;
    }
    let var = |t: &Tally| {
        let (n, m) = (t.n as f64, t.sum / t.n as f64);
        ((t.sumsq - n * m * m) / (n - 1.0)).max(0.0)
    };
    let se = (var(a) / a.n as f64 + var(b) / b.n as f64).sqrt();
    if se == 0.0 {
        // no spread on either side: a different constant is a difference
        let (ma, mb) = (a.sum / a.n as f64, b.sum / b.n as f64);
        return if (ma - mb).abs() > 1e-9 {
            1e9_f64.copysign(ma - mb)
        } else {
            0.0
        };
    }
    (a.sum / a.n as f64 - b.sum / b.n as f64) / se
}

#[derive(Clone, Debug)]
pub struct Stat {
    pub cell: String,
    pub metric: String,
    /// (k, n) or (n, mean) per side
    pub cpp: (u64, u64, f64),
    pub rust: (u64, u64, f64),
    pub z: f64,
    pub mean: bool,
}

impl Stat {
    pub fn line(&self) -> String {
        if self.mean {
            format!(
                "{} / {}: C++ mean {:.1} (n {}) | Rust mean {:.1} (n {}) | z {:.1}",
                self.cell, self.metric, self.cpp.2, self.cpp.1, self.rust.2, self.rust.1, self.z
            )
        } else {
            format!(
                "{} / {}: C++ {}/{} = {:.1} % | Rust {}/{} = {:.1} % | z {:.1}",
                self.cell,
                self.metric,
                self.cpp.0,
                self.cpp.1,
                100.0 * self.cpp.2,
                self.rust.0,
                self.rust.1,
                100.0 * self.rust.2,
                self.z
            )
        }
    }
}

/// The cells and metrics whose rate or mean differs between the stacks beyond doubt.
pub fn stats(pairs: &[Pair]) -> Vec<Stat> {
    let (a, b) = tallies(pairs);
    stats_of(&a, &b)
}

/// The tallies of the episodes both stacks ran: (C++, Rust). The shards of a night add theirs and test the sums.
pub fn tallies(pairs: &[Pair]) -> (Tallies, Tallies) {
    let ok: Vec<&Pair> = pairs.iter().filter(|p| p.ok()).collect();
    (tally_side(&ok, false), tally_side(&ok, true))
}

/// Tallies as JSON: a map of "cell TAB metric" to the tally.
pub fn tallies_json(t: &Tallies) -> BTreeMap<String, Tally> {
    t.iter()
        .map(|((c, m), v)| (format!("{c}\t{m}"), *v))
        .collect()
}

/// `tallies_json` back, added to `into`.
/// Returns how many keys had no tab (a file that is not a `tallies_json`): they are not added.
pub fn add_tallies(into: &mut Tallies, json: &BTreeMap<String, Tally>) -> usize {
    let mut bad = 0;
    for (k, v) in json {
        let Some((c, m)) = k.split_once('\t') else {
            bad += 1;
            continue;
        };
        let e = into.entry((c.to_string(), m.to_string())).or_default();
        e.k += v.k;
        e.n += v.n;
        e.sum += v.sum;
        e.sumsq += v.sumsq;
    }
    bad
}

/// The signature a known-differences line matches for a rate: "stat cast window has msg:173".
pub fn stat_sig(s: &Stat) -> String {
    format!("stat {} {}", kind_of_cell(&s.cell), s.metric)
}

pub fn stats_of(a: &Tallies, b: &Tallies) -> Vec<Stat> {
    let keys: BTreeSet<&(String, String)> = a.keys().chain(b.keys()).collect();
    let none = Tally::default();
    let mut out = vec![];
    for key in keys {
        let (cell, metric) = key;
        if metric == "windows" || metric == "swings" {
            continue;
        }
        let (x, y) = (a.get(key).unwrap_or(&none), b.get(key).unwrap_or(&none));
        let denom = |t: &Tallies| -> u64 {
            let d = if metric.starts_with("swing is ") {
                "swings"
            } else {
                "windows"
            };
            t.get(&(cell.clone(), d.to_string())).map_or(0, |t| t.n)
        };
        if x.n > 0 || y.n > 0 {
            // a mean
            let least = if metric.starts_with("swings per") {
                MIN_N
            } else {
                MIN_MEAN_N
            };
            if x.n < least || y.n < least {
                continue;
            }
            let (ma, mb) = (x.sum / x.n as f64, y.sum / y.n as f64);
            let z = z_mean(x, y);
            if z.abs() > Z_MIN && (ma - mb).abs() / ma.abs().max(mb.abs()).max(1e-9) >= MIN_MEAN_GAP
            {
                out.push(Stat {
                    cell: cell.clone(),
                    metric: metric.clone(),
                    cpp: (x.k, x.n, ma),
                    rust: (y.k, y.n, mb),
                    z,
                    mean: true,
                });
            }
            continue;
        }
        let (n1, n2) = (denom(a), denom(b));
        if n1 < MIN_N || n2 < MIN_N {
            continue;
        }
        let z = z_prop(x.k, n1, y.k, n2);
        let (p1, p2) = (x.k as f64 / n1 as f64, y.k as f64 / n2 as f64);
        if z.abs() > Z_MIN && (p1 - p2).abs() >= MIN_RATE_GAP {
            out.push(Stat {
                cell: cell.clone(),
                metric: metric.clone(),
                cpp: (x.k, n1, p1),
                rust: (y.k, n2, p2),
                z,
                mean: false,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// (a) the deterministic compare
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Det {
    /// "melee OP_Damage @12"
    pub sig: String,
    pub cpp: String,
    pub rust: String,
}

fn hex(b: &[u8], from: usize) -> String {
    // EQBOT_FUZZ_WIDE=1: the whole packet (to place a difference in a long one)
    let wide = std::env::var_os("EQBOT_FUZZ_WIDE").is_some();
    b.iter()
        .skip(if wide { 0 } else { from.saturating_sub(8) })
        .take(if wide { usize::MAX } else { 40 })
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// Rolled numbers go out as text in the arguments of a message (the damage of a hit, a partial resist): digit runs of
/// OP_FormattedMessage's arguments and OP_SpecialMesg's text become one `#` before the bytes are compared. The string id and
/// the type, ahead of them, stay.
pub fn fold_numbers(e: &mut Entry) {
    let from = match e.op.as_str() {
        "OP_FormattedMessage" => 12,
        // 3 header bytes, msg_type u32, target_spawn_id u32, then the sayer, the unknown bytes and the text (rof2.cpp:3796-3824)
        "OP_SpecialMesg" => 11,
        _ => return,
    };
    if e.body.len() <= from {
        return;
    }
    // "%1 says '%T2'" (string 554): the sayer, then the id of what is said (`Mob::SayString`, mob.cpp:5064-5108), which is
    // compared as it is. Only a merchant's greeting, an id of 1144 to 1148 drawn at random with a handy item
    // (client_process.cpp:999-1004), is cut
    let mut said = 0..0;
    if e.op == "OP_FormattedMessage" && e.body[4..8] == 554u32.to_le_bytes() {
        let mut args = e.body[from..].split(|&b| b == 0);
        let sayer = args.next().map_or(0, <[u8]>::len);
        let id = args.next().unwrap_or_default();
        if matches!(id, b"1144" | b"1145" | b"1146" | b"1147" | b"1148") {
            // (the merchant stays)
            e.body.truncate(from + sayer + 1);
            return;
        }
    }
    // a pet's name is a draw: the first argument of what it says becomes "pet" (strings 554 and 5501)
    super::super::diff_cast::normalize(e);
    if e.op == "OP_FormattedMessage" && e.body[4..8] == 554u32.to_le_bytes() {
        let mut args = e.body[from..].split(|&b| b == 0);
        let sayer = args.next().map_or(0, <[u8]>::len);
        let id = args.next().unwrap_or_default();
        said = from + sayer + 1..from + sayer + 1 + id.len();
    }
    let mut out = e.body[..from].to_vec();
    for (i, &b) in e.body.iter().enumerate().skip(from) {
        if b.is_ascii_digit() && !said.contains(&i) {
            if out.last() != Some(&b'#') {
                out.push(b'#');
            }
        } else {
            out.push(b);
        }
    }
    e.body = out;
}

/// An area spell hits its targets in the order each server walks its lists: the OP_Actions of one caster and spell that land
/// on several targets go, among their own places, in the order of the actor they are on. Everything else stays as sent.
/// shortcut: a spell repeated on two targets with no OP_BeginCast between (a proc) is read as an area one; the spell table
/// would tell them apart.
fn by_target(entries: &mut [Entry], ids: &[(u8, u16)]) {
    let mut casts: Vec<((u16, u32), Vec<usize>)> = vec![];
    let mut open: BTreeMap<(u16, u32), usize> = BTreeMap::new();
    for (i, e) in entries.iter().enumerate() {
        if e.op == "OP_BeginCast" && e.body.len() >= 6 {
            open.retain(|k, _| k.0 != u16_at(&e.body, 4));
        } else if e.op == "OP_Action" && e.body.len() >= 37 {
            // Action_Struct on the wire: target u16, source u16, the spell u32 at 33
            let key = (u16_at(&e.body, 2), u32_at(&e.body, 33));
            let at = *open.entry(key).or_insert_with(|| {
                casts.push((key, vec![]));
                casts.len() - 1
            });
            casts[at].1.push(i);
        }
    }
    for (_, at) in casts {
        let mut hits: Vec<Entry> = at.iter().map(|&i| entries[i].clone()).collect();
        hits.sort_by_cached_key(|e| {
            let target = u16_at(&e.body, 0);
            ids.iter().find(|i| i.1 == target).map_or(u8::MAX, |i| i.0)
        });
        for (i, e) in at.into_iter().zip(hits) {
            entries[i] = e;
        }
    }
}

/// The two stacks give the same actor another spawn id (it depends on who zoned in first): where the n-th packet of an op
/// holds one actor's id on both sides at the same place, both become the same marker. Only a pair that is that actor on
/// both sides is forgiven; a field that happens to hold an id on one side only still differs.
pub fn unify(a: &mut [Entry], b: &mut [Entry], ia: &[(u8, u16)], ib: &[(u8, u16)]) {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    // the ids of bystanders, C++ to Rust and back, as the window first pairs them
    let (mut to, mut from) = (BTreeMap::new(), BTreeMap::new());
    for ea in a.iter_mut() {
        // (an item list is text and serial numbers: a pair of bytes in it that looks like an id is none)
        if ea.op == "OP_CharInventory" {
            continue;
        }
        let n = seen.entry(ea.op.clone()).or_default();
        let k = *n;
        *n += 1;
        let Some(eb) = b
            .iter_mut()
            .filter(|e| e.op == ea.op && e.link == ea.link && e.sent == ea.sent)
            .nth(k)
        else {
            continue;
        };
        if ea.body.len() != eb.body.len() {
            continue;
        }
        for o in 0..ea.body.len().saturating_sub(1) {
            let (x, y) = (u16_at(&ea.body, o), u16_at(&eb.body, o));
            for (label, ida) in ia {
                if x == *ida && ib.iter().any(|(l, idb)| l == label && *idb == y) {
                    for body in [&mut ea.body, &mut eb.body] {
                        body[o] = 0xF0 + *label;
                        body[o + 1] = 0xFE;
                    }
                }
            }
        }
        // an area spell's other target or caster: a bystander no actor list names, with another id on each stack. A packet on
        // or from the wrong one breaks the pairing and stays a difference
        if matches!(ea.op.as_str(), "OP_Action" | "OP_Damage") {
            for o in [0, 2] {
                let (x, y) = (u16_at(&ea.body, o), u16_at(&eb.body, o));
                let actor =
                    |ids: &[(u8, u16)], v: u16| v >> 8 == 0xFE || ids.iter().any(|i| i.1 == v);
                if x != 0
                    && y != 0
                    && !actor(ia, x)
                    && !actor(ib, y)
                    && *to.entry(x).or_insert(y) == y
                    && *from.entry(y).or_insert(x) == x
                {
                    eb.body[o..o + 2].copy_from_slice(&x.to_le_bytes());
                }
            }
        }
    }
}

/// Seconds-scale noise of a buff's time left: the stacks cast at different moments.
const TICK_SLACK: i32 = 1;

/// The duration of the first of the 42 buff records (80 bytes each) in the RoF2 player profile (`enc_big.rs`).
const PROFILE_BUFF_TICKS: usize = 9909 + 14;
const PROFILE_BUFFS: usize = 42;

/// The seconds a task has run, in OP_TaskDescription, follow the wall clock (rof2.cpp `ENCODE(OP_TaskDescription)` sends
/// `time(nullptr) - StartTime`): how far a session's two runs can be apart there.
const ELAPSED_SLACK: i32 = 60;

/// Where that time is: after the header (17 bytes), the title's NUL, Duration and dur_code.
fn task_elapsed(b: &[u8]) -> Option<usize> {
    Some(17 + b.get(17..)?.iter().position(|&c| c == 0)? + 1 + 8)
}

/// `b` takes `a`'s seconds or ticks at `at` when they are no more than `most` apart.
fn slack(a: &[u8], b: &mut [u8], at: usize, most: i32) {
    if a.len() < at + 4 || b.len() < at + 4 {
        return;
    }
    let (ta, tb) = (u32_at(a, at) as i32, u32_at(b, at) as i32);
    // (-1 is a permanent buff, not a time)
    if ta >= 0 && tb >= 0 && (ta - tb).abs() <= most {
        b[at..at + 4].copy_from_slice(&a[at..at + 4]);
    }
}

/// Where each entry's ticks are in an OP_BuffCreate or OP_TargetBuffs (rof2.cpp `ENCODE(OP_BuffCreate)`): 11 bytes of
/// header, then per entry slot, spell, ticks, hits and the caster's name.
fn buff_ticks(b: &[u8]) -> Vec<usize> {
    let count = b.get(9..11).map_or(0, |x| u16::from_le_bytes([x[0], x[1]]));
    let (mut at, mut out) = (11, vec![]);
    for _ in 0..count {
        let Some(n) = b
            .get(at + 16..)
            .and_then(|r| r.iter().position(|&c| c == 0))
        else {
            break;
        };
        out.push(at + 8);
        at += 16 + n + 1;
    }
    out
}

/// What the n-th packets of an op may differ in that a mask of one body cannot tell: a tick of a buff's time left,
/// and an id that neither stack has a name for (a pet that came after the window). `b` takes `a`'s bytes there.
fn settle(a: &[Entry], b: &mut [Entry], ia: &[(u8, u16)], ib: &[(u8, u16)]) {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for ea in a {
        let n = seen.entry(ea.op.as_str()).or_default();
        let k = *n;
        *n += 1;
        let Some(eb) = b
            .iter_mut()
            .filter(|e| e.op == ea.op && e.link == ea.link && e.sent == ea.sent)
            .nth(k)
        else {
            continue;
        };
        if ea.body.len() != eb.body.len() {
            continue;
        }
        let ids: &[usize] = match ea.op.as_str() {
            "OP_TargetBuffs" | "OP_Buff" => &[0],
            "OP_Charm" => &[0, 4],
            "OP_SomeItemPacketMaybe" => &[48],
            _ => &[],
        };
        for &o in ids {
            let unnamed = |body: &[u8], named: &[(u8, u16)]| {
                body.len() >= o + 4 && {
                    let v = u32_at(body, o);
                    v != 0 && !named.iter().any(|(_, id)| u32::from(*id) == v)
                }
            };
            if unnamed(&ea.body, ia) && unnamed(&eb.body, ib) {
                eb.body[o..o + 4].copy_from_slice(&ea.body[o..o + 4]);
            }
        }
        if ea.op == "OP_TaskDescription"
            && let Some(x) = task_elapsed(&ea.body)
        {
            slack(&ea.body, &mut eb.body, x, ELAPSED_SLACK);
        }
        if ea.op == "OP_PlayerProfile" {
            for x in (0..PROFILE_BUFFS).map(|i| PROFILE_BUFF_TICKS + 80 * i) {
                slack(&ea.body, &mut eb.body, x, TICK_SLACK);
            }
        }
        if matches!(ea.op.as_str(), "OP_BuffCreate" | "OP_TargetBuffs") {
            for (x, y) in buff_ticks(&ea.body).into_iter().zip(buff_ticks(&eb.body)) {
                if x != y {
                    break;
                }
                slack(&ea.body, &mut eb.body, x, TICK_SLACK);
            }
        }
    }
}

/// Profile fields that only a fight and a camp leave to chance (vitals, skill-ups, thirst and hunger): the first zone-in
/// (`enter`) has had neither, so there they are compared.
fn after_camp_only(m: &Mask) -> bool {
    m.op == "OP_PlayerProfile" && matches!(m.from, 944 | 4616 | 13313)
}

/// The ops of a group or a raid: no roll makes one, so a window of a group or raid action has the same of them on both stacks
/// whatever the dice said (the window's other ops, hits and messages, are the dice's).
const SOCIAL_OPS: &[&str] = &[
    "OP_RaidUpdate",
    "OP_RaidDelegateAbility",
    "OP_MarkRaidNPC",
    "OP_MarkNPC",
    "OP_SetGroupTarget",
    "OP_GroupRoles",
    "OP_GroupAcknowledge",
    "OP_GroupFollow",
    "OP_GroupDisbandYou",
    "OP_GroupDisbandOther",
    "OP_GroupLeaderChange",
    "OP_RaidClearNPCMarks",
    "OP_ShopRequest",
    "OP_ShopPlayerBuy",
    "OP_ShopPlayerSell",
    "OP_ShopDelItem",
    "OP_ShopEnd",
    "OP_ShopEndConfirm",
    "OP_MoneyUpdate",
    "OP_TradeRequest",
    "OP_TradeRequestAck",
    "OP_FinishTrade",
    "OP_CancelTrade",
    "OP_TradeAcceptClick",
    "OP_TradeMoneyUpdate",
];

/// A group or raid op one stack sent in the window and the other did not, or a different number of them: the packets of the
/// window in order (op and its first word, a raid's action) are the evidence.
fn social_diffs(a: &WinRec, b: &WinRec, out: &mut Vec<Det>) {
    let seq = |w: &WinRec| -> Vec<(String, u32)> {
        w.entries
            .iter()
            .filter(|e| SOCIAL_OPS.contains(&e.op.as_str()))
            .map(|e| {
                let word = e
                    .body
                    .get(..4)
                    .map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
                (e.op.clone(), word)
            })
            .collect()
    };
    let (sa, sb) = (seq(a), seq(b));
    for op in SOCIAL_OPS {
        let n = |s: &[(String, u32)]| s.iter().filter(|(o, _)| o == op).count();
        if n(&sa) != n(&sb) {
            let show = |s: &[(String, u32)]| {
                let v: Vec<String> = s
                    .iter()
                    .map(|(o, w)| format!("{}:{w}", o.trim_start_matches("OP_")))
                    .collect();
                v.join(" ")
            };
            out.push(Det {
                sig: format!("{} {op} count", a.kind),
                cpp: show(&sa),
                rust: show(&sb),
            });
        }
    }
}

/// The longest time each spell was announced with in an OP_BuffCreate: the buff as it landed. The slack of `settle`
/// forgives a tick of the time left, and so would forgive a duration that is a tick wrong.
fn full_durations(wins: &[WinRec]) -> BTreeMap<u32, i32> {
    let mut out = BTreeMap::new();
    for e in wins.iter().flat_map(|w| &w.entries) {
        if e.op != "OP_BuffCreate" {
            continue;
        }
        for at in buff_ticks(&e.body) {
            let (spell, ticks) = (u32_at(&e.body, at - 4), u32_at(&e.body, at) as i32);
            let most = out.entry(spell).or_insert(ticks);
            *most = ticks.max(*most);
        }
    }
    out
}

/// The differences of one pair that hold whatever the dice said.
pub fn det_diffs(p: &Pair, masks: &[Mask], unordered: &[&str]) -> Vec<Det> {
    compare_pair(p, masks, unordered).0
}

/// The windows both stacks finished: all of them, or those before the action that failed on one.
pub fn compared_windows(p: &Pair) -> usize {
    p.cpp.wins.len().min(p.rust.wins.len())
}

/// Of the windows both stacks finished: how many there are, and how many of them were compared.
pub fn share(pairs: &[Pair]) -> (usize, usize) {
    let n: usize = pairs.iter().map(compared_windows).sum();
    let left: usize = pairs.iter().map(|p| compare_pair(p, &[], &[]).1).sum();
    (n, n - left)
}

/// The ticks of each damage-over-time spell over one life of the target: [C++, Rust].
#[derive(Default)]
struct Dots {
    ticks: BTreeMap<String, [u32; 2]>,
    /// a cast failed, or one stack's target died and the other's did not: the rates judge this life
    open: bool,
}

impl Dots {
    fn window(&mut self, a: &WinRec, b: &WinRec, out: &mut Vec<Det>) {
        let over = |w: &WinRec| {
            a.kind == "reset"
                || w.tokens.contains("kill")
                || w.tokens.contains("op:OP_PlayerProfile")
        };
        let (x, y) = (over(a), over(b));
        if x || y {
            self.end(out);
            self.open = x != y;
            return;
        }
        for (k, w) in [a, b].into_iter().enumerate() {
            let dice = window_dice(w);
            self.open |= ["fizzled", "resisted", "interrupted"]
                .iter()
                .any(|d| dice.contains(d));
            for spell in w.entries.iter().filter_map(tick_spell) {
                self.ticks.entry(spell).or_default()[k] += 1;
            }
        }
    }

    /// Which window a tick falls into is timing, but a spell that ticked twice on one stack and never on the other does not
    /// tick there, however few the episodes are.
    fn end(&mut self, out: &mut Vec<Det>) {
        for (spell, [c, r]) in std::mem::take(&mut self.ticks) {
            if !self.open && c.min(r) == 0 && c.max(r) >= 2 {
                out.push(Det {
                    sig: format!("dot {spell} never ticks"),
                    cpp: format!("{c} ticks"),
                    rust: format!("{r} ticks"),
                });
            }
        }
    }
}

/// `det_diffs`, and how many windows were left out because one stack's character had a new life and the other's had not.
pub fn compare_pair(p: &Pair, masks: &[Mask], unordered: &[&str]) -> (Vec<Det>, usize) {
    let mut out = vec![];
    let mut skipped = 0;
    let n = compared_windows(p);
    let rust = full_durations(&p.rust.wins[..n]);
    for (spell, ticks) in full_durations(&p.cpp.wins[..n]) {
        if let Some(theirs) = rust.get(&spell).filter(|t| **t != ticks) {
            out.push(Det {
                sig: format!("buff duration of spell {spell}"),
                cpp: format!("{ticks} ticks"),
                rust: format!("{theirs} ticks"),
            });
        }
    }
    // an OP_Death and no OP_ZonePlayerToBind (the runner waited for one), whatever the other stack did
    fn stranded(r: &EpRes) -> Option<&WinRec> {
        r.wins.iter().find(|w| w.tokens.contains("stranded"))
    }
    let (sa, sb) = (stranded(&p.cpp), stranded(&p.rust));
    if let Some(w) = sa.or(sb) {
        let show = |s: Option<&WinRec>| s.map_or("home", |_| "no zone-in").to_string();
        out.push(Det {
            sig: format!("{} stranded", w.kind),
            cpp: show(sa),
            rust: show(sb),
        });
    }
    // a stack whose character died and came back (its buffs gone, another id, the zone-in of its own) is not the other stack's:
    // what follows is another life, the rates of `died` judge the death
    let mut other_life = false;
    let mut dots = Dots::default();
    for (a, b) in p.cpp.wins.iter().zip(&p.rust.wins) {
        // a reset seeds both characters alike: what follows compares again (the reset itself, only if nothing had parted them)
        if other_life && a.kind == "reset" {
            other_life = false;
            skipped += 1;
            continue;
        }
        let dead = |w: &WinRec| w.tokens.contains("respawn");
        if !other_life && asked_to_die(a) && !(dead(a) && dead(b)) {
            let show = |w: &WinRec| (if dead(w) { "died" } else { "alive" }).to_string();
            out.push(Det {
                sig: format!("{} death", a.kind),
                cpp: show(a),
                rust: show(b),
            });
        }
        // what a cut leaves of its window is no roll either, also when the cut is a death both stacks asked for
        if !other_life && a.kind == "cut" {
            social_diffs(a, b, &mut out);
        }
        // a death that was asked for and that both got brings them into the same new life: what follows compares again
        if a.kind == "die" && dead(a) && dead(b) {
            other_life = false;
            dots.end(&mut out);
            dots.open = false;
            continue;
        }
        // (a resurrection both got: the same, and its window compares, the offer and the corpse looted)
        if a.kind == "rez" && dead(a) && dead(b) {
            other_life = false;
        } else {
            other_life |= a.tokens.contains("respawn") || b.tokens.contains("respawn");
        }
        if other_life {
            skipped += 1;
            dots.end(&mut out);
            dots.open = false;
            continue;
        }
        // a zone-in (the profile again) that one stack sent and the other did not, with nothing dead, is no roll
        let zoned = |w: &WinRec| w.tokens.contains("op:OP_PlayerProfile");
        if zoned(a) != zoned(b) {
            let show = |w: &WinRec| format!("{} profile", usize::from(zoned(w)));
            out.push(Det {
                sig: format!("{} OP_PlayerProfile count", a.kind),
                cpp: show(a),
                rust: show(b),
            });
            other_life = true;
            continue;
        }
        if matches!(
            a.kind,
            "group" | "disband" | "raid" | "lead" | "shop" | "trade"
        ) {
            social_diffs(a, b, &mut out);
        }
        dots.window(a, b, &mut out);
        let branch = |t: &&String| !t.starts_with("dot:");
        if a.tokens
            .iter()
            .filter(branch)
            .ne(b.tokens.iter().filter(branch))
        {
            // another branch of the dice: the rates of (b) judge that
            continue;
        }
        // the dice (who hit, for how much, how many swings, which spell ticked) are the rates' to judge, not a packet's
        let both = |spell: String| {
            let t = format!("dot:{spell}");
            a.tokens.contains(&t) && b.tokens.contains(&t)
        };
        let keep = |e: &Entry| e.op != "OP_Damage" && tick_spell(e).is_none_or(both);
        let mut ea: Vec<Entry> = a.entries.iter().filter(|e| keep(e)).cloned().collect();
        let mut eb: Vec<Entry> = b.entries.iter().filter(|e| keep(e)).cloned().collect();
        by_target(&mut ea, &a.ids);
        by_target(&mut eb, &b.ids);
        unify(&mut ea, &mut eb, &a.ids, &b.ids);
        settle(&ea, &mut eb, &a.ids, &b.ids);
        ea.iter_mut().chain(eb.iter_mut()).for_each(fold_numbers);
        let masks: Vec<Mask> = masks
            .iter()
            .copied()
            .filter(|m| a.kind != "enter" || !after_camp_only(m))
            .collect();
        let rep = diff::compare(&ea, &eb, &masks, unordered);
        for (key, od) in &rep.ops {
            let op = key.rsplit(' ').next().unwrap_or(key);
            if let Some((n, off, _, _, ha, hb)) = od.unexplained.first() {
                let at = |t: &[Entry]| {
                    t.iter()
                        .filter(|e| {
                            format!("zone < {}", e.op) == *key
                                || format!("{} < {}", e.link, e.op) == *key
                        })
                        .nth(*n)
                        .map(|e| hex(&e.body, off.unwrap_or(0)))
                        .unwrap_or_default()
                };
                // (an unordered op's `n` counts the leftovers of the match, not the packets: its own bytes then)
                let sorted = unordered.contains(&op);
                out.push(Det {
                    sig: format!(
                        "{} {op} @{}",
                        a.kind,
                        off.map_or("len".to_string(), |o| o.to_string())
                    ),
                    cpp: if sorted { ha.clone() } else { at(&ea) },
                    rust: if sorted { hb.clone() } else { at(&eb) },
                });
            } else if od.count_a != od.count_b && !COUNT_FREE.contains(&op) {
                out.push(Det {
                    sig: format!("{} {op} count", a.kind),
                    cpp: format!("{} packets", od.count_a),
                    rust: format!("{} packets", od.count_b),
                });
            }
        }
    }
    dots.end(&mut out);
    // the rows the character and its mates left. When a roll took the two stacks different ways their buffs, gems, pets and
    // corpses are not compared (`stats` has the rolls as rates); coin only after a death, experience after a death or a kill,
    // and what is carried also when a spell of the episode eats or makes items
    // (a side whose character was dead at the end has no rows collected: there is nothing to hold the others against)
    // (nor are there rows after an action that failed)
    if !p.ok() || p.cpp.died || p.rust.died {
        return (out, skipped);
    }
    let rolled = !same_dice(p);
    let procs = !same_hits(p);
    let any_side = |what: &str| dice(&p.cpp).contains(what) || dice(&p.rust).contains(what);
    let died = rolled && any_side("died");
    let killed = died || (rolled && any_side("a kill"));
    let items_rolled = killed || (rolled && (p.cpp.items_roll || p.rust.items_roll));
    let kills = |r: &EpRes| r.wins.iter().filter(|w| w.tokens.contains("kill")).count();
    // A roll that does not kill the character takes nothing it started with, so where those items are is still compared:
    // not how many are left (a longer fight shoots more arrows), and not what it looted (at random).
    let own: BTreeSet<u32> = (p.ep.gear.iter().map(|g| g.1))
        .chain(p.ep.store.iter().map(|s| s.1))
        .collect();
    let rows = |r: &EpRes| -> BTreeSet<String> {
        r.rows
            .iter()
            .filter_map(|row| match row.split_once("inventory:") {
                Some((mate, cols)) if items_rolled && !died => {
                    let mut cols = cols.split(',');
                    let (slot, item) = (cols.next()?, cols.next()?);
                    (own.contains(&item.parse().ok()?))
                        .then(|| format!("{mate}inventory:{slot},{item}"))
                }
                _ => Some(row.clone()),
            })
            .collect()
    };
    let (ca, cb) = (rows(&p.cpp), rows(&p.rust));
    for r in ca.symmetric_difference(&cb) {
        let table = r.split(':').next().unwrap_or("?");
        // (a mate's rows are "mate0 inventory:...": the same table, and nothing to compare once a mate died)
        let (mate, name) = table.rsplit_once(' ').unwrap_or(("", table));
        let mate_died = !mate.is_empty() && {
            let corpse = format!("{mate} character_corpses:");
            ca.iter().chain(&cb).any(|r| r.starts_with(&corpse))
        };
        let skip = match name {
            "character_buffs" | "character_pet_buffs" => rolled || procs,
            "character_memmed_spells"
            | "character_corpses"
            | "character_corpse_items"
            | "character_pet_info"
            | "character_pet_inventory" => rolled,
            "inventory" => died,
            "character_currency" => died,
            // (the same number of kills pays the same experience, whatever else rolled)
            "character_data" => died || (rolled && kills(&p.cpp) != kills(&p.rust)),
            // the task's kills and combines (activity 0 and 1) likewise; loot, fish and forage are rolls
            "character_activities" => match r.split(',').nth(1) {
                Some("0" | "1") => died || (rolled && kills(&p.cpp) != kills(&p.rust)),
                _ => rolled,
            },
            _ => false,
        };
        if skip || mate_died {
            continue;
        }
        out.push(Det {
            sig: format!("rows {table}"),
            cpp: if ca.contains(r) {
                r.clone()
            } else {
                "(none)".into()
            },
            rust: if cb.contains(r) {
                r.clone()
            } else {
                "(none)".into()
            },
        });
    }
    // Which loot dropped is open then, not how much of an item can turn up: more of one on the Rust side than on the C++
    // side, and than it started with plus one for each window that can hand one out, is a stack or a copy from nowhere.
    // shortcut: a drop that comes as a stack reads as extra, and a copy hides where there were more kills; read the corpses'
    // loot packets if either matters.
    if items_rolled {
        let held = |r: &EpRes| {
            let mut held = BTreeMap::<u32, u32>::new();
            for row in &r.rows {
                let Some(cols) = row.strip_prefix("inventory:") else {
                    continue;
                };
                let mut cols = cols.split(',').skip(1).map(|c| c.parse().unwrap_or(0));
                if let (Some(item), Some(charges)) = (cols.next(), cols.next()) {
                    *held.entry(item).or_default() += charges.max(1);
                }
            }
            held
        };
        let rolls =
            |w: &WinRec| matches!(w.kind, "forage" | "fish" | "craft") || w.tokens.contains("kill");
        let windows = p.cpp.wins.iter().zip(&p.rust.wins);
        let rolls = windows.filter(|(a, b)| rolls(a) || rolls(b)).count() as u32;
        let theirs = held(&p.cpp);
        for (item, n) in held(&p.rust) {
            let gear = p.ep.gear.iter().map(|g| g.1);
            let started = gear.chain(p.ep.store.iter().map(|s| s.1));
            let started = started.filter(|i| *i == item).count() as u32;
            let cpp = theirs.get(&item).copied().unwrap_or(0);
            if n > cpp.max(started + rolls) {
                out.push(Det {
                    sig: format!("rows item {item} from nowhere"),
                    cpp: cpp.to_string(),
                    rust: n.to_string(),
                });
            }
        }
    }
    (out, skipped)
}

// ---------------------------------------------------------------------------------------------------------------------
// clusters, known differences
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Cluster {
    /// the name a known-differences line matches: "det melee OP_Damage @12" or "stat cast window has msg:173"
    pub sig: String,
    pub deterministic: bool,
    pub count: u64,
    /// the smallest seed that shows it
    pub seed: u64,
    /// what the C++ and the Rust servers did there
    pub cpp: String,
    pub rust: String,
    pub detail: Vec<String>,
}

fn kind_of_cell(cell: &str) -> &str {
    cell.split(':').next().unwrap_or(cell)
}

/// All clusters, most windows first.
pub fn clusters(pairs: &[Pair], masks: &[Mask], unordered: &[&str]) -> Vec<Cluster> {
    let mut by: BTreeMap<String, Cluster> = BTreeMap::new();
    for p in pairs {
        for d in det_diffs(p, masks, unordered) {
            let sig = format!("det {}", d.sig);
            let c = by.entry(sig.clone()).or_insert_with(|| Cluster {
                sig,
                deterministic: true,
                count: 0,
                seed: u64::MAX,
                cpp: String::new(),
                rust: String::new(),
                detail: vec![],
            });
            c.count += 1;
            if p.ep.seed < c.seed {
                c.seed = p.ep.seed;
                c.cpp = d.cpp;
                c.rust = d.rust;
            }
        }
    }
    let ok: Vec<&Pair> = pairs.iter().filter(|p| p.ok()).collect();
    for s in stats(pairs) {
        let sig = stat_sig(&s);
        let c = by.entry(sig.clone()).or_insert_with(|| Cluster {
            sig,
            deterministic: false,
            count: 0,
            seed: u64::MAX,
            cpp: String::new(),
            rust: String::new(),
            detail: vec![],
        });
        c.count = c.count.max(s.cpp.1.min(s.rust.1));
        c.detail.push(s.line());
        // the smallest seed with a window of the cell where the token shows on one side only
        let tok = s.metric.strip_prefix("window has ").map(str::to_string);
        for p in &ok {
            let in_cell = |w: &WinRec| w.cell == s.cell || format!("{}:*", w.kind) == s.cell;
            for (a, b) in p.cpp.wins.iter().zip(&p.rust.wins) {
                let differs = match &tok {
                    Some(t) => in_cell(a) && a.tokens.contains(t) != b.tokens.contains(t),
                    None => in_cell(a),
                };
                if differs && p.ep.seed < c.seed {
                    c.seed = p.ep.seed;
                    let ops = |w: &WinRec| w.tokens.iter().cloned().collect::<Vec<_>>().join(" ");
                    c.cpp = ops(a);
                    c.rust = ops(b);
                }
            }
        }
    }
    let mut v: Vec<Cluster> = by.into_values().collect();
    v.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then(b.deterministic.cmp(&a.deterministic))
            .then(a.sig.cmp(&b.sig))
    });
    v
}

/// `*` matches any run of characters
pub fn glob(pat: &str, s: &str) -> bool {
    let parts: Vec<&str> = pat.split('*').collect();
    if parts.len() == 1 {
        return pat == s;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !s.starts_with(first) || s.len() < first.len() + last.len() || !s.ends_with(last) {
        return false;
    }
    let mut at = first.len();
    let end = s.len() - last.len();
    for m in &parts[1..parts.len() - 1] {
        match s[at..end].find(m) {
            Some(i) => at += i + m.len(),
            None => return false,
        }
    }
    true
}

/// `known.tsv`: a pattern, a tab, the reason; `#` lines and blank ones are comments.
pub fn parse_known(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut v = vec![];
    for (i, l) in text.lines().enumerate() {
        let l = l.trim_end();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        match l.split_once('\t') {
            Some((p, why)) if !p.trim().is_empty() && !why.trim().is_empty() => {
                v.push((p.trim().to_string(), why.trim().to_string()))
            }
            _ => {
                return Err(format!(
                    "known.tsv line {}: a pattern, a tab and a reason",
                    i + 1
                ));
            }
        }
    }
    Ok(v)
}

pub fn split_known(
    cs: Vec<Cluster>,
    known: &[(String, String)],
) -> (Vec<Cluster>, Vec<(Cluster, &str)>) {
    let (mut new, mut old) = (vec![], vec![]);
    for c in cs {
        match known.iter().find(|(p, _)| glob(p, &c.sig)) {
            Some((_, why)) => old.push((c, why.as_str())),
            None => new.push(c),
        }
    }
    (new, old)
}

#[cfg(test)]
mod tests {
    use super::super::episode::{Action, Episode};
    use super::*;

    fn ep(seed: u64, actions: Vec<Action>) -> Episode {
        Episode {
            seed,
            class: 1,
            level: 10,
            gear: vec![],
            store: vec![],
            npc: 5,
            mates: vec![],
            mate_spells: vec![],
            actions,
        }
    }
    fn win(a: &Action, toks: &[&str], swings: &[(&'static str, i32)]) -> WinRec {
        WinRec {
            kind: a.kind(),
            cell: a.cell(),
            tokens: toks.iter().map(|s| s.to_string()).collect(),
            swings: swings.to_vec(),
            ..WinRec::default()
        }
    }
    fn entry(op: &str, body: &[u8]) -> Entry {
        Entry {
            link: "zone",
            sent: false,
            op: op.into(),
            body: body.to_vec(),
        }
    }

    #[test]
    fn z_tests() {
        // the same rate: nothing; 30 % against 10 % over 200: far past 4
        assert!(z_prop(60, 200, 60, 200).abs() < 1e-9);
        assert!(z_prop(60, 200, 20, 200) > 4.0);
        let m = |n: u64, mean: f64, sd: f64| Tally {
            k: n,
            n,
            sum: n as f64 * mean,
            sumsq: n as f64 * (sd * sd * (n as f64 - 1.0) / n as f64 + mean * mean),
        };
        assert!(z_mean(&m(100, 50.0, 10.0), &m(100, 50.0, 10.0)).abs() < 1e-9);
        assert!(z_mean(&m(100, 60.0, 10.0), &m(100, 50.0, 10.0)) > 4.0);
        assert!(z_mean(&m(100, 51.0, 10.0), &m(100, 50.0, 10.0)).abs() < 4.0);
    }

    #[test]
    fn a_rate_that_differs_is_found_and_one_that_does_not_is_not() {
        let a = Action::Cast(7);
        let mut pairs = vec![];
        for i in 0..60u64 {
            // C++ resists a third of the time (message 3), the Rust side never; both fizzle (173) one in ten
            let fizz = i % 10 == 0;
            let c: &[&str] = if i % 3 == 0 {
                &["op:OP_Action", "msg:3"]
            } else if fizz {
                &["msg:173"]
            } else {
                &["op:OP_Action"]
            };
            let r: &[&str] = if fizz {
                &["msg:173"]
            } else {
                &["op:OP_Action"]
            };
            let mk = |t: &[&str]| EpRes {
                wins: vec![win(&a, t, &[])],
                ..EpRes::default()
            };
            pairs.push(Pair {
                ep: ep(100 + i, vec![a.clone()]),
                cpp: mk(c),
                rust: mk(r),
            });
        }
        let found = stats(&pairs);
        assert!(
            found
                .iter()
                .any(|s| s.cell == "cast:7" && s.metric == "window has msg:3"),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|s| s.metric.contains("msg:173")),
            "{found:?}"
        );
        let cl = clusters(&pairs, &[], &[]);
        let c = cl
            .iter()
            .find(|c| c.sig == "stat cast window has msg:3")
            .expect("a cluster");
        assert_eq!(c.seed, 100, "the smallest seed that shows it");
        assert!(!c.deterministic && c.count >= 40);
    }

    #[test]
    fn too_few_samples_and_means() {
        let a = Action::Melee(8);
        let mk = |d: i32| EpRes {
            wins: vec![win(&a, &["swing:hit"], &[("hit", d)])],
            ..EpRes::default()
        };
        // 5 windows: below the minimum, whatever the difference
        let few: Vec<Pair> = (0..5)
            .map(|i| Pair {
                ep: ep(i, vec![a.clone()]),
                cpp: mk(10),
                rust: mk(50),
            })
            .collect();
        assert!(stats(&few).is_empty());
        // 40 hits: C++ 100..139, Rust 130..169: the mean of a hit differs
        let many: Vec<Pair> = (0..40)
            .map(|i| Pair {
                ep: ep(i, vec![a.clone()]),
                cpp: mk(100 + i as i32),
                rust: mk(130 + i as i32),
            })
            .collect();
        let s = stats(&many);
        assert!(
            s.iter().any(|s| s.metric == "damage of a hit" && s.mean),
            "{s:?}"
        );
    }

    #[test]
    fn the_same_branch_is_compared_byte_for_byte() {
        let a = Action::Buff(9);
        let mut cw = win(&a, &["op:OP_Buff"], &[]);
        let mut rw = cw.clone();
        // (the first four bytes of an OP_Buff are the spawn id it is on)
        cw.entries = vec![entry("OP_Buff", &[1, 2, 3, 4, 5, 6])];
        rw.entries = vec![entry("OP_Buff", &[1, 2, 3, 4, 9, 6])];
        let p = Pair {
            ep: ep(7, vec![a.clone()]),
            cpp: EpRes {
                wins: vec![cw],
                rows: vec!["character_buffs:9".into()],
                ..EpRes::default()
            },
            rust: EpRes {
                wins: vec![rw],
                ..EpRes::default()
            },
        };
        let d = det_diffs(&p, &[], &[]);
        let sigs: Vec<&str> = d.iter().map(|d| d.sig.as_str()).collect();
        assert!(sigs.contains(&"buff OP_Buff @4"), "{sigs:?}");
        assert!(sigs.contains(&"rows character_buffs"), "{sigs:?}");
        // another branch of the dice is not compared by bytes
        let mut p2 = p.clone();
        p2.rust.wins[0].tokens.insert("msg:3".into());
        assert!(
            det_diffs(&p2, &[], &[])
                .iter()
                .all(|d| !d.sig.starts_with("buff OP_Buff"))
        );
        // an episode that failed on a stack has no rows and no rates, only its finished windows
        let mut p3 = p;
        p3.rust.err = Some("timeout".into());
        assert!(
            det_diffs(&p3, &[], &[])
                .iter()
                .all(|d| !d.sig.starts_with("rows "))
                && stats(&[p3]).is_empty()
        );
    }

    #[test]
    fn another_spawn_id_for_the_same_actor_is_forgiven_and_other_differences_are_not() {
        // me is 5 on C++ and 9 on Rust: a body that holds it at the same place is the same; a byte elsewhere is not
        let a = Action::Buff(9);
        let mk = |me: u16, tail: u8| {
            let mut b = vec![1, 0, 0, 0];
            b.extend(me.to_le_bytes());
            b.push(tail);
            let mut w = win(&a, &["op:OP_Action"], &[]);
            w.entries = vec![entry("OP_Action", &b)];
            w.ids = vec![(0, me)];
            w
        };
        let pair = |t: u8| Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: EpRes {
                wins: vec![mk(5, 7)],
                ..EpRes::default()
            },
            rust: EpRes {
                wins: vec![mk(9, t)],
                ..EpRes::default()
            },
        };
        assert!(det_diffs(&pair(7), &[], &[]).is_empty());
        let d = det_diffs(&pair(8), &[], &[]);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].sig, "buff OP_Action @6");
    }

    #[test]
    fn packets_about_other_actors_are_not_ours() {
        let mut dmg = vec![0u8; 13];
        dmg[0..2].copy_from_slice(&7u16.to_le_bytes());
        dmg[2..4].copy_from_slice(&8u16.to_le_bytes());
        assert!(!about_us(&entry("OP_Damage", &dmg), &[5, 6], &[]));
        assert!(about_us(&entry("OP_Damage", &dmg), &[5, 8], &[]));
        assert!(about_us(&entry("OP_ManaChange", &[1, 2]), &[5], &[]));
        let msg = |t: &str| {
            entry(
                "OP_FormattedMessage",
                format!("\0\0\0\0x\0{t}\0").as_bytes(),
            )
        };
        assert!(!about_us(
            &msg("Fzbad begins to cast a spell."),
            &[],
            &["fzbab".into()]
        ));
        assert!(about_us(
            &msg("Fzbab begins to cast a spell."),
            &[],
            &["fzbab".into()]
        ));
        assert!(about_us(&msg("You feel strong."), &[], &["fzbab".into()]));
    }

    #[test]
    fn rows_are_not_compared_when_the_dice_took_the_stacks_apart_and_the_death_rate_is_a_rate() {
        let a = Action::Melee(8);
        let mk = |died: bool, rows: &[&str]| EpRes {
            wins: vec![win(&a, &["op:OP_Damage"], &[])],
            rows: rows.iter().map(|s| s.to_string()).collect(),
            died,
            ..EpRes::default()
        };
        // C++ died (no gems saved), Rust did not: nothing to compare
        let p = Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: mk(true, &[]),
            rust: mk(false, &["character_memmed_spells:0,5"]),
        };
        assert!(det_diffs(&p, &[], &[]).is_empty());
        // the same outcome and different rows: a difference
        let p = Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: mk(false, &[]),
            rust: mk(false, &["character_memmed_spells:0,5"]),
        };
        assert_eq!(
            det_diffs(&p, &[], &[])[0].sig,
            "rows character_memmed_spells"
        );
        // 40 episodes: C++ characters die half the time, Rust ones never: a statistical cluster
        let pairs: Vec<Pair> = (0..40u64)
            .map(|i| Pair {
                ep: ep(i, vec![a.clone()]),
                cpp: mk(i % 2 == 0, &[]),
                rust: mk(false, &[]),
            })
            .collect();
        let cl = clusters(&pairs, &[], &[]);
        assert!(
            cl.iter().any(|c| c.sig == "stat episode window has died"),
            "{:?}",
            cl.iter().map(|c| &c.sig).collect::<Vec<_>>()
        );
    }

    #[test]
    fn rolled_numbers_in_message_arguments_are_not_a_difference() {
        let a = Action::Cast(7);
        let body = |n: &str, id: u8| {
            let mut b = vec![0u8; 4];
            b.extend([id, 0, 0, 0]);
            b.extend([4, 0, 0, 0]);
            b.extend(format!("mob\0{n}\0").bytes());
            b
        };
        let pair = |x: &str, y: &str, idy: u8| {
            let mk = |n: &str, id: u8| {
                let mut w = win(&a, &["fmsg:1"], &[]);
                w.entries = vec![entry("OP_FormattedMessage", &body(n, id))];
                EpRes {
                    wins: vec![w],
                    ..EpRes::default()
                }
            };
            Pair {
                ep: ep(1, vec![a.clone()]),
                cpp: mk(x, 1),
                rust: mk(y, idy),
            }
        };
        assert!(det_diffs(&pair("27", "130", 1), &[], &[]).is_empty());
        // another message, or other text, is still one
        assert_eq!(det_diffs(&pair("27", "27", 2), &[], &[]).len(), 1);
        assert_eq!(det_diffs(&pair("27", "x", 1), &[], &[]).len(), 1);
    }

    #[test]
    fn damage_shields_are_not_swings_and_special_messages_fold_from_byte_11() {
        let mut ds = vec![0u8; 13];
        ds[2..4].copy_from_slice(&5u16.to_le_bytes());
        ds[9..13].copy_from_slice(&7i32.to_le_bytes());
        let w = record(&Action::Melee(8), 5, vec![entry("OP_Damage", &ds)]);
        assert!(
            w.swings.is_empty() && w.tokens.contains("ds:mine:hit"),
            "{:?}",
            w.tokens
        );
        let sm = |t: &str| {
            let mut b = vec![0u8; 11];
            b.extend(t.bytes());
            let mut e = entry("OP_SpecialMesg", &b);
            fold_numbers(&mut e);
            e.body
        };
        assert_eq!(sm("hit for 27 points"), sm("hit for 130 points"));
        // a number in the header (the message type) is not text
        let mut e = entry(
            "OP_SpecialMesg",
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, b'1', b'2'],
        );
        fold_numbers(&mut e);
        assert_eq!(&e.body[..11], &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
        let p = |dead: bool| EpRes {
            died: dead,
            wins: vec![win(&Action::Sit, &[], &[])],
            ..EpRes::default()
        };
        let pairs = vec![
            Pair {
                ep: ep(1, vec![Action::Sit]),
                cpp: p(true),
                rust: p(false),
            },
            Pair {
                ep: ep(2, vec![Action::Sit]),
                cpp: p(false),
                rust: p(false),
            },
        ];
        assert_eq!(rows_skipped(&pairs), 1);
    }

    #[test]
    fn tallies_add_up_across_shards() {
        let a = Action::Cast(7);
        let mk = |has: bool| EpRes {
            wins: vec![win(&a, if has { &["msg:3"] } else { &[] }, &[])],
            ..EpRes::default()
        };
        let shard = |lo: u64| -> Vec<Pair> {
            (lo..lo + 16)
                .map(|i| Pair {
                    ep: ep(i, vec![a.clone()]),
                    cpp: mk(i % 2 == 0),
                    rust: mk(false),
                })
                .collect()
        };
        // sixteen samples a shard: z 3.3 alone, 4.7 in two
        assert!(stats(&shard(0)).is_empty());
        let (mut c, mut r) = (Tallies::new(), Tallies::new());
        for lo in [0, 100] {
            let (x, y) = tallies(&shard(lo));
            for (src, into) in [(x, &mut c), (y, &mut r)] {
                let j = tallies_json(&src);
                add_tallies(
                    into,
                    &serde_json::from_str(&serde_json::to_string(&j).unwrap()).unwrap(),
                );
            }
        }
        assert!(
            stats_of(&c, &r)
                .iter()
                .any(|s| s.metric == "window has msg:3"),
            "{:?}",
            stats_of(&c, &r)
        );
    }

    #[test]
    fn a_group_op_one_stack_does_not_send_is_a_difference_whatever_else_the_window_holds() {
        let a = Action::Group;
        let mk = |toks: &[&str], raid: &[u32]| {
            let mut w = win(&a, toks, &[]);
            w.entries = raid
                .iter()
                .map(|x| entry("OP_RaidUpdate", &x.to_le_bytes()))
                .collect();
            EpRes {
                wins: vec![w],
                ..EpRes::default()
            }
        };
        let p = Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: mk(&["op:OP_RaidUpdate", "theirs:hit"], &[1, 0, 30]),
            rust: mk(&["theirs:hit"], &[]),
        };
        let d = det_diffs(&p, &[], &[]);
        assert_eq!(d[0].sig, "group OP_RaidUpdate count");
        assert_eq!(d[0].cpp, "RaidUpdate:1 RaidUpdate:0 RaidUpdate:30");
        // a window of a spell cast is not one: its group packets are the dice's
        let c = Action::Cast(5);
        let q = Pair {
            ep: ep(1, vec![c.clone()]),
            cpp: EpRes {
                wins: vec![win(&c, &["op:OP_GroupUpdate"], &[])],
                ..EpRes::default()
            },
            rust: EpRes {
                wins: vec![win(&c, &[], &[])],
                ..EpRes::default()
            },
        };
        assert!(det_diffs(&q, &[], &[]).is_empty());
    }

    #[test]
    fn a_respawn_in_a_window_is_a_death_and_not_a_difference() {
        let a = Action::Raid;
        let mk = |profile: bool| {
            let entries = if profile {
                vec![
                    entry("OP_PlayerProfile", &[1, 2, 3, 4]),
                    entry("OP_RaidUpdate", &10u32.to_le_bytes()),
                ]
            } else {
                vec![]
            };
            EpRes {
                wins: vec![record(&a, 1, entries)],
                ..EpRes::default()
            }
        };
        let pair = |rust: EpRes| Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: mk(false),
            rust,
        };
        // a death (it is the episode's character, id 1) and its zone-in: nothing to compare
        let mut died = mk(true);
        let mut entries = died.wins[0].entries.clone();
        entries.insert(0, entry("OP_Death", &with(32, &[(0, 1)])));
        died.wins = vec![record(&a, 1, entries.clone())];
        assert!(died.wins[0].tokens.contains("stranded"));
        entries.push(entry("OP_ZonePlayerToBind", &[0; 16]));
        died.wins = vec![record(&a, 1, entries)];
        let p = pair(died);
        assert!(p.rust.wins[0].tokens.contains("respawn"));
        assert!(det_diffs(&p, &[], &[]).is_empty());
        // a zone-in with nothing dead, on one side only: a difference
        let p = pair(mk(true));
        assert!(!p.rust.wins[0].tokens.contains("respawn"));
        let d = det_diffs(&p, &[], &[]);
        assert_eq!(d[0].sig, "raid OP_PlayerProfile count");
    }

    #[test]
    fn a_mate_that_saw_something_else_does_not_switch_off_the_byte_compare() {
        let a = Action::Buff(9);
        let mk = |tail: u8, mate: &[&str]| {
            let mut w = win(&a, &["op:OP_Buff"], &[]);
            w.entries = vec![entry("OP_Buff", &[1, 2, 3, 4, tail])];
            w.mate_tokens = mate.iter().map(|s| s.to_string()).collect();
            EpRes {
                wins: vec![w],
                ..EpRes::default()
            }
        };
        let p = Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: mk(4, &["op:OP_Buff"]),
            rust: mk(5, &[]),
        };
        assert_eq!(det_diffs(&p, &[], &[])[0].sig, "buff OP_Buff @4");
        // and the mates' tokens are rates: the cell has them as `window has mate:...`
        let pairs: Vec<Pair> = (0..40)
            .map(|i| Pair {
                ep: ep(i, vec![a.clone()]),
                cpp: mk(4, &["op:OP_Buff"]),
                rust: mk(4, &[]),
            })
            .collect();
        assert!(
            stats(&pairs)
                .iter()
                .any(|s| s.metric == "window has mate:op:OP_Buff")
        );
    }

    #[test]
    fn what_the_npc_casts_and_swings_is_dice() {
        let a = Action::Sit;
        // OP_BeginCast: spell u32, caster u16 at 4
        let mut cast = 2160u32.to_le_bytes().to_vec();
        cast.extend(9u16.to_le_bytes());
        cast.extend([0u8; 4]);
        let mut w = win(&a, &["op:OP_BeginCast"], &[]);
        w.entries = vec![entry("OP_BeginCast", &cast)];
        add_npc_casts(&mut w, 9);
        assert!(w.tokens.contains("npccast:2160"));
        let mut other = win(&a, &[], &[]);
        other.entries = vec![entry("OP_BeginCast", &cast)];
        add_npc_casts(&mut other, 10);
        assert!(
            other.tokens.is_empty(),
            "somebody else's cast is not the NPC's"
        );
        let r = EpRes {
            wins: vec![w],
            ..EpRes::default()
        };
        assert!(dice(&r).contains("the NPC cast"));
        let swing = EpRes {
            wins: vec![win(&a, &["theirs:hit"], &[])],
            ..EpRes::default()
        };
        assert!(dice(&swing).contains("the NPC swung"));
    }

    #[test]
    fn a_resist_is_a_roll() {
        let a = Action::Cast(1);
        let side = |toks: &[&str]| EpRes {
            wins: vec![win(&a, toks, &[])],
            ..EpRes::default()
        };
        let p = Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: side(&["fmsg:425"]),
            rust: side(&["op:OP_BuffCreate"]),
        };
        assert!(dice(&p.cpp).contains("resisted") && !same_dice(&p));
    }

    #[test]
    fn a_fizzle_of_another_cast_is_another_roll() {
        let (a, b) = (Action::Cast(1), Action::Cast(2));
        let ep2 = ep(1, vec![a.clone(), b.clone()]);
        let side = |first: bool| EpRes {
            wins: vec![
                win(&a, if first { &["msg:173"] } else { &[] }, &[]),
                win(&b, if first { &[] } else { &["msg:173"] }, &[]),
            ],
            rows: vec!["character_buffs:0,5,10".into()],
            ..EpRes::default()
        };
        // both stacks "fizzled" once, but not the same cast: the buffs they leave are not comparable
        let mut p = Pair {
            ep: ep2.clone(),
            cpp: side(true),
            rust: side(false),
        };
        p.rust.rows.clear();
        assert_eq!(dice(&p.cpp), dice(&p.rust));
        assert!(!same_dice(&p) && det_diffs(&p, &[], &[]).is_empty() && rows_skipped(&[p]) == 1);
        // the same cast: compared
        let mut p = Pair {
            ep: ep2,
            cpp: side(true),
            rust: side(true),
        };
        p.rust.rows.clear();
        assert!(
            same_dice(&p)
                && det_diffs(&p, &[], &[])
                    .iter()
                    .any(|d| d.sig == "rows character_buffs")
        );
    }

    #[test]
    fn records_swings_messages_and_damage() {
        let mut dmg = vec![0u8; 13];
        dmg[2..4].copy_from_slice(&5u16.to_le_bytes());
        dmg[9..13].copy_from_slice(&(-4i32).to_le_bytes());
        let mut spell = dmg.clone();
        dmg[5..9].copy_from_slice(&0xFFFFu32.to_le_bytes());
        spell[5..9].copy_from_slice(&292u32.to_le_bytes());
        spell[9..13].copy_from_slice(&80i32.to_le_bytes());
        let msg = 173u32.to_le_bytes().to_vec();
        let w = record(
            &Action::Melee(8),
            5,
            vec![
                entry("OP_Damage", &dmg),
                entry("OP_Damage", &spell),
                entry("OP_SimpleMessage", &msg),
            ],
        );
        assert_eq!(w.swings, vec![("dodge", -4)]);
        assert_eq!(w.spell_dmg, vec![80]);
        for t in ["swing:dodge", "spelldmg:292", "msg:173", "op:OP_Damage"] {
            assert!(w.tokens.contains(t), "{t}");
        }
    }

    /// The signatures a made-up pair of one window gives that no known.tsv line hides, with the fuzzer's own masks.
    fn found(a: &Action, cpp: Vec<Entry>, rust: Vec<Entry>) -> Vec<String> {
        let ids = vec![(0u8, 7u16), (1, 9)];
        let side = |entries: Vec<Entry>| {
            let mut w = win(a, &[], &[]);
            w.entries = entries;
            w.ids = ids.clone();
            EpRes {
                wins: vec![w],
                ..EpRes::default()
            }
        };
        let p = Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: side(cpp),
            rust: side(rust),
        };
        let cs = clusters(&[p], &super::super::masks(), &[]);
        split_known(cs, &super::super::known())
            .0
            .into_iter()
            .map(|c| c.sig)
            .filter(|s| s.starts_with("det "))
            .collect()
    }

    fn with(len: usize, fields: &[(usize, u32)]) -> Vec<u8> {
        let mut b = vec![0u8; len];
        for &(o, v) in fields {
            b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn what_may_differ_hides_nothing_after_it() {
        let a = Action::Cast(1);
        let one = |op: &str, c: &[u8], r: &[u8]| found(&a, vec![entry(op, c)], vec![entry(op, r)]);
        let none: Vec<String> = vec![];

        // timer id, end, start
        let reuse = |id: u32, end: u32, start: u32| with(12, &[(0, id), (4, end), (8, start)]);
        let l = "OP_LinkedReuse";
        assert_eq!(one(l, &reuse(3, 1060, 1000), &reuse(3, 1075, 1015)), none);
        assert_eq!(
            one(l, &reuse(3, 1060, 1000), &reuse(4, 1060, 1000)).len(),
            1
        );
        assert_eq!(
            one(l, &reuse(3, 1060, 1000), &reuse(3, 1600, 1000)).len(),
            1
        );
        assert_eq!(
            one(l, &reuse(3, 1060, 1000), &reuse(3, 1060, 1000)[..8]).len(),
            1
        );

        // a buff list with one entry: count at 9, ticks at 19, the caster's name from 27
        let buffs = |ticks: u32, num_hits: u32| {
            let mut b = with(30, &[(15, 278), (19, ticks), (23, num_hits)]);
            b[9] = 1;
            b[27] = b'x';
            b
        };
        // the buff as it landed (100 ticks), then its time left
        let later = |op: &str, c: u32, r: u32| {
            let side = |left: u32| vec![entry(op, &buffs(100, 0)), entry(op, &buffs(left, 0))];
            found(&a, side(c), side(r))
        };
        assert_eq!(later("OP_BuffCreate", 60, 61), none);
        // the duration it landed with is no time left: a tick there is a difference
        assert_eq!(
            one("OP_BuffCreate", &buffs(60, 0), &buffs(61, 0)),
            ["det buff duration of spell 278"]
        );
        for op in ["OP_BuffCreate", "OP_TargetBuffs"] {
            assert_eq!(later(op, 60, 61), none);
            assert_eq!(later(op, 60, 62).len(), 1);
            assert_eq!(later(op, 6, 60).len(), 1);
            assert_eq!(one(op, &buffs(60, 0), &buffs(60, 5)).len(), 1);
        }

        let act = |heading: u32, spell: u32| with(56, &[(18, heading), (33, spell)]);
        assert_eq!(one("OP_Action", &act(35, 93), &act(36, 93)), none);
        assert_eq!(
            one("OP_Action", &act(35, 93), &act(36, 94)),
            ["det cast OP_Action @33"]
        );
        // a bystander's id differs between the stacks (the ids of `one`'s windows do not name it); no id at all does not
        let on = |target: u32| with(56, &[(0, target)]);
        assert_eq!(one("OP_Action", &on(21), &on(5)), none);
        assert_eq!(one("OP_Action", &on(21), &on(0)).len(), 1);

        // mana, thirst, minutes played and the character id may differ; the platinum between them may not
        let profile = |noise: u32, platinum: u32| {
            with(
                16000,
                &[
                    (944, noise),
                    (13269, platinum),
                    (13313, noise),
                    (14360, noise),
                    (15731, noise),
                ],
            )
        };
        let p = "OP_PlayerProfile";
        let zone = |c: &[u8], r: &[u8]| found(&Action::Zone, vec![entry(p, c)], vec![entry(p, r)]);
        assert_eq!(zone(&profile(1, 120), &profile(2, 120)), none);
        assert_eq!(
            zone(&profile(1, 120), &profile(2, 999)),
            ["det zone OP_PlayerProfile @13269"]
        );

        // an id nothing has a name for may differ; the NPC (9) for the character (7) may not
        let on = |id: u32| with(30, &[(0, id)]);
        for op in ["OP_TargetBuffs", "OP_Buff"] {
            assert_eq!(one(op, &on(501), &on(502)), none);
            assert_eq!(one(op, &on(9), &on(7)).len(), 1);
            assert_eq!(one(op, &on(9), &on(502)).len(), 1);
        }
        let shot = |source: u32, item: u32| with(68, &[(48, source), (56, item)]);
        let s = "OP_SomeItemPacketMaybe";
        assert_eq!(one(s, &shot(501, 8005), &shot(502, 8005)), none);
        assert_eq!(one(s, &shot(501, 8005), &shot(502, 8006)).len(), 1);
    }

    #[test]
    fn skills_and_vitals_are_compared_at_the_first_zone_in() {
        let p = "OP_PlayerProfile";
        for at in [944, 4620, 13313] {
            let pair = |a: &Action| {
                found(
                    a,
                    vec![entry(p, &with(16000, &[]))],
                    vec![entry(p, &with(16000, &[(at, 5)]))],
                )
            };
            assert_eq!(pair(&Action::Zone), Vec::<String>::new());
            assert_eq!(pair(&Action::Enter), [format!("det enter {p} @{at}")]);
        }
    }

    #[test]
    fn a_roll_does_not_hide_a_lost_item_or_coin() {
        let a = Action::Cast(1);
        let rows = |n: u32| {
            [
                "character_data",
                "character_pet_info",
                "character_pet_buffs",
                "character_pet_inventory",
                "inventory",
                "character_currency",
                "character_spells",
                "character_buffs",
                "character_memmed_spells",
                "character_corpses",
            ]
            .map(|t| format!("{t}:{n}"))
            .into_iter()
            // the task's kill count and its forage count
            .chain([0, 4].map(|a| format!("character_activities:{n},{a},{n}")))
            .collect::<Vec<_>>()
        };
        let tables = |toks: &[&str], items_roll: bool| -> BTreeSet<String> {
            let side = |toks: &[&str], n: u32| EpRes {
                wins: vec![win(&a, toks, &[])],
                rows: rows(n),
                items_roll,
                ..EpRes::default()
            };
            let p = Pair {
                ep: ep(1, vec![a.clone()]),
                cpp: side(toks, 120),
                rust: side(&[], 999),
            };
            det_diffs(&p, &[], &[])
                .into_iter()
                .map(|d| d.sig.trim_start_matches("rows ").to_string())
                .collect()
        };
        let set = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        let kept = set(&[
            "inventory",
            "character_currency",
            "character_data",
            "character_spells",
            "character_activities",
        ]);
        assert_eq!(tables(&["fmsg:425"], false), kept);
        // coin goes only with a death
        assert_eq!(
            tables(&["fmsg:425"], true),
            set(&[
                "character_currency",
                "character_data",
                "character_spells",
                "character_activities"
            ])
        );
        assert_eq!(
            tables(&["kill"], false),
            set(&["character_currency", "character_spells"])
        );
        assert_eq!(tables(&["died"], false), set(&["character_spells"]));
        // both killed, one also had a resist: the experience is still the same
        let side = |toks: &[&str], n: u32| EpRes {
            wins: vec![win(&a, toks, &[])],
            rows: rows(n),
            ..EpRes::default()
        };
        let p = Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: side(&["kill", "fmsg:425"], 120),
            rust: side(&["kill"], 999),
        };
        let sigs: Vec<String> = det_diffs(&p, &[], &[]).into_iter().map(|d| d.sig).collect();
        assert!(
            sigs.contains(&"rows character_data".to_string()),
            "{sigs:?}"
        );
        // what the character started with is followed through a roll: an item left on the cursor, not the arrows shot
        let moved = |cpp: &str, rust: &str| {
            let side = |toks: &[&str], row: &str| EpRes {
                wins: vec![win(&a, toks, &[])],
                rows: vec![row.to_string()],
                ..EpRes::default()
            };
            let mut ep = ep(1, vec![a.clone()]);
            ep.store = vec![(23, 1001)];
            let p = Pair {
                ep,
                cpp: side(&["kill"], cpp),
                rust: side(&[], rust),
            };
            det_diffs(&p, &[], &[]).len()
        };
        assert_eq!(moved("inventory:23,1001,20", "inventory:33,1001,20"), 2);
        assert_eq!(moved("inventory:23,1001,20", "inventory:23,1001,18"), 0);
        assert_eq!(moved("inventory:33,5,1", "inventory:33,6,1"), 0);
        assert_eq!(tables(&[], false).len(), 11, "the same dice: everything");
    }

    #[test]
    fn our_own_death_is_a_respawn_and_a_cancel_trade_alone_is_not() {
        // the packets of a death as the capture has them: the cancel of `SendLogoutPackets`, then the death (spawn id first)
        let cancel = entry("OP_CancelTrade", &[0; 8]);
        let death = |who: u32| entry("OP_Death", &with(32, &[(0, who)]));
        let respawn = |e: Vec<Entry>| record(&Action::Group, 7, e).tokens.contains("respawn");
        assert!(respawn(vec![cancel.clone(), death(7)]));
        assert!(!respawn(vec![cancel.clone(), death(9)]), "another's death");
        assert!(!respawn(vec![cancel.clone()]));
        // and a cancel that only one stack sends is reported
        let d = found(&Action::Group, vec![], vec![cancel]);
        assert!(
            d.contains(&"det group OP_CancelTrade count".to_string()),
            "{d:?}"
        );
    }

    #[test]
    fn what_an_npc_or_pet_says_is_compared_but_a_merchants_greeting() {
        // OP_FormattedMessage: unknown, string id 554, chat type, then the arguments as NUL strings
        let say = |args: &[&str]| {
            let mut b = with(12, &[(4, 554), (8, 10)]);
            for a in args {
                b.extend(a.bytes());
                b.push(0);
            }
            b
        };
        let one = |c: &[&str], r: &[&str]| {
            let m = "OP_FormattedMessage";
            found(
                &Action::PetCmd(2),
                vec![entry(m, &say(c))],
                vec![entry(m, &say(r))],
            )
        };
        let none = Vec::<String>::new();
        // "Following you, Master." against "As you wish, Oh great one."
        assert_eq!(one(&["Pet", "1196"], &["Pet", "1198"]).len(), 1);
        assert_eq!(one(&["Pet", "1196"], &["Pet", "1196"]), none);
        // a greeting draws its line and the item it praises
        let greet = |id, item| ["Merchant", id, "Me", item];
        assert_eq!(
            one(&greet("1145", "a Bread"), &greet("1148", "a Torch")),
            none
        );
        assert_eq!(
            one(&greet("1145", "a Bread"), &["Merchant", "1196"]).len(),
            1
        );
    }

    #[test]
    fn the_order_an_area_spell_walks_its_targets_is_not_a_difference() {
        let on = |target: u32| entry("OP_Action", &with(56, &[(0, target)]));
        let hits = |c: [u32; 2], r: [u32; 2]| {
            found(&Action::Cast(1), c.map(on).to_vec(), r.map(on).to_vec())
        };
        // 9 is the npc; 30 and 31 are whoever else stands in the area
        assert_eq!(hits([30, 9], [9, 31]), Vec::<String>::new());
        assert_eq!(hits([30, 31], [9, 31]).len(), 1);
    }

    /// OP_Action as it is on the wire: target, source, and the spell at 33.
    fn action(target: u16, source: u16, spell: u32) -> Entry {
        let mut b = with(39, &[(33, spell)]);
        b[..2].copy_from_slice(&target.to_le_bytes());
        b[2..4].copy_from_slice(&source.to_le_bytes());
        entry("OP_Action", &b)
    }

    // the planted faults the comparer once hid: each stays a difference

    #[test]
    fn a_hit_on_or_from_the_wrong_bystander_is_a_difference() {
        let cast = |c: Vec<Entry>, r: Vec<Entry>| found(&Action::Cast(1), c, r).len();
        // 30 and 31 are two bystanders on the C++ side, 40 and 41 on the Rust one
        let two = |a, b| vec![action(a, 7, 5), action(b, 7, 6)];
        assert_eq!(cast(two(30, 30), two(40, 40)), 0);
        assert_eq!(cast(two(30, 31), two(40, 41)), 0);
        assert_eq!(cast(two(30, 30), two(40, 41)), 1);
        assert_eq!(cast(two(30, 31), two(40, 40)), 1);
        let from = |a, b| vec![action(7, a, 5), action(7, b, 6)];
        assert_eq!(cast(from(30, 30), from(40, 41)), 1);
    }

    #[test]
    fn two_hits_swapped_in_order_are_a_difference_unless_one_cast_made_them() {
        let cast = |c: Vec<Entry>, r: Vec<Entry>| found(&Action::Cast(1), c, r).len();
        // two spells on two targets, then in the other order
        let (me, npc) = (action(7, 9, 5), action(9, 7, 6));
        assert_eq!(cast(vec![me.clone(), npc.clone()], vec![npc, me]), 1);
        // one spell cast on the one, then on the other
        let begin = entry("OP_BeginCast", &with(8, &[(0, 5), (4, 7)]));
        let casts = |a, b| {
            vec![
                begin.clone(),
                action(a, 7, 5),
                begin.clone(),
                action(b, 7, 5),
            ]
        };
        assert_eq!(cast(casts(7, 9), casts(9, 7)), 1);
    }

    #[test]
    fn a_tick_of_another_spell_leaves_out_its_line_and_nothing_else() {
        let tick = |spell: &str| {
            let mut b = with(12, &[(4, 9072)]);
            b.extend(format!("a rat\x0012\0{spell}\0\0").bytes());
            entry("OP_FormattedMessage", &b)
        };
        let diffs = |c: Vec<Entry>, r: Vec<Entry>| {
            let a = Action::Cast(1);
            let side = |e: Vec<Entry>| EpRes {
                wins: vec![record(&a, 7, e)],
                ..EpRes::default()
            };
            let p = Pair {
                ep: ep(1, vec![a.clone()]),
                cpp: side(c),
                rust: side(r),
            };
            det_diffs(&p, &[], &[]).len()
        };
        let hit = |spell| action(9, 7, spell);
        assert_eq!(
            diffs(
                vec![tick("Leech"), hit(5)],
                vec![tick("Poison Bolt"), hit(5)]
            ),
            0
        );
        assert_eq!(diffs(vec![tick("Leech"), hit(5)], vec![hit(5)]), 0);
        assert_eq!(
            diffs(
                vec![tick("Leech"), hit(5)],
                vec![tick("Poison Bolt"), hit(6)]
            ),
            1
        );
    }

    #[test]
    fn the_windows_before_a_failed_action_are_compared() {
        let a = Action::Cast(1);
        let side = |spell, err: Option<&str>| {
            let mut w = win(&a, &[], &[]);
            w.entries = vec![action(9, 7, spell)];
            EpRes {
                wins: vec![w],
                err: err.map(String::from),
                ..EpRes::default()
            }
        };
        let p = Pair {
            ep: ep(1, vec![a.clone(), a.clone()]),
            cpp: side(5, None),
            rust: side(6, Some("action 1 (cast): no answer")),
        };
        assert!(!p.ok() && compared_windows(&p) == 1);
        assert_eq!(det_diffs(&p, &[], &[]).len(), 1);
    }

    #[test]
    fn a_reset_compares_again_after_one_stack_died() {
        let a = Action::Cast(1);
        let side = |toks: &[&str], reset: &Action| EpRes {
            wins: vec![
                win(&a, toks, &[]),
                win(&a, &[], &[]),
                win(reset, &[], &[]),
                win(&a, &[], &[]),
            ],
            ..EpRes::default()
        };
        let pair = |reset: Action| Pair {
            ep: ep(1, vec![a.clone(), a.clone(), reset.clone(), a.clone()]),
            cpp: side(&["respawn"], &reset),
            rust: side(&[], &reset),
        };
        assert_eq!(share(&[pair(Action::Reset)]), (4, 1));
        assert_eq!(share(&[pair(a.clone())]), (4, 0));
    }

    #[test]
    fn a_resurrection_both_got_is_compared() {
        let a = Action::Rez;
        let side = |toks: &[&str]| EpRes {
            wins: vec![win(&a, toks, &[])],
            ..EpRes::default()
        };
        let pair = |rust: &[&str]| Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: side(&["respawn"]),
            rust: side(rust),
        };
        assert_eq!(share(&[pair(&["respawn"])]), (1, 1));
        assert_eq!(share(&[pair(&[])]), (1, 0));
    }

    #[test]
    fn a_dot_that_never_ticks_is_found_in_one_episode() {
        let a = Action::Cast(1);
        let mut tick = with(12, &[(4, 9072)]);
        tick.extend(b"Flame Lick\0");
        let tick = entry("OP_FormattedMessage", &tick);
        let side = |ticks: usize, toks: &[&str]| {
            let mut first = win(&a, toks, &[]);
            first.entries = vec![tick.clone(); ticks.min(1)];
            let mut second = win(&a, &[], &[]);
            second.entries = vec![tick.clone(); ticks.saturating_sub(1)];
            EpRes {
                wins: vec![first, second],
                ..EpRes::default()
            }
        };
        let found = |rust: usize, toks: &[&str]| {
            let p = Pair {
                ep: ep(1, vec![a.clone(), a.clone()]),
                cpp: side(2, &[]),
                rust: side(rust, toks),
            };
            det_diffs(&p, &[], &[])
                .iter()
                .any(|d| d.sig == "dot Flame Lick never ticks")
        };
        assert!(found(0, &[]));
        // fewer ticks are timing
        assert!(!found(1, &[]));
        // a resisted cast, or a target only one stack killed, leaves nothing to tick
        assert!(!found(0, &["fmsg:425"]));
        assert!(!found(0, &["kill"]));
    }

    #[test]
    fn a_roll_does_not_hide_an_item_from_nowhere() {
        let a = Action::Melee(12);
        let found = |cpp: &[&str], rust: &[&str]| -> Vec<String> {
            let side = |toks: &[&str], rows: &[&str]| EpRes {
                wins: vec![win(&a, toks, &[])],
                rows: rows.iter().map(|r| r.to_string()).collect(),
                ..EpRes::default()
            };
            let mut ep = ep(1, vec![a.clone()]);
            ep.gear = vec![(22, 8005)];
            // (a kill and a resist: the dice took the two apart)
            let p = Pair {
                ep,
                cpp: side(&["kill", "fmsg:425"], cpp),
                rust: side(&["kill"], rust),
            };
            det_diffs(&p, &[], &[])
                .into_iter()
                .map(|d| d.sig)
                .filter(|s| s.ends_with("from nowhere"))
                .collect()
        };
        let started = ["inventory:22,8005,1"];
        // one piece of loot, whichever
        assert!(found(&started, &["inventory:22,8005,1", "inventory:23,9,1"]).is_empty());
        assert_eq!(
            found(&started, &["inventory:22,8005,20"]),
            ["rows item 8005 from nowhere"]
        );
        assert_eq!(
            found(
                &started,
                &[
                    "inventory:22,8005,1",
                    "inventory:23,9,1",
                    "inventory:24,9,1"
                ]
            ),
            ["rows item 9 from nowhere"]
        );
    }

    #[test]
    fn a_window_left_out_is_not_compared() {
        let a = Action::Cast(1);
        let side = |toks: &[&str]| EpRes {
            wins: vec![win(&a, toks, &[]), win(&a, &[], &[]), win(&a, &[], &[])],
            ..EpRes::default()
        };
        let pair = |rust: &[&str]| Pair {
            ep: ep(1, vec![a.clone(), a.clone(), a.clone()]),
            cpp: side(&["respawn"]),
            rust: side(rust),
        };
        assert_eq!(share(&[pair(&[])]), (3, 0));
        assert_eq!(share(&[pair(&["respawn"]), pair(&[])]), (6, 0));
    }

    #[test]
    fn a_mates_rows_are_compared_until_a_mate_dies() {
        let a = Action::Cast(1);
        let diffs = |cpp: &[&str], rust: &[&str]| -> Vec<String> {
            let side = |rows: &[&str]| EpRes {
                wins: vec![win(&a, &[], &[])],
                rows: rows.iter().map(|r| r.to_string()).collect(),
                ..EpRes::default()
            };
            let p = Pair {
                ep: ep(1, vec![a.clone()]),
                cpp: side(cpp),
                rust: side(rust),
            };
            det_diffs(&p, &[], &[]).into_iter().map(|d| d.sig).collect()
        };
        assert_eq!(
            diffs(&["mate0 inventory:23,5,1"], &[]),
            ["rows mate0 inventory"]
        );
        let dead = ["mate0 character_corpses:1"];
        assert_eq!(
            diffs(&["mate0 inventory:23,5,1"], &dead),
            Vec::<String>::new()
        );
        assert_eq!(
            diffs(&["mate1 inventory:23,5,1"], &dead),
            ["rows mate1 inventory"]
        );
    }

    #[test]
    fn a_dead_side_has_no_rows_to_compare_with() {
        let a = Action::Cast(1);
        let side = |died: bool, rows: &[&str]| EpRes {
            wins: vec![win(&a, &[], &[])],
            rows: rows.iter().map(|r| r.to_string()).collect(),
            died,
            ..EpRes::default()
        };
        let pair = |died: bool| Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: side(died, &[]),
            rust: side(false, &["character_spells:0,253"]),
        };
        assert!(det_diffs(&pair(true), &[], &[]).is_empty());
        assert_eq!(
            det_diffs(&pair(false), &[], &[])[0].sig,
            "rows character_spells"
        );
    }

    #[test]
    fn a_proc_on_one_stack_is_a_roll() {
        let a = Action::Melee(6);
        let side = |toks: &[&str], rows: &[&str]| EpRes {
            wins: vec![win(&a, toks, &[])],
            rows: rows.iter().map(|r| r.to_string()).collect(),
            ..EpRes::default()
        };
        let p = Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: side(&["spelldmg:1704"], &["character_buffs:0,1704,10"]),
            rust: side(&[], &[]),
        };
        assert!(!same_hits(&p) && det_diffs(&p, &[], &[]).is_empty());
    }

    #[test]
    fn a_tick_of_a_buff_in_the_profile_may_differ() {
        let p = "OP_PlayerProfile";
        // the second buff record's duration
        let at = 9909 + 14 + 80;
        let pair = |c: u32, r: u32| {
            found(
                &Action::Zone,
                vec![entry(p, &with(16000, &[(at, c)]))],
                vec![entry(p, &with(16000, &[(at, r)]))],
            )
        };
        assert_eq!(pair(291, 290), Vec::<String>::new());
        assert_eq!(pair(291, 200), [format!("det zone {p} @{at}")]);
    }

    #[test]
    fn our_death_is_seen_though_its_zone_in_gave_us_another_id() {
        // the character was 7 before the action and is 30 after it: the OP_Death names 7
        let death = entry("OP_Death", &with(32, &[(0, 7)]));
        let w = window(&Action::Cast(1), 7, &[30, 9], &[], vec![death]);
        assert!(w.tokens.contains("respawn"), "{:?}", w.tokens);
    }

    #[test]
    fn a_pets_name_is_blanked_and_a_merchants_is_kept() {
        let say = |args: &[&str]| {
            let mut b = with(12, &[(4, 554), (8, 10)]);
            for a in args {
                b.extend(a.bytes());
                b.push(0);
            }
            entry("OP_FormattedMessage", &b)
        };
        let one = |c: &[&str], r: &[&str]| found(&Action::PetCmd(2), vec![say(c)], vec![say(r)]);
        assert_eq!(
            one(&["Gabaner", "1196"], &["Vasekn", "1196"]),
            Vec::<String>::new()
        );
        let greet = |name, id| [name, id, "Me", "a Bread"];
        assert_eq!(
            one(&greet("Innkeep", "1145"), &greet("Innkeep", "1148")),
            Vec::<String>::new()
        );
        assert_eq!(
            one(&greet("Innkeep", "1145"), &greet("Banker", "1145")).len(),
            1
        );
    }

    #[test]
    fn how_often_a_buff_list_the_rest_state_and_a_stun_went_out_is_compared() {
        for op in ["OP_BuffCreate", "OP_RestState", "OP_Stun"] {
            let n = |k: usize| vec![entry(op, &[0; 8]); k];
            assert_eq!(
                found(&Action::Melee(5), n(2), n(1)),
                [format!("det melee {op} count")]
            );
        }
    }

    #[test]
    fn the_social_ops_of_a_cut_are_compared_whatever_the_dice_and_the_death() {
        for (how, toks) in [(12, "op:OP_Damage"), (11, "respawn")] {
            let a = Action::Cut(how);
            let side = |ops: &[&str], extra: &[&str]| {
                let mut w = win(&a, extra, &[]);
                w.entries = ops.iter().map(|op| entry(op, &[0; 4])).collect();
                EpRes {
                    wins: vec![w],
                    ..EpRes::default()
                }
            };
            let p = Pair {
                ep: ep(1, vec![a.clone()]),
                cpp: side(&["OP_ShopEndConfirm"], &["respawn"]),
                rust: side(&[], &[toks, "respawn"]),
            };
            let d = det_diffs(&p, &[], &[]);
            assert_eq!(d[0].sig, "cut OP_ShopEndConfirm count", "cut:{how}");
        }
    }

    #[test]
    fn a_death_the_episode_asked_for_is_no_roll_and_both_must_die() {
        let a = Action::Cut(21);
        let side = |toks: &[&str], rows: &[&str]| EpRes {
            wins: vec![win(&a, toks, &[])],
            rows: rows.iter().map(|r| r.to_string()).collect(),
            ..EpRes::default()
        };
        let sigs = |c: EpRes, r: EpRes| -> Vec<String> {
            let p = Pair {
                ep: ep(1, vec![a.clone()]),
                cpp: c,
                rust: r,
            };
            det_diffs(&p, &[], &[]).into_iter().map(|d| d.sig).collect()
        };
        // both died of it: an item twice over (still carried, and on the corpse) is found
        assert_eq!(
            sigs(
                side(&["respawn"], &["character_corpse_items:23,5,1"]),
                side(
                    &["respawn"],
                    &["character_corpse_items:23,5,1", "inventory:23,5,1"]
                )
            ),
            ["rows inventory"]
        );
        // one did not die
        assert_eq!(sigs(side(&["respawn"], &[]), side(&[], &[])), ["cut death"]);
        // neither did: the cut never happened
        assert_eq!(sigs(side(&[], &[]), side(&[], &[])), ["cut death"]);
        // an OP_Death that never brought the player home
        assert_eq!(
            sigs(side(&["respawn"], &[]), side(&["respawn", "stranded"], &[])),
            ["cut stranded"]
        );
    }

    #[test]
    fn our_own_death_is_not_a_kill() {
        let death = |who: u32| entry("OP_Death", &with(32, &[(0, who)]));
        let dice = |who| window_dice(&record(&Action::Cut(11), 7, vec![death(who)]));
        assert!(!dice(7).contains("a kill"), "{:?}", dice(7));
        assert!(dice(9).contains("a kill"));
    }

    #[test]
    fn a_hit_on_one_stack_only_leaves_out_the_buffs_and_nothing_else() {
        let a = Action::Melee(5);
        let side = |toks: &[&str], rows: &[&str]| EpRes {
            wins: vec![win(&a, toks, &[])],
            rows: rows.iter().map(|r| r.to_string()).collect(),
            ..EpRes::default()
        };
        let p = Pair {
            ep: ep(1, vec![a.clone()]),
            cpp: side(&["spelldmg:1704"], &["character_pet_buffs:0,1704,10"]),
            rust: side(&[], &["character_memmed_spells:0,93"]),
        };
        let sigs: Vec<String> = det_diffs(&p, &[], &[]).into_iter().map(|d| d.sig).collect();
        assert_eq!(sigs, ["rows character_memmed_spells"]);
    }

    #[test]
    fn our_old_id_after_a_zone_in_is_not_our_new_one() {
        let mut ids = own_ids(7, 30);
        ids.push((1, 9));
        let at = |id: u32| vec![entry("OP_Action", &with(8, &[(0, id)]))];
        let (mut new, mut old) = (at(30), at(7));
        unify(&mut new, &mut old, &ids, &ids);
        assert_ne!(new[0].body, old[0].body);
        assert_eq!(own_ids(7, 7), [(0, 7)]);
    }

    #[test]
    fn only_a_pets_one_word_name_is_blanked() {
        let say = |who: &str| {
            let mut b = with(12, &[(4, 5501), (8, 10)]);
            b.extend(who.bytes());
            b.push(0);
            entry("OP_FormattedMessage", &b)
        };
        let one = |c, r| found(&Action::PetCmd(2), vec![say(c)], vec![say(r)]);
        assert_eq!(one("Gabaner", "Vasekn"), Vec::<String>::new());
        assert_eq!(one("Guard Bob", "Guard Tom").len(), 1);
    }

    #[test]
    fn known_differences() {
        assert!(glob("det cast OP_X @*", "det cast OP_X @12"));
        assert!(glob("*window has msg:3", "stat cast window has msg:3"));
        assert!(glob("stat * window has *", "stat cast window has msg:3"));
        assert!(!glob("det cast OP_X @1", "det cast OP_X @12"));
        assert!(!glob("a*b", "ab_"));
        assert!(parse_known("# c\n\nx\ty\n").is_ok());
        assert!(parse_known("x\n").is_err() && parse_known("x\t \n").is_err());
        let cl = |sig: &str| Cluster {
            sig: sig.into(),
            deterministic: true,
            count: 1,
            seed: 1,
            cpp: String::new(),
            rust: String::new(),
            detail: vec![],
        };
        let known = vec![("det sit *".to_string(), "why".to_string())];
        let (new, old) = split_known(vec![cl("det sit OP_A @1"), cl("det cast OP_A @1")], &known);
        assert_eq!((new.len(), old.len()), (1, 1));
        assert_eq!(old[0].1, "why");
    }

    #[test]
    fn a_task_time_is_excused_by_seconds_only() {
        let task = |secs: u32| {
            let mut b = vec![0; 17];
            b.extend_from_slice(b"Title\0");
            b.extend_from_slice(&[0; 8]);
            b.extend_from_slice(&secs.to_le_bytes());
            entry("OP_TaskDescription", &b)
        };
        let differs = |rust: u32| {
            let (a, mut b) = ([task(91)], [task(rust)]);
            settle(&a, &mut b, &[], &[]);
            a[0].body != b[0].body
        };
        // a second later is the wall clock; a start time sent instead of the time run is a fault
        assert!(!differs(92));
        assert!(differs(1_700_000_000));
    }
}
