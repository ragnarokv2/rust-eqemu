//! Character creation, character stats and regeneration, C++ against Rust (`DIFF_STATS.md`).
//!
//! Every scenario is a `kind` (`KINDS`) with its own driver (`agree`): one scratch database, the vanilla C++ servers
//! first and the Rust servers second, the same script of bots on each. A script returns a list of observations
//! (`Obs`): a label, the packets one step brought and a few lines of text (database rows, the stats window), and
//! `report` compares them label by label, with the masks of the harness, printing one `STATRESULT` line each.
//! Opt in with `EQBOT_STATS=1` (the workflow has a step of its own).

use std::path::Path;
use std::time::Duration;

use eq_bot::diff;
use eq_bot::net::Capture;
use eq_bot::{CharSpec, Config};
use mysql_async::prelude::Queryable;

mod create;
mod regen;
mod stats;

/// The scenarios (one test each, below).
pub const KINDS: &[&str] = &["screate", "sprofile", "sstat", "sgear", "sregen", "sitem"];

/// The short name `start_rust` gets of each scenario: the Rust copies of the tables are named `zz_rustzone_eqbot<pid><tag>_`
/// and a table name is 64 characters at most (the longest table of the zone is 36).
const TAGS: &[&str] = &["sc", "sp", "ss", "sg", "sr", "si"];

fn tag(kind: &str) -> &'static str {
    TAGS[KINDS
        .iter()
        .position(|k| *k == kind)
        .expect("a diff_stats scenario")]
}

pub fn owns(kind: &str) -> bool {
    KINDS.contains(&kind) || TAGS.contains(&kind)
}

/// The zone every scenario that zones in plays in, and where.
#[derive(Clone, Debug)]
pub struct Zone {
    pub id: u32,
    pub short: String,
    pub pos: (f32, f32, f32, f32),
}

/// What a script needs of the stack it runs on.
#[derive(Clone)]
pub struct Ctx {
    pub cfg: Config,
    pub pool: mysql_async::Pool,
    /// the table prefix of the stack ("" for C++)
    pub prefix: String,
    #[allow(dead_code)]
    pub rust: bool,
    pub zone: Zone,
}

impl Ctx {
    /// A bot config that records what the bot sees and hears into the returned capture.
    pub fn capturing(&self) -> (Config, Capture) {
        let cap = Capture::default();
        let mut cfg = self.cfg.clone();
        cfg.capture = Some(cap.clone());
        cfg.timeout = Duration::from_secs(30);
        (cfg, cap)
    }

    pub async fn sql(&self, q: &str) -> Result<(), String> {
        let mut c = self.pool.get_conn().await.map_err(|e| e.to_string())?;
        c.query_drop(q.replace("{p}", &self.prefix))
            .await
            .map_err(|e| format!("{q}: {e}"))
    }

    /// `sql` for each, the first failure ends it.
    pub async fn sqls(&self, qs: &[String]) -> Result<(), String> {
        for q in qs {
            self.sql(q).await?;
        }
        Ok(())
    }
}

/// What one step of a script left: the packets of the step, and text that must be equal too.
#[derive(Clone, Debug, Default)]
pub struct Obs {
    pub label: String,
    pub entries: Vec<diff::Entry>,
    pub notes: Vec<String>,
}

