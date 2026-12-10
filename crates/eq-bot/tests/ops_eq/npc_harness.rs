//! Shared by the scenarios of the `eq.*` calls that act on the NPC owner of the running script: a global NPC script
//! runs on every NPC of the type under test (`e.self` is the NPC, `eq.get_owner()` too), one step per second (an
//! action applies after the event that asked for it): the setups of phase `k` run in timer `k`, the checks of phase
//! `k` in timer `k + 1`, each check an expression in `pcall` whose `tostring` is left in a data bucket.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// One step: Lua statements to run, then (a second later) expressions and the texts they must give
pub struct Phase {
    pub setup: Vec<String>,
    pub cases: Vec<(String, String)>,
}

pub fn phase(setup: &[&str], cases: &[(&str, &str)]) -> Phase {
    Phase {
        setup: setup.iter().map(|s| (*s).to_string()).collect(),
        cases: cases
            .iter()
            .map(|(e, w)| ((*e).to_string(), (*w).to_string()))
            .collect(),
    }
}

/// `INSERT` of an NPC type that stands still, does no damage and has plenty of hit points
pub fn npc_type_sql(id: u32, name: &str, extra_cols: &str, extra_vals: &str) -> String {
    format!(
        "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg{extra_cols}) \
         VALUES ({id}, '{name}', 5, 1, 1, 100000, 1, 1, 0, 1{extra_vals})"
    )
}

/// Spawn the `spawn` types with a GM (`#npctypespawn`), run `phases` on the NPC of `owner_type` and fail listing
/// every wrong answer. Returns the string ids of the messages the GM got (an NPC's `Say` is 1032, GENERIC_SAY).
pub async fn run_npc(
    st: &Stack,
    gm_name: &str,
    spawn: &[u32],
    owner_type: u32,
    phases: &[Phase],
) -> Vec<u32> {
    run_npc_model(st, gm_name, spawn, owner_type, phases)
        .await
        .messages
}

/// `run_npc`, and the GM's model (the packets it was sent).
pub async fn run_npc_model(
    st: &Stack,
    gm_name: &str,
    spawn: &[u32],
    owner_type: u32,
    phases: &[Phase],
) -> eq_bot::model::Model {
    let mut script = format!(
        "local function r(i, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('oe:e' .. i, tostring(v)) end\nend\nlocal function g(i, f)\n  local ok, v = pcall(f)\n  eq.set_data('oe:q' .. i, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_spawn(e)\n  if e.self:GetNPCTypeID() ~= {owner_type} then return end\n  eq.set_timer('t0', 1500)\nend\nfunction event_timer(e)\n"
    );
    let n = phases.len();
    let mut index = 0usize;
    let mut first_of = Vec::new();
    for p in phases {
        first_of.push(index);
        index += p.cases.len();
    }
    for k in 0..=n {
        script += &format!("  if e.timer == 't{k}' then\n    eq.stop_timer('t{k}')\n");
        if k > 0 {
            for (j, (expr, _)) in phases[k - 1].cases.iter().enumerate() {
                script += &format!(
                    "    g({}, function() return {expr} end)\n",
                    first_of[k - 1] + j
                );
            }
        }
        if k < n {
            for (j, line) in phases[k].setup.iter().enumerate() {
                script += &format!("    r({}, function() {line} end)\n", k * 1000 + j);
            }
            script += &format!("    eq.set_timer('t{}', 1500)\n", k + 1);
        } else {
            script += "    eq.set_data('oe:done', '1')\n";
        }
        script += "  end\n";
    }
    script += "end\n";
    let mut cases_flat: Vec<(String, String)> = Vec::new();
    for ph in phases {
        cases_flat.extend(ph.cases.iter().cloned());
    }
    let setups: Vec<(usize, String)> = phases
        .iter()
        .enumerate()
        .flat_map(|(k, ph)| {
            ph.setup
                .iter()
                .enumerate()
                .map(move |(j, l)| (k * 1000 + j, l.clone()))
        })
        .collect();
    drive(st, gm_name, spawn, &script, &cases_flat, &setups).await
}

/// `run_npc` with a global NPC script of the caller's: it leaves `oe:q<i>` for the i-th of `cases` (whose texts are
/// the labels and the wanted values) and `oe:done` when it is through.
pub async fn run_npc_script(
    st: &Stack,
    gm_name: &str,
    spawn: &[u32],
    script: &str,
    cases: &[(String, String)],
) -> Vec<u32> {
    run_npc_script_model(st, gm_name, spawn, script, cases)
        .await
        .messages
}

/// `run_npc_script`, and the GM's model.
pub async fn run_npc_script_model(
    st: &Stack,
    gm_name: &str,
    spawn: &[u32],
    script: &str,
    cases: &[(String, String)],
) -> eq_bot::model::Model {
    drive(st, gm_name, spawn, script, cases, &[]).await
}

async fn drive(
    st: &Stack,
    gm_name: &str,
    spawn: &[u32],
    script: &str,
    cases: &[(String, String)],
    setups: &[(usize, String)],
) -> eq_bot::model::Model {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let p = st.prefix.clone();
    let mut c = st.conn().await;
    c.query_drop(format!(
        "DELETE FROM {p}data_buckets WHERE `key` LIKE '%oe:%'"
    ))
    .await
    .unwrap();
    std::fs::write(global.join("global_npc.lua"), script).unwrap();
    tokio::time::sleep(Duration::from_millis(3000)).await;
    let user = gm_name.to_lowercase();
    let mut gm = st.new_gm(&user, gm_name).await;
    st.enter(&mut gm, gm_name).await;
    for t in spawn {
        gm.say(&format!("#npctypespawn {t}"));
        tokio::time::sleep(Duration::from_millis(800)).await;
    }
    let mut have: HashMap<String, String> = HashMap::new();
    for _ in 0..200 {
        let rows: Vec<(String, String)> = c
            .query(format!(
                "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%oe:%'"
            ))
            .await
            .unwrap();
        have = rows
            .into_iter()
            .map(|(k, v)| (k.rsplit("oe:").next().unwrap().to_string(), v))
            .collect();
        if have.contains_key("done") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let _ = std::fs::remove_file(global.join("global_npc.lua"));
    assert!(
        have.contains_key("done"),
        "the NPC script never finished: {have:?}"
    );
    let mut bad = Vec::new();
    for (i, (expr, want)) in cases.iter().enumerate() {
        let got = have.get(&format!("q{i}")).cloned().unwrap_or_default();
        if got != *want {
            bad.push(format!("{expr}: want {want:?} got {got:?}"));
        }
    }
    for (n, line) in setups {
        if let Some(e) = have.get(&format!("e{n}")) {
            bad.push(format!("setup {line:?} failed: {e}"));
        }
    }
    assert!(
        bad.is_empty(),
        "{} wrong: {:#?}",
        bad.len(),
        &bad[..bad.len().min(60)]
    );
    gm.model()
}
