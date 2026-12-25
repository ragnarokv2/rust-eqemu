//! GM commands, the status gates and player chat, C++ against Rust (`DIFF_GM.md`).
//!
//! Built on the scenario runner of `diff_social` (`play`): two bots on each stack, a script of steps, after every step
//! the packets each bot received are cut and compared per opcode after the masks. What is new here is that a script is
//! a *table*: one `L` line per thing typed (`cmds.rs`: the `#` commands, `chat.rs`: what a player types), so adding a
//! command is adding a line. `run_lines` plays a table and `agree` judges the two runs: one `GMRESULT` line per step
//! (SAME / DIFF with what each stack said), a `GMSUM` line, and a failure when a DIFF step is not in the scenario's
//! `known` list. Opt-in with `EQBOT_GM=1` (the other `diff_*` areas do the same).

use super::diff_social::{Ctx, Fut, NOISE, Scenario, StackRun, play, social_masks};
use super::*;

mod chat;
mod cmds;

/// The scenarios of this area are the `diff_social` runner's kinds `sgm*` (its table prefix and scratch database follow
/// the tag).
pub fn owns(kind: &str) -> bool {
    kind.starts_with("sgm")
}

/// What the commands of `cmds.rs` write to content tables on the C++ run (spawn, NPC and door edits).
const RESTORE: &[&str] = &[
    "spawn2",
    "spawngroup",
    "spawnentry",
    "npc_types",
    "grid",
    "grid_entries",
    "doors",
    "object",
    "zone",
    "spawn2_disabled",
    "respawn_times",
    "loottable",
    "lootdrop",
    "loottable_entries",
    "lootdrop_entries",
];