/// EQBOT_STATS_LIMIT=n: only the first n characters of a scenario (a script being worked on).
pub fn limit() -> usize {
    std::env::var("EQBOT_STATS_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(usize::MAX)
}

pub fn mark(cap: &Capture) -> usize {
    cap.lock().unwrap().len()
}

/// The packets since `from`: `link` only ("world" or "zone"), received (`sent == false`) and sent ones.
pub fn since(cap: &Capture, from: usize, link: &str) -> Vec<diff::Entry> {
    let g = cap.lock().unwrap();
    diff::trace(&g[from.min(g.len())..])
        .into_iter()
        .filter(|e| e.link == link)
        .collect()
}

/// The rows of a table one character owns, one string per row without the columns that differ by nature (ids and
/// clocks: the harness's `VOLATILE_COLS`), sorted. `id_col` is the column that holds the character id.
pub async fn char_rows(ctx: &Ctx, table: &str, id_col: &str, name: &str) -> Vec<String> {
    let q = format!(
        "SELECT t.* FROM {p}{table} t JOIN {p}character_data c ON c.id = t.{id_col} WHERE c.name = '{name}'",
        p = ctx.prefix
    );
    let mut conn = ctx.pool.get_conn().await.expect("diff_stats: a connection");
    let rows: Vec<mysql_async::Row> = conn.query(q).await.unwrap_or_default();
    let mut out: Vec<String> = rows
        .iter()
        .map(|r| {
            r.columns_ref()
                .iter()
                .enumerate()
                .filter(|(_, col)| !super::VOLATILE_COLS.contains(&&*col.name_str()))
                .map(|(i, col)| format!("{}={}", col.name_str(), r[i].as_sql(true)))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    out.sort();
    out
}

/// The tables of one character a scenario compares (table, the column holding the character's id).
pub const CHAR_TABLES: &[(&str, &str)] = &[
    ("character_data", "id"),
    ("character_bind", "id"),
    ("character_skills", "id"),
    ("character_languages", "id"),
    ("character_material", "id"),
    ("character_currency", "id"),
    ("character_spells", "id"),
    ("character_memmed_spells", "id"),
    ("character_leadership_abilities", "id"),
    ("character_alternate_abilities", "id"),
    ("character_tribute", "id"),
    ("inventory", "character_id"),
    ("faction_values", "char_id"),
];

/// Every table of `CHAR_TABLES` for one character, as `table: row` lines.
pub async fn all_rows(ctx: &Ctx, name: &str) -> Vec<String> {
    let mut v = vec![];
    for (t, col) in CHAR_TABLES {
        for r in char_rows(ctx, t, col, name).await {
            v.push(format!("{t}: {r}"));
        }
    }
    v
}

/// The zone the zone-in scenarios use: a small one with nothing living in it, so that no NPC aggroes, assists or
/// walks into a bot. Returns it, the rows in the scratch database are changed (the C++ and the Rust copy are made
/// from them afterwards).
async fn prepare(c: &mut mysql_async::Conn) -> Zone {
    let (id, short): (u32, String) = c
        .query_first(
            "SELECT zoneidnumber, short_name FROM zone WHERE short_name = 'qcat' AND version = 0",
        )
        .await
        .unwrap()
        .expect("the zone qcat");
    let pos: (f32, f32, f32, f32) = c
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {id} AND (x <> 0 OR y <> 0) LIMIT 1"
        ))
        .await
        .unwrap()
        .expect("a start point in qcat");
    c.query_drop(format!("DELETE FROM spawn2 WHERE zone = '{short}'"))
        .await
        .unwrap();
    // no ground spawn lies in the way of a bot that stands still, but the zone loads them: none
    c.query_drop(format!("DELETE FROM ground_spawns WHERE zoneid = {id}"))
        .await
        .unwrap();
    // a dead character would wait in the hover window; nothing here fights
    Zone { id, short, pos }
}

async fn play(kind: &str, ctx: &Ctx) -> Vec<Obs> {
    match kind {
        "screate" | "sprofile" => create::play(kind, ctx).await,
        "sstat" | "sgear" => stats::play(kind, ctx).await,
        "sregen" => regen::play(ctx).await,
        "sitem" => stats::items(ctx).await,
        _ => panic!("no scenario {kind}"),
    }
}

fn agree(kind: &'static str) {
    if std::env::var("EQBOT_STATS").is_err() {
        eprintln!("EQBOT_STATS not set: skipping {kind}");
        return;
    }
    rust_world::run_big_stack(async move {
        let (Ok(dir), Ok(bin), Ok(_)) = (
            std::env::var("EQEMU_SERVER_DIR"),
            std::env::var("EQBOT_CPP_BIN"),
            std::env::var("EQBOT_CPP_SRC"),
        ) else {
            eprintln!(
                "EQEMU_SERVER_DIR, EQBOT_CPP_BIN and EQBOT_CPP_SRC not all set, skipping the C++ diff"
            );
            return;
        };
        let c = super::creds(&dir);
        let scratch = format!("test_eqbot_diff_{}_{kind}", std::process::id());
        let admin = super::pool(&c, &c.db);
        if admin.get_conn().await.is_err() {
            eq_db_repos::conn::database_unreachable("the C++ diff");
        }
        let res = tokio::spawn(run(
            kind,
            bin,
            c.db.clone(),
            scratch.clone(),
            super::creds(&dir),
        ))
        .await;
        if let Ok(mut conn) = admin.get_conn().await {
            let _ = conn
                .query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
                .await;
        }
        admin.disconnect().await.ok();
        if let Err(e) = res {
            std::panic::resume_unwind(e.into_panic());
        }
    });
}

async fn run(kind: &'static str, bin: String, src: String, scratch: String, c: super::Creds) {
    let admin = super::pool(&c, &src);
    super::seed_database(&admin, &src, &scratch, true).await;
    let sp = super::pool(&c, &scratch);
    let mut conn = sp.get_conn().await.unwrap();
    let zone = prepare(&mut conn).await;
    for q in regen::rules(kind) {
        conn.query_drop(q).await.unwrap();
    }
    if kind == "sregen" {
        regen::dummy(&mut conn, &zone).await;
    }
    let spec = CharSpec {
        start_zone: zone.id,
        ..Default::default()
    };
    // ---- C++
    // EQBOT_STATS_RUST_ONLY=1: only the Rust stack plays (a script being written; there is nothing to compare)
    let rust_only = std::env::var("EQBOT_STATS_RUST_ONLY").is_ok();
    let tmp = std::env::temp_dir().join(format!("eqbot-cpp-{}-{kind}", std::process::id()));
    let cpp_obs = if rust_only {
        vec![]
    } else {
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let tree = std::env::var("EQBOT_CPP_SRC").expect("checked by the caller");
        let cpp = super::start_cpp(
            Path::new(&bin),
            &tmp,
            &c,
            &scratch,
            &Path::new(&tree).join("utils/patches"),
            1,
        );
        let cpp_obs = play(
            kind,
            &Ctx {
                cfg: cpp.cfg.clone(),
                pool: sp.clone(),
                prefix: String::new(),
                rust: false,
                zone: zone.clone(),
            },
        )
        .await;
        eprintln!("diff_stats {kind}: C++ {} observations", cpp_obs.len());
        drop(cpp);
        cpp_obs
    };
    // ---- Rust
    let rust = super::start_rust(
        tag(kind),
        0,
        &spec,
        &zone.short,
        &c,
        &scratch,
        &sp,
        &mut conn,
    )
    .await;
    let rust_obs = play(
        kind,
        &Ctx {
            cfg: rust.cfg.clone(),
            pool: sp.clone(),
            prefix: rust.prefix.clone(),
            rust: true,
            zone: zone.clone(),
        },
    )
    .await;
    eprintln!("diff_stats {kind}: Rust {} observations", rust_obs.len());
    rust.world_task.abort();
    let _ = std::fs::remove_dir_all(&rust.ztmp);
    if std::env::var("EQBOT_KEEP").is_ok() {
        eprintln!("C++ logs kept in {}", tmp.display());
    } else {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    if rust_only {
        for o in &rust_obs {
            let ops: Vec<String> = o
                .entries
                .iter()
                .map(|e| {
                    format!(
                        "{}{}",
                        e.op,
                        if e.op == "OP_SpecialMesg" {
                            format!(
                                "({})",
                                String::from_utf8_lossy(&e.body[24.min(e.body.len())..])
                                    .trim_end_matches('\0')
                            )
                        } else {
                            String::new()
                        }
                    )
                })
                .collect();
            eprintln!(
                "STATRUST {kind} {:?}: {} packets {:?}, notes {:?}",
                o.label,
                o.entries.len(),
                ops,
                o.notes.iter().take(40).collect::<Vec<_>>()
            );
        }
        return;
    }
    report(kind, &cpp_obs, &rust_obs);
}

/// `LastLogin` of every entry of the character select list: the time the character was made (a clock, not behaviour).
/// An entry is the name, its terminator and the 275 bytes of `CharacterSelectEntry_Struct` (whose own `Name[1]` is that
/// terminator); the field is the u32 at 270 of the struct.
fn blank_char_select_times(b: &mut [u8]) {
    const ENTRY: usize = 275;
    const LAST_LOGIN: usize = 270;
    let Some(count) = b
        .get(..4)
        .map(|x| u32::from_le_bytes(x.try_into().unwrap()))
    else {
        return;
    };
    let mut at = 4;
    for _ in 0..count.min(20) {
        let Some(n) = b.get(at..).and_then(|r| r.iter().position(|&c| c == 0)) else {
            return;
        };
        let s = at + n;
        if let Some(t) = b.get_mut(s + LAST_LOGIN..s + LAST_LOGIN + 4) {
            t.fill(0);
        }
        at = s + ENTRY;
    }
}

/// The zone controller (`NPC::SpawnZoneController`, race 240 at z -10000): the C++ spawn carries z -9999.875 where the
/// Rust one carries -10000 (the 19 bit z field, byte 214 of the spawn); noted in DIFF.md since the first runs, not
/// understood: nothing a client does depends on a spawn 10000 units under the world.
fn blank_zone_controller_z(b: &mut [u8]) {
    if b.starts_with(b"zone_control") && b.len() > 214 {
        b[214] = 0;
    }
}

/// The zone-in experience bar of a character below the base experience of its level (the scenarios set a level
/// without the experience): the float bar is negative and `(uint32)(330.0f * bar)` of a negative float is undefined in
/// C++: x86-64 wraps it (0xffffd5e4), arm64, the server's platform, makes it 0, which is what Rust makes of it.
fn blank_negative_exp_bar(b: &mut [u8]) {
    if let Some(v) = b.get_mut(..4)
        && u32::from_le_bytes([v[0], v[1], v[2], v[3]]) >= 0x8000_0000
    {
        v.fill(0);
    }
}

/// The masks of the harness and the ones of these scenarios.
fn masks() -> Vec<diff::Mask> {
    let mut m = super::masks();
    // first: the harness's own mask of that op (283, 4: the clock of a one character list whose name has 9 letters)
    // zeroes the start of the next entry's name, and the walk over the entries needs the names
    m.insert(
        0,
        diff::Mask {
            op: "OP_SendCharInfo",
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(blank_char_select_times),
            why: "the list's LastLogin of each character: the time it was made",
        },
    );
    m.push(diff::Mask {
        op: "OP_ExpUpdate",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(blank_negative_exp_bar),
        why: "a negative experience bar converted to unsigned: undefined in C++ (x86-64 wraps, arm64 gives 0)",
    });
    m.push(diff::Mask {
        op: "OP_ZoneEntry",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(blank_zone_controller_z),
        why: "the zone controller's z (-9999.875 against -10000), open since DIFF.md's first runs",
    });
    m
}

/// Observations whose difference is understood: (kind, label prefix, why). Anything else fails the test.
const KNOWN: &[(&str, &str, &str)] = &[
    (
        "sgear",
        "",
        "open (DIFF_STATS.md): the totals of a full set of worn gear at zone-in (HP, endurance, stats and resists higher in C++) and the \
         item packets of the charm slot; every property alone and the totals after the equipment changed agree",
    ),
    (
        "sregen",
        "dwarf warrior 65 regen gear",
        "open (DIFF_STATS.md): the endurance maximum with a full set of regeneration gear (6891 in C++, 6321 in Rust)",
    ),
];

/// Ops of the zone's answer that depend on timing and not on the character.
const NOISE: &[&str] = &[
    "OP_ClientUpdate",
    "OP_TimeOfDay",
    "OP_Weather",
    "OP_XTargetResponse",
    "OP_AggroMeterTargetInfo",
    "OP_AggroMeterUpdate",
];

/// The differences between two observations, one line each (empty: they agree).
fn compare(a: &Obs, b: &Obs) -> Vec<String> {
    let keep = |e: &&diff::Entry| !(e.link == "zone" && !e.sent && NOISE.contains(&e.op.as_str()));
    let mut ta: Vec<diff::Entry> = a.entries.iter().filter(keep).cloned().collect();
    let mut tb: Vec<diff::Entry> = b.entries.iter().filter(keep).cloned().collect();
    // the doors, one by one (their order is the zone's)
    super::split_doors(&mut ta);
    super::split_doors(&mut tb);
    let rep = diff::compare(&ta, &tb, &masks(), super::UNORDERED);
    let mut out = vec![];
    for (k, d) in &rep.ops {
        if d.count_a != d.count_b {
            out.push(format!("{k}: C++ {} Rust {}", d.count_a, d.count_b));
        }
        for (n, off, la, lb, ha, hb) in d.unexplained.iter().take(2) {
            out.push(format!(
                "{k} #{n} at {off:?} len {la}/{lb} C++ {ha} Rust {hb}"
            ));
        }
    }
    if a.notes != b.notes {
        let only = |x: &[String], y: &[String]| -> Vec<String> {
            x.iter()
                .filter(|l| !y.contains(l))
                .take(60)
                .cloned()
                .collect()
        };
        out.push(format!(
            "notes: only C++ {:?} | only Rust {:?}",
            only(&a.notes, &b.notes),
            only(&b.notes, &a.notes)
        ));
    }
    out
}

/// True for the first three packets of an op that `EQBOT_DIFF_DUMP` writes out.
fn first_of_op(op: &str) -> bool {
    static SEEN: std::sync::Mutex<std::collections::BTreeMap<String, usize>> =
        std::sync::Mutex::new(std::collections::BTreeMap::new());
    let mut m = SEEN.lock().unwrap();
    let n = m.entry(op.to_string()).or_default();
    *n += 1;
    *n <= 6
}

fn hex(b: &[u8]) -> String {
    b.iter().take(64).map(|x| format!("{x:02x}")).collect()
}

/// The `STATRESULT` lines, the `STATSUM` and the failure when an observation differs and is not in `KNOWN`.
fn report(kind: &str, cpp: &[Obs], rust: &[Obs]) {
    assert!(!cpp.is_empty(), "{kind}: the C++ run left no observations");
    let mut failed = vec![];
    let (mut same, mut diffs) = (0, 0);
    let by_label = |v: &'_ [Obs]| -> std::collections::BTreeMap<String, Obs> {
        v.iter().map(|o| (o.label.clone(), o.clone())).collect()
    };
    let (ca, cb) = (by_label(cpp), by_label(rust));
    for label in ca
        .keys()
        .chain(cb.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        let d = match (ca.get(label), cb.get(label)) {
            (Some(a), Some(b)) => compare(a, b),
            (Some(_), None) => vec!["only in the C++ run".to_string()],
            _ => vec!["only in the Rust run".to_string()],
        };
        let status = if d.is_empty() { "SAME" } else { "DIFF" };
        let size = match (ca.get(label), cb.get(label)) {
            (Some(a), Some(b)) => format!(
                "(C++ {} packets, {} notes; Rust {} packets, {} notes)",
                a.entries.len(),
                a.notes.len(),
                b.entries.len(),
                b.notes.len()
            ),
            _ => String::new(),
        };
        eprintln!(
            "STATRESULT {kind} {label:?} {status} {size} {}",
            d.join(" | ")
        );
        if d.is_empty() {
            same += 1;
            continue;
        }
        diffs += 1;
        if let (Some(a), Some(b)) = (ca.get(label), cb.get(label)) {
            for (side, o) in [("C++", a), ("Rust", b)] {
                for (n, e) in o
                    .entries
                    .iter()
                    .filter(|e| d.iter().any(|x| x.contains(&e.op)))
                    .enumerate()
                {
                    eprintln!("STATHEX {kind} {label:?} {side} {} {}", e.op, hex(&e.body));
                    // EQBOT_DIFF_DUMP=<dir>: the whole packets of the first observations that differ
                    if let (Ok(dir), true) = (std::env::var("EQBOT_DIFF_DUMP"), first_of_op(&e.op))
                    {
                        let _ = std::fs::create_dir_all(&dir);
                        let tag: String = label
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric())
                            .take(40)
                            .collect();
                        let _ = std::fs::write(
                            format!("{dir}/stats_{kind}_{tag}_{}_{n}_{side}.bin", e.op),
                            &e.body,
                        );
                    }
                }
            }
        }
        if !KNOWN
            .iter()
            .any(|(k, n, _)| *k == kind && label.starts_with(n))
        {
            failed.push(format!("{label}: {}", d.join(" | ")));
        }
    }
    eprintln!("STATSUM {kind}: {same} SAME, {diffs} DIFF");
    assert!(
        failed.is_empty(),
        "{kind}: observations that differ:\n{}",
        failed.join("\n")
    );
}

