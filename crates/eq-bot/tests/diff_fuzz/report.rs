//! The report of a fuzz run: markdown for a person, JSON for a machine, and every episode as replayable text.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use eq_bot::diff::Mask;

use super::analyze::{self, Cluster, Pair};
use super::episode::{Action, Episode};

#[derive(Default)]
pub struct Run {
    pub base_seed: u64,
    /// the NPCs aggro, move and cast, on the zone's map (`EQBOT_FUZZ_LIVE`)
    pub live: bool,
    pub batches: usize,
    /// batches that did not run to the end (a stack that would not start)
    pub harness_errors: usize,
    /// cluster signature -> the smallest episode that still shows it (deterministic clusters, after shrinking)
    pub minimal: Vec<(String, Episode)>,
}

/// The C++ zone's crashes of the run (`diff_cpp` keeps their logs in `cpp-logs-fuzz` next to `EQBOT_DIFF_OUT`): the first frames
/// under the signal handler, as "Map::FindCeiling <- Mob::CalculateNewFearpoint <- ...", with how many logs have them.
fn crashes(dir: &Path) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(dir.join("cpp-logs-fuzz")) else {
        return out;
    };
    for f in rd.flatten() {
        if !f.file_name().to_string_lossy().starts_with("logs_crashes") {
            continue;
        }
        let text = std::fs::read_to_string(f.path()).unwrap_or_default();
        let frames: Vec<&str> = text
            .lines()
            .skip_while(|l| !l.contains("<signal handler called>"))
            .skip(1)
            .filter(|l| l.contains("] #"))
            .take(5)
            .filter_map(|l| l.split(" in ").nth(1)?.split(" (").next())
            .collect();
        if !frames.is_empty() {
            *out.entry(frames.join(" <- ")).or_default() += 1;
        }
    }
    out
}

/// The episode a cluster is replayed with: the shrunk one, else the one of its smallest seed (a rate cluster: cut down to
/// the action of its kind, with the pet it commands).
fn minimal(c: &Cluster, run: &Run, pairs: &[Pair]) -> Option<(Episode, bool)> {
    if let Some((_, e)) = run.minimal.iter().find(|(s, _)| *s == c.sig) {
        return Some((e.clone(), true));
    }
    let e = pairs.iter().find(|p| p.ep.seed == c.seed)?.ep.clone();
    if c.deterministic {
        return Some((e, false));
    }
    let kind = c.sig.split(' ').nth(1)?;
    let at = e.actions.iter().position(|a| a.kind() == kind)?;
    let mut actions = vec![e.actions[at].clone()];
    if let Action::PetCmd(_) = actions[0]
        && let Some(p) = e.actions[..at]
            .iter()
            .rev()
            .find(|a| matches!(a, Action::Pet(_)))
    {
        actions.insert(0, p.clone());
    }
    Some((Episode { actions, ..e }, false))
}

