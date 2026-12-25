//! The expedition lockout calls of `Client` (lua_client.cpp, gate G7): a player script gives its own character
//! lockouts (`AddExpeditionLockout`, with and without an expedition uuid), reads them back (`HasExpeditionLockout`,
//! `GetExpeditionLockouts`, `GetLockoutExpeditionUUID`), lengthens one (`AddExpeditionLockoutDuration`), removes one
//! (`RemoveExpeditionLockout`) and the rest of an expedition (`RemoveAllExpeditionLockouts`), one step per round (an
//! action applies after the event that asked for it); `GetRaidOrGroupOrSelf` of a character alone is the character.
//! Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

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
fn group7c_client_expedition_lockouts() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let script = r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
function event_command(e)
  local me = e.self
  if e.command == 'g7cl1' then
    me:AddExpeditionLockout('G7cExp', 'Boss', 600, 'uuid-g7c')
    me:AddExpeditionLockout('G7cExp', 'Other', 300)
  elseif e.command == 'g7cl2' then
    rec('has', function() return tostring(me:HasExpeditionLockout('G7cExp', 'Boss')) .. ',' .. tostring(me:HasExpeditionLockout('G7cExp', 'Other')) .. ',' .. tostring(me:HasExpeditionLockout('G7cExp', 'None')) end)
    rec('uuid', function() return me:GetLockoutExpeditionUUID('G7cExp', 'Boss') end)
    rec('boss', function() return me:GetExpeditionLockouts()['G7cExp']['Boss'] end)
    rec('other', function() return me:GetExpeditionLockouts('G7cExp')['Other'] end)
    rec('self', function() local t = me:GetRaidOrGroupOrSelf() return #t .. ',' .. t[1]:GetCleanName() end)
    me:AddExpeditionLockoutDuration('G7cExp', 'Boss', 100)
    me:RemoveExpeditionLockout('G7cExp', 'Other')
  elseif e.command == 'g7cl3' then
    rec('boss2', function() return me:GetExpeditionLockouts('G7cExp')['Boss'] end)
    rec('has2', function() return tostring(me:HasExpeditionLockout('G7cExp', 'Other')) end)
    me:RemoveAllExpeditionLockouts('G7cExp')
  elseif e.command == 'g7cl4' then
    rec('has3', function() return tostring(me:HasExpeditionLockout('G7cExp', 'Boss')) end)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("lockbot", "Lockbot").await;
        st.enter(&mut bot, "Lockbot").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        let mut have: HashMap<String, String> = HashMap::new();
        for n in 1..=4 {
            bot.say(&format!("#g7cl{n}"));
            have.extend(wait_key(&mut c, &p, &format!("doneg7cl{n}")).await);
            eq_bot::time::sleep(Duration::from_millis(2500)).await;
        }
        let mut bad: Vec<String> = Vec::new();
        let mut text = |k: &str, want: &str| {
            let got = have.get(&format!("n{k}")).cloned().unwrap_or_default();
            if got != want {
                bad.push(format!("{k}: want {want:?} got {got:?}"));
            }
        };
        text("has", "true,true,false");
        text("uuid", "uuid-g7c");
        text("self", "1,Lockbot");
        text("has2", "false");
        text("has3", "false");
        // the seconds left of a lockout of 600 and one of 300 a few seconds ago, then the 100 added
        let mut secs = |k: &str, lo: i64, hi: i64| {
            let got = have.get(&format!("n{k}")).cloned().unwrap_or_default();
            match got.parse::<i64>() {
                Ok(v) if (lo..=hi).contains(&v) => {}
                _ => bad.push(format!("{k}: want {lo}..={hi} got {got:?}")),
            }
        };
        secs("boss", 540, 600);
        secs("other", 240, 300);
        secs("boss2", 630, 700);
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
