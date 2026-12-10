//! Shared by the Lua scenarios of this binary: a global player script evaluates each expression inside `pcall` on
//! `event_connect` and leaves `tostring(value)` in a data bucket; the test compares the texts with what the
//! C++ gives. `e` (the connecting player's `e.self`) is in scope of every expression.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// Run `cases` (expression, expected text) as the global player script of a fresh character `name` and fail
/// listing every difference. `prelude` is Lua put before the connect handler (helpers).
pub async fn run_cases(st: &Stack, name: &str, prelude: &str, cases: &[(String, String)]) {
    run_phased(st, name, prelude, &[], cases).await;
}

/// Like `run_cases`, but `setup` (Lua statements) runs in `event_connect` and `cases` in a later `event_say`: a
/// quest call that changes the player (`eq.add_ldon_win`, `eq.remove_title`) is applied when its event has ended,
/// so a read in the same event still sees the old value.
pub async fn run_phased(
    st: &Stack,
    name: &str,
    prelude: &str,
    setup: &[&str],
    cases: &[(String, String)],
) {
    run_phased_texts(st, name, prelude, setup, cases, &[]).await;
}

/// `run_phased`, and each of `texts` must have reached the player as a message by the time the reads ran.
pub async fn run_phased_texts(
    st: &Stack,
    name: &str,
    prelude: &str,
    setup: &[&str],
    cases: &[(String, String)],
    texts: &[&str],
) {
    run_phased_model(st, name, prelude, setup, cases, texts).await;
}

/// `run_phased_texts`, and the bot's model (the packets it was sent) when it is through.
pub async fn run_phased_model(
    st: &Stack,
    name: &str,
    prelude: &str,
    setup: &[&str],
    cases: &[(String, String)],
    texts: &[&str],
) -> eq_bot::model::Model {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let p = st.prefix.clone();
    let mut c = st.conn().await;
    // a stack can run several of these: forget the answers of the one before
    c.query_drop(format!(
        "DELETE FROM {p}data_buckets WHERE `key` LIKE '%oe:%'"
    ))
    .await
    .unwrap();
    let phased = !setup.is_empty();
    let mut script = format!(
        "{prelude}\nlocal function r(i, f)\n  local ok, v = pcall(f)\n  eq.set_data(\"oe:q\" .. i, ok and tostring(v) or (\"ERR \" .. tostring(v)))\nend\nlocal function check(e)\n"
    );
    for (i, (expr, _)) in cases.iter().enumerate() {
        script += &format!("  r({i}, function() return {expr} end)\n");
    }
    script += "  eq.set_data(\"oe:done\", \"1\")\nend\nfunction event_connect(e)\n";
    if phased {
        for line in setup {
            script += &format!("  {line}\n");
        }
        script += "  eq.set_data(\"oe:ready\", \"1\")\nend\nfunction event_say(e)\n  if e.message == \"oe-check\" then check(e) end\nend\n";
    } else {
        script += "  check(e)\nend\n";
    }
    std::fs::write(global.join("global_player.lua"), script).unwrap();
    tokio::time::sleep(Duration::from_millis(3000)).await;
    let user = name.to_lowercase();
    let mut bot = st.new_character(&user, name).await;
    st.enter(&mut bot, name).await;
    let mut have: HashMap<String, String> = HashMap::new();
    if phased {
        for _ in 0..100 {
            let n: Option<i64> = c
                .query_first(format!(
                    "SELECT COUNT(*) FROM {p}data_buckets WHERE `key` LIKE '%oe:ready'"
                ))
                .await
                .unwrap();
            if n == Some(1) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        // the actions of the connect event are applied once it has ended
        tokio::time::sleep(Duration::from_millis(1500)).await;
        bot.say("oe-check");
    }
    for _ in 0..100 {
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
    let _ = std::fs::remove_file(global.join("global_player.lua"));
    assert!(have.contains_key("done"), "the script never finished");
    let seen = bot.model().texts;
    for t in texts {
        assert!(
            seen.iter().any(|s| s.contains(t)),
            "no message with {t:?} reached the player: {seen:?}"
        );
    }
    let bad: Vec<String> = cases
        .iter()
        .enumerate()
        .filter_map(|(i, (e, want))| {
            let got = have.get(&format!("q{i}")).cloned().unwrap_or_default();
            (got != *want).then(|| format!("{e}: want {want:?} got {got:?}"))
        })
        .collect();
    assert!(
        bad.is_empty(),
        "{} wrong: {:#?}",
        bad.len(),
        &bad[..bad.len().min(60)]
    );
    bot.model()
}