pub fn write(
    dir: &Path,
    pairs: &[Pair],
    masks: &[Mask],
    unordered: &[&str],
    known: &[(String, String)],
    run: &Run,
) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let (new, old) = analyze::split_known(analyze::clusters(pairs, masks, unordered), known);
    let ok = pairs.iter().filter(|p| p.ok()).count();
    let windows: usize = pairs.iter().map(analyze::compared_windows).sum();
    let other_life: usize = pairs
        .iter()
        .map(|p| analyze::compare_pair(p, masks, unordered).1)
        .sum();
    let share = (windows - other_life) * 100 / windows.max(1);
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    for p in pairs {
        for (side, r) in [("C++", &p.cpp), ("Rust", &p.rust)] {
            if let Some(e) = &r.err {
                // the first words: "action 3 (cast:292): ..." -> "cast:292"
                let key = e
                    .split(':')
                    .next()
                    .unwrap_or(e)
                    .chars()
                    .take(60)
                    .collect::<String>();
                *errors.entry(format!("{side}: {key}")).or_default() += 1;
            }
        }
    }
    let mut md = String::new();
    let _ = writeln!(md, "# Differential fuzz report\n");
    let _ = writeln!(
        md,
        "base seed {}{}, {} batches ({} did not run), {} episodes, {} finished on both stacks, {} windows (those before a \
         failed action too), {} compared ({share}%) and {other_life} not: one stack's character had a new life and the other's \
         had not.\n",
        run.base_seed,
        if run.live {
            ", live (EQBOT_FUZZ_LIVE=1: the NPCs aggro, move and cast, on the zone's map; a replay needs EQBOT_FUZZ_MAPS too)"
        } else {
            ", still NPCs"
        },
        run.batches,
        run.harness_errors,
        pairs.len(),
        ok,
        windows,
        windows - other_life
    );
    let _ = writeln!(
        md,
        "{} new clusters, {} known differences hit; {} episodes had rows left out of the compare (buffs, gems, corpse; items and coin after a death, a kill or an item spell) because a roll (death, level-up, kill, fizzle, resist, interrupt) took the stacks different ways.\n",
        new.len(),
        old.len(),
        analyze::rows_skipped(pairs)
    );
    let top = |md: &mut String, c: &Cluster| {
        let (e, shrunk) =
            minimal(c, run, pairs).map_or((String::new(), false), |(e, s)| (e.to_text(), s));
        let _ = writeln!(
            md,
            "- `{}` x{}, {}, repro seed {}",
            c.sig,
            c.count,
            if c.deterministic {
                "deterministic"
            } else {
                "statistical"
            },
            c.seed
        );
        for d in &c.detail {
            let _ = writeln!(md, "  - {d}");
        }
        let _ = writeln!(md, "  - C++:  `{}`\n  - Rust: `{}`", c.cpp, c.rust);
        if !e.is_empty() {
            let _ = writeln!(
                md,
                "  - minimal episode ({}):\n\n```\n{}```\n",
                if shrunk {
                    "after the shrink rounds: each dropped action was re-run"
                } else if c.deterministic {
                    "not shrunk"
                } else {
                    "cut to the action; a rate, not a single outcome"
                },
                e
            );
        }
    };
    let _ = writeln!(md, "## Top clusters\n");
    for c in new.iter().take(10) {
        top(&mut md, c);
    }
    if new.len() > 10 {
        let _ = writeln!(md, "## More clusters\n");
        for c in new.iter().skip(10).take(40) {
            let _ = writeln!(md, "- `{}` x{} seed {}", c.sig, c.count, c.seed);
        }
        let _ = writeln!(md);
    }
    let _ = writeln!(md, "## Known differences (not reported)\n");
    for (c, why) in &old {
        let _ = writeln!(md, "- `{}` x{}: {why}", c.sig, c.count);
    }
    let _ = writeln!(md, "\n## Episodes that did not finish\n");
    for (k, n) in &errors {
        let _ = writeln!(md, "- {k} x{n}");
    }
    let crashed = crashes(dir);
    if !crashed.is_empty() {
        let _ = writeln!(
            md,
            "\n## C++ zone crashes (the oracle died; the batch's later episodes have no C++ side)\n"
        );
        for (k, n) in &crashed {
            let _ = writeln!(md, "- x{n}: `{k}`");
        }
    }
    std::fs::write(dir.join("report.md"), &md)?;
    let cl = |c: &Cluster| {
        serde_json::json!({
            "signature": c.sig, "count": c.count, "deterministic": c.deterministic, "seed": c.seed,
            "cpp": c.cpp, "rust": c.rust, "detail": c.detail,
            "minimal_episode": minimal(c, run, pairs).map(|(e, _)| e.to_text()),
            "shrunk": run.minimal.iter().any(|(s, _)| *s == c.sig),
        })
    };
    let json = serde_json::json!({
        "base_seed": run.base_seed, "live": run.live, "batches": run.batches, "harness_errors": run.harness_errors,
        "episodes": pairs.len(), "compared": ok, "windows": windows, "windows_after_one_side_died": other_life, "rows_skipped_for_dice": analyze::rows_skipped(pairs),
        "clusters": new.iter().map(cl).collect::<Vec<_>>(),
        "known": old.iter().map(|(c, why)| serde_json::json!({"signature": c.sig, "count": c.count, "reason": why})).collect::<Vec<_>>(),
        "errors": errors,
        "cpp_zone_crashes": crashed,
    });
    let (ta, tb) = analyze::tallies(pairs);
    let shard = std::env::var("EQBOT_FUZZ_SHARD")
        .ok()
        .and_then(|s| s.parse::<u64>().ok());
    let tj = serde_json::json!({"shard": shard, "live": run.live, "cpp": analyze::tallies_json(&ta), "rust": analyze::tallies_json(&tb)});
    std::fs::write(
        dir.join("tallies.json"),
        serde_json::to_string(&tj).unwrap(),
    )?;
    std::fs::write(
        dir.join("report.json"),
        serde_json::to_string_pretty(&json).unwrap(),
    )?;
    let eps: String = pairs
        .iter()
        .map(|p| p.ep.to_text())
        .collect::<Vec<_>>()
        .join("\n");
    // (a replay of a live run needs `EQBOT_FUZZ_LIVE=1` and the maps as well: the first line says so)
    let head = if run.live { "# live\n" } else { "# still\n" };
    std::fs::write(dir.join("episodes.txt"), format!("{head}{eps}"))
}