/// Who or what is targeted before a line is typed.
#[derive(Clone, Copy)]
pub enum T {
    /// the target stays as it is
    Keep,
    /// nothing
    None,
    /// the NPC of this name (a prefix of the spawn's name)
    Npc(&'static str),
    /// the other player (bot 1; bot 0 when bot 1 types)
    Other,
}

/// One thing a bot types: who, what is targeted first, and the text. A text that starts with `#` is a command,
/// one that starts with `/` is a client action (`chat.rs::act`), anything else is /say.
#[derive(Clone, Copy)]
pub struct L {
    pub who: usize,
    pub t: T,
    pub text: &'static str,
}

/// bot 0 types `text`
pub const fn g(text: &'static str) -> L {
    L {
        who: 0,
        t: T::Keep,
        text,
    }
}

/// bot 0 targets `t`, then types `text`
pub const fn on(t: T, text: &'static str) -> L {
    L { who: 0, t, text }
}

/// bot `who` types `text`
pub const fn by(who: usize, text: &'static str) -> L {
    L {
        who,
        t: T::Keep,
        text,
    }
}

/// bot `who` targets `t`, then types `text`
pub const fn by_on(who: usize, t: T, text: &'static str) -> L {
    L { who, t, text }
}

/// The step label of line `i`: its text, numbered when the same text came before.
fn label(lines: &[L], i: usize) -> String {
    let l = &lines[i];
    let n = lines[..i]
        .iter()
        .filter(|o| o.text == l.text && o.who == l.who)
        .count();
    let who = if l.who == 0 { "" } else { "b1: " };
    if n == 0 {
        format!("{who}{}", l.text)
    } else {
        format!("{who}{} #{}", l.text, n + 1)
    }
}

/// Play a table of lines: each is one step.
pub async fn run_lines(c: &mut Ctx, lines: &[L]) {
    // EQBOT_GM_ONLY="a;b": play only the lines whose text contains one of these (a quick look at one command)
    let only = std::env::var("EQBOT_GM_ONLY").unwrap_or_default();
    for i in 0..lines.len() {
        let l = lines[i];
        if !only.is_empty() && !only.split(';').any(|o| l.text.contains(o)) {
            continue;
        }
        let who = l.who.min(c.bots.len() - 1);
        let other = if who == 0 { 1 } else { 0 };
        match l.t {
            T::Keep => {}
            T::None => c.bots[who].target_id(0),
            T::Npc(n) => match c.npc_id(who, n) {
                Some(id) => c.bots[who].target_id(id),
                None => eprintln!("diff_gm {}: no NPC {n}", c.stack),
            },
            T::Other => {
                let id = c.id(other);
                c.bots[who].target_id(id);
            }
        }
        if !matches!(l.t, T::Keep) {
            eq_bot::time::sleep(Duration::from_millis(350)).await;
        }
        let text = l.text.replace("{b1}", &c.names[other]);
        if let Some(rest) = text.strip_prefix('/') {
            chat::act(c, who, rest).await;
        } else {
            c.bots[who].say(&text);
        }
        let lab = label(lines, i);
        c.step(&lab).await;
        // a command that kills the C++ zone (upstream has a few) says so to the GMs ("[Crash] print_trace ..."): the script
        // ends there, what follows has nothing to compare
        let crashed = (0..c.bots.len()).any(|b| {
            c.last_body(b, "OP_SpecialMesg")
                .is_some_and(|m| m.windows(7).any(|w| w == b"[Crash]"))
        });
        if c.stack == "C++" && crashed {
            eprintln!("GMCRASH the C++ zone died at [{lab}]");
            c.note("the C++ zone died at", lab);
            break;
        }
    }
}

/// What a step's packets say in one line: the opcode and the printable text it carries.
fn show(v: &[diff::Entry]) -> String {
    v.iter()
        .map(|e| {
            let t: String = e
                .body
                .iter()
                .map(|&c| {
                    if (32..127).contains(&c) {
                        c as char
                    } else {
                        '|'
                    }
                })
                .collect();
            let t = t
                .split('|')
                .filter(|p| p.len() > 2)
                .collect::<Vec<_>>()
                .join("|");
            format!("{}({}b {t})", e.op.trim_start_matches("OP_"), e.body.len())
        })
        .collect::<Vec<_>>()
        .join(" ; ")
}

/// The ops that differ between two lists of packets, one line each (empty: they agree).
fn compare(a: &[diff::Entry], b: &[diff::Entry], masks: &[diff::Mask]) -> Vec<String> {
    let short = |v: &[diff::Entry]| v.iter().map(one_digit_pid).collect::<Vec<_>>();
    let rep = diff::compare(&short(a), &short(b), masks, &[]);
    let mut out = vec![];
    for (k, d) in &rep.ops {
        let k = k.rsplit(' ').next().unwrap_or(k);
        if d.count_a != d.count_b {
            out.push(format!("{k}: C++ {} Rust {}", d.count_a, d.count_b));
        }
        for (n, off, la, lb, ha, hb) in d.unexplained.iter().take(2) {
            out.push(format!(
                "{k} #{n} at {off:?} len {la}/{lb} C++ {ha} Rust {hb}"
            ));
        }
    }
    out
}

/// Masks of this area (the harness's and diff_social's, plus what a command's reply holds that is a roll or a clock).
fn masks() -> Vec<diff::Mask> {
    let mut m = social_masks();
    m.extend(chat::masks());
    for op in ["OP_SpecialMesg", "OP_OnLevelMessage"] {
        m.push(diff::Mask {
            op,
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(blank_pid),
            why: "\"PID (n)\" in a zone's description (#show zone_data, #set bind_point...) is the zone process's id",
        });
        m.push(diff::Mask {
            op,
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(blank_saylink_ids),
            why: "a saylink's id is the row `saylink` gave its phrase, in the order the phrases were first asked for (the C++ zone asks for some at zone-in)",
        });
    }
    m
}

/// A saylink in RoF2 form is 0x12, "0FFFFF", the id as hex digits (8 of them, here `000000nn`), zeros and the text: the id
/// is blanked.
fn blank_saylink_ids(b: &mut [u8]) {
    let mut i = 0;
    while i + 15 <= b.len() {
        if b[i] == 0x12 && &b[i + 1..i + 7] == b"0FFFFF" {
            b[i + 7..i + 15].fill(b'0');
            i += 15;
        } else {
            i += 1;
        }
    }
}

/// The digits of every "PID (n)" are the process id of the zone.
fn blank_pid(b: &mut [u8]) {
    let needle = b"PID (";
    let mut from = 0;
    while let Some(at) = b[from..].windows(needle.len()).position(|w| w == needle) {
        let start = from + at + needle.len();
        for x in b[start..].iter_mut().take_while(|x| x.is_ascii_digit()) {
            *x = b'0';
        }
        from = start;
    }
}

/// "PID (n)" with n cut to one 0. A process id may have 4 digits in one zone and 5 in the other, and a mask cannot
/// explain a length difference. OP_SpecialMesg only: its text ends the packet, so nothing after it is a fixed offset.
fn one_digit_pid(e: &diff::Entry) -> diff::Entry {
    let mut e = e.clone();
    if e.op == "OP_SpecialMesg" {
        blank_pid(&mut e.body);
        let mut i = 0;
        while i < e.body.len() {
            if e.body[i..].starts_with(b"PID (0") {
                while e.body.get(i + 6) == Some(&b'0') {
                    e.body.remove(i + 6);
                }
            }
            i += 1;
        }
    }
    e
}

/// Run a scenario on both stacks and judge it. `known`: (step label, why) of the DIFF steps that are understood and
/// left (an intended guard, or an open item of `DIFF_GM.md`).
pub fn agree(sc: Scenario, known: &[(&str, &str)]) {
    if std::env::var("EQBOT_GM").is_err() {
        eprintln!("EQBOT_GM not set: skipping {}", sc.tag);
        return;
    }
    let tag = sc.tag;
    let Some((cpp, rust)) = play(sc) else { return };
    // EQBOT_SOCIAL_ONLY=rust|cpp: one stack ran, show what it said (a quick look while working on one command)
    if std::env::var("EQBOT_SOCIAL_ONLY").is_ok() {
        for (label, bots) in cpp.steps.iter().chain(&rust.steps) {
            let t: Vec<String> = bots
                .iter()
                .map(|b| {
                    let v: Vec<diff::Entry> = b
                        .iter()
                        .filter(|e| !e.sent && e.link == "zone" && !NOISE.contains(&e.op.as_str()))
                        .cloned()
                        .collect();
                    show(&v)
                })
                .collect();
            eprintln!("GMONLY {tag} [{label}] {}", t.join(" || "));
        }
        return;
    }
    judge(tag, known, &cpp, &rust);
}

fn judge(tag: &str, known: &[(&str, &str)], cpp: &StackRun, rust: &StackRun) {
    let masks = masks();
    let (mut same, mut diffs, mut links, mut failed) = (0, 0, 0, vec![]);
    for (i, (label, bots_c)) in cpp.steps.iter().enumerate() {
        let Some((_, bots_r)) = rust.steps.get(i) else {
            failed.push(format!("{label}: the Rust run has no such step"));
            continue;
        };
        if label.starts_with('~') {
            continue;
        }
        let keep = |e: &&diff::Entry| {
            !e.sent
                && e.link == "zone"
                && !NOISE.contains(&e.op.as_str())
                && !noise(label, &e.op)
                && !gm_log_line(e)
        };
        let mut d = vec![];
        let (mut sc_, mut sr) = (vec![], vec![]);
        for (j, (a, b)) in bots_c.iter().zip(bots_r).enumerate() {
            let a: Vec<diff::Entry> = a.iter().filter(keep).cloned().collect();
            let b: Vec<diff::Entry> = b.iter().filter(keep).cloned().collect();
            d.extend(
                compare(&a, &b, &masks)
                    .into_iter()
                    .map(|x| format!("bot {j}: {x}")),
            );
            sc_.push(show(&a));
            sr.push(show(&b));
        }
        let ok = d.is_empty();
        eprintln!(
            "GMRESULT {tag} [{label}] {} C++ {} | Rust {} | {}",
            if ok { "SAME" } else { "DIFF" },
            sc_.join(" || "),
            sr.join(" || "),
            d.join(" | ")
        );
        if ok {
            same += 1;
            if known.iter().any(|(k, _)| k == label) {
                eprintln!("GMNOTE {tag} [{label}] is in the known list and agrees: take it off");
            }
        } else if linked(bots_c) {
            // the C++ reply carries a saylink or an item link, which the GM replies of the Rust zone write as plain text
            // (`gmcmd.rs`, "Not ported: saylinks in messages"; `#help` is ported): listed, not failed
            diffs += 1;
            links += 1;
        } else {
            diffs += 1;
            if !known.iter().any(|(k, _)| k == label) {
                failed.push(format!("{label}: {}", d.join(" | ")));
            }
        }
    }
    eprintln!(
        "GMSUM {tag}: {same} SAME, {diffs} DIFF ({links} of them saylinks, the rest known: {})",
        diffs - links
    );
    for (k, v) in &cpp.notes {
        if rust.notes.iter().all(|(rk, rv)| rk != k || rv != v) {
            failed.push(format!(
                "note {k}: C++ {v:?}, Rust {:?}",
                rust.notes.iter().find(|(rk, _)| rk == k)
            ));
        }
    }
    let mut volatile = VOLATILE_COLS.to_vec();
    // what a fight, a heal and the regeneration clocks do to the character
    volatile.extend([
        "cur_hp",
        "mana",
        "endurance",
        "hunger_level",
        "thirst_level",
        // the seconds the rest timer had left when the character was saved
        "RestTimer",
    ]);
    let all = diff::compare_rows(&cpp.rows, &rust.rows, &volatile);
    let (open, rows): (Vec<String>, Vec<String>) = all
        .into_iter()
        .partition(|r| cmds::DB_KNOWN.iter().any(|(p, _)| r.contains(p)));
    for r in &open {
        eprintln!("GMDBKNOWN {tag}: {r}");
    }
    for r in &rows {
        eprintln!("GMDBDIFF {tag}: {r}");
    }
    assert!(
        cpp.err.is_none() && rust.err.is_none(),
        "diff_gm {tag}: a scenario failed: C++ {:?}, Rust {:?}",
        cpp.err,
        rust.err
    );
    assert!(
        failed.is_empty(),
        "diff_gm {tag}: steps that differ:\n{}",
        failed.join("\n")
    );
    assert!(
        rows.is_empty(),
        "diff_gm {tag}: database differences: {rows:?}"
    );
}

/// Whether a reply of the C++ zone has a saylink or an item link in it (RoF2 form: a 0x12 and `0` + `FFFFF`/an item id).
fn linked(bots: &[Vec<diff::Entry>]) -> bool {
    bots.iter().flatten().any(|e| {
        !e.sent
            && matches!(e.op.as_str(), "OP_SpecialMesg" | "OP_OnLevelMessage")
            && e.body.windows(7).any(|w| w[0] == 0x12 && w[1] == b'0')
    })
}

/// A line of the log system's GM say (`[CombatRecord] [Stop] [Summary] ...` when an NPC dies): it is no answer to a command,
/// it follows the zone's log settings and arrives when the log queue is read, in the step of the command or after it.
fn gm_log_line(e: &diff::Entry) -> bool {
    matches!(e.op.as_str(), "OP_SpecialMesg") && e.body.windows(14).any(|w| w == b"[CombatRecord]")
}

/// Packets that follow from the clock or from the zone's own life and are no answer to a line.
fn noise(_label: &str, op: &str) -> bool {
    matches!(
        op,
        "OP_MobManaUpdate" | "OP_MobEnduranceUpdate" | "OP_MobHealth" | "OP_SendFindableNPCs"
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// The scenarios
// ---------------------------------------------------------------------------------------------------------------------

/// The NPCs the lines use: a dummy to hit and move, ten of every con colour (a level 30 character), and a few of the
/// factions the character has standing with (`chat::seed_faction`).
fn npcs() -> Vec<diff_social::NpcRow> {
    let mut v = vec![diff_social::NpcRow::new(
        99_995_001,
        "Gmdummy",
        (12.0, 0.0),
        // melee disabled: the dummy never fights back, so what the lines are about is the only traffic
        "special_abilities = '39,1'",
    )];
    for (i, (name, lvl)) in chat::CON_NPCS.iter().enumerate() {
        v.push(diff_social::NpcRow::new(
            99_995_010 + i as u32,
            name,
            (14.0, 3.0 + 3.0 * i as f32),
            &format!("level = {lvl}, maxlevel = {lvl}, special_abilities = '39,1'"),
        ));
    }
    for (i, (name, fac)) in chat::FACTION_NPCS.iter().enumerate() {
        v.push(diff_social::NpcRow::new(
            99_995_040 + i as u32,
            name,
            (18.0, 3.0 + 3.0 * i as f32),
            &format!(
                "level = 30, maxlevel = 30, aggroradius = 1, special_abilities = '39,1', npc_faction_id = (SELECT MIN(id) FROM npc_faction WHERE primaryfaction = {fac})"
            ),
        ));
    }
    v
}

fn scenario(
    tag: &'static str,
    status: u32,
    script: for<'a> fn(&'a mut Ctx) -> Fut<'a>,
    settle_ms: u64,
) -> Scenario {
    let mut sc = Scenario::new(tag, 2, script);
    sc.status = status;
    sc.level = 30;
    sc.npcs = npcs();
    sc.per_bot = chat::seed_faction;
    sc.settle_ms = settle_ms;
    sc.restore = RESTORE;
    sc
}

fn script_cmds(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        run_lines(c, cmds::SWEEP).await;
        Ok(())
    })
}

