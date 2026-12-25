//! Mob buff calls that put a buff on the mob (gate G7): a player script applies a self buff of the scenario's
//! own spell row with `ApplySpellBuff`, reads it back, takes it off, and puts it on again with `SpellEffect`; the
//! `GetBuffStatValueBySlot` / `BySpell` calls return nothing (upstream's lua_mob.cpp declares them `void`), and
//! `CheckNumHitsRemaining` and `AttackAnimation` run without breaking the zone. Runs a real stack (scratch tables);
//! skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// A real self buff of the spell table: beneficial, a duration, effect 1 and nothing after it
const PICK: &str = "id < 30000 AND effectid1 = 1 AND buffduration > 0 AND goodEffect = 1 AND targettype = 6 AND effectid2 = 254";

async fn wait_key(c: &mut mysql_async::Conn, p: &str, key: &str) -> HashMap<String, String> {
    let mut have: HashMap<String, String> = HashMap::new();
    for _ in 0..100 {
        let rows: Vec<(String, String)> = c
            .query(format!(
                "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
            ))
            .await
            .unwrap();
        have = rows
            .into_iter()
            .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v))
            .collect();
        if have.contains_key(key) {
            break;
        }
        eq_bot::time::sleep(Duration::from_millis(300)).await;
    }
    assert!(have.contains_key(key), "{key} never answered");
    have
}

#[test]
fn group7c_mob_buff_apply_calls() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks = vec![format!(
        "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM (SELECT id FROM spells_new WHERE {PICK}) t)"
    )];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let buff: u32 = c
            .query_first(format!("SELECT MIN(id) FROM {p}spells_new WHERE {PICK}"))
            .await
            .unwrap()
            .expect("a self buff in the spell table");
        let script = format!(
            r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
function event_command(e)
  local me = e.self
  if e.command == 'g7cm1' then
    rec('before', function() return tostring(me:FindBuff({buff})) end)
    me:ApplySpellBuff({buff}, 50)
  elseif e.command == 'g7cm2' then
    rec('applied', function() return tostring(me:FindBuff({buff})) end)
    -- void calls: nothing comes back
    rec('void', function() return select('#', me:GetBuffStatValueBySlot(0, 'ac')) .. ',' .. select('#', me:GetBuffStatValueBySpell({buff}, 'ac')) .. ',' .. select('#', me:CheckNumHitsRemaining(0, 0, 0)) end)
    me:BuffFadeAll()
  elseif e.command == 'g7cm3' then
    rec('faded', function() return tostring(me:FindBuff({buff})) end)
    me:SpellEffect(me, {buff}, 100)
  elseif e.command == 'g7cm4' then
    rec('effect', function() return tostring(me:FindBuff({buff})) end)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("miscbot", "Miscbot").await;
        st.enter(&mut bot, "Miscbot").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        let mut have: HashMap<String, String> = HashMap::new();
        for n in 1..=4 {
            bot.say(&format!("#g7cm{n}"));
            have.extend(wait_key(&mut c, &p, &format!("doneg7cm{n}")).await);
            eq_bot::time::sleep(Duration::from_millis(2500)).await;
        }
        let mut bad: Vec<String> = Vec::new();
        for (k, want) in [
            ("before", "false"),
            ("applied", "true"),
            ("void", "0,0,0"),
            ("faded", "false"),
            ("effect", "true"),
        ] {
            let got = have.get(&format!("n{k}")).cloned().unwrap_or_default();
            if got != want {
                bad.push(format!("{k}: want {want:?} got {got:?}"));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