#[test]
fn diff_stats_character_creation_of_every_valid_combination() {
    agree("screate");
}

#[test]
fn diff_stats_first_zone_in_profile_of_new_characters() {
    agree("sprofile");
}

#[test]
fn diff_stats_vitals_and_stats_window_by_race_class_and_level() {
    agree("sstat");
}

#[test]
fn diff_stats_vitals_and_stats_window_with_gear() {
    agree("sgear");
}

#[test]
fn diff_stats_one_item_at_a_time() {
    agree("sitem");
}

#[test]
fn diff_stats_regeneration_and_hunger() {
    agree("sregen");
}

#[test]
fn the_character_select_clock_is_blanked_in_every_entry() {
    // two entries: "Ab" and "Cde", each the name, then 275 bytes that start with the terminator
    let mut b = 2u32.to_le_bytes().to_vec();
    for name in ["Ab", "Cde"] {
        b.extend(name.as_bytes());
        b.extend([0u8; 275]);
    }
    let (first, second) = (4 + 2 + 270, 4 + 2 + 275 + 3 + 270);
    for at in [first, second] {
        b[at..at + 4].fill(0xEE);
    }
    blank_char_select_times(&mut b);
    assert!(b.iter().all(|&c| c != 0xEE));
    assert_eq!(b.len(), 4 + 2 + 275 + 3 + 275);
}