fn script_players(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        run_lines(c, cmds::SWEEP_PLAYERS).await;
        Ok(())
    })
}

fn script_npc(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        run_lines(c, cmds::SWEEP_NPC).await;
        Ok(())
    })
}

fn script_zone(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        run_lines(c, cmds::SWEEP_ZONE).await;
        Ok(())
    })
}

fn script_chat(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        run_lines(c, chat::PLAYER).await;
        Ok(())
    })
}

fn script_gate(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        run_lines(c, cmds::GATE).await;
        Ok(())
    })
}

#[test]
fn diff_gm_commands_of_a_gm() {
    agree(scenario("gmc", 250, script_cmds, 1300), cmds::KNOWN);
}

#[test]
fn diff_gm_commands_of_a_gm_on_players_and_items() {
    agree(scenario("gmo", 250, script_players, 1300), cmds::KNOWN);
}

#[test]
fn diff_gm_commands_of_a_gm_on_an_npc() {
    agree(scenario("gmn", 250, script_npc, 1300), cmds::KNOWN);
}

#[test]
fn diff_gm_commands_of_a_gm_on_spawns_the_zone_and_accounts() {
    agree(scenario("gmz", 250, script_zone, 1300), cmds::KNOWN);
}

#[test]
fn diff_gm_commands_of_a_player() {
    agree(scenario("gmp", 0, script_gate, 800), cmds::KNOWN_PLAYER);
}

#[test]
fn diff_gm_commands_of_a_guide() {
    // status 50: the Guide commands work, the ones above are refused
    agree(scenario("gmg", 50, script_gate, 800), cmds::KNOWN_GUIDE);
}

#[test]
fn diff_gm_commands_of_a_gm_admin() {
    // status 100 (GMAdmin): the boundary of a gate at 100 and 150
    agree(scenario("gma", 100, script_gate, 800), cmds::KNOWN_ADMIN);
}

#[test]
fn diff_gm_player_chat_and_targeting() {
    agree(scenario("gmt", 0, script_chat, 1300), chat::KNOWN);
}

#[test]
fn zones_whose_process_ids_differ_in_length_agree() {
    let msg = |text: &str| diff::Entry {
        sent: false,
        link: "zone",
        op: "OP_SpecialMesg".into(),
        body: text.as_bytes().to_vec(),
    };
    let (a, b) = (
        msg("Zone: PID (10159) Qeynos (45)"),
        msg("Zone: PID (9958) Qeynos (45)"),
    );
    assert!(compare(std::slice::from_ref(&a), &[b], &masks()).is_empty());
    assert!(!compare(&[a], &[msg("Zone: PID (9958) Qeynos (46)")], &masks()).is_empty());
}
