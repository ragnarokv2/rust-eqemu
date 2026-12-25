//! `Random` (lua_general / `Random::Int` ...), `Database` and `MySQLPreparedStmt` (lua_database.cpp, gate G7): a
//! player script rolls with the `Random` functions (the answers the C++ gives at the edges), then runs INSERT,
//! SELECT and UPDATE statements through `Database():prepare(sql)` on a table the scenario creates, and the
//! scenario compares what the script read back (row counts, field counts, ids, value types, NULL as nil, the end of
//! the rows) with what the C++ gives. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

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
fn group7c_random_and_database() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        c.query_drop(format!(
            "CREATE TABLE {p}g7c_stmt (id INT AUTO_INCREMENT PRIMARY KEY, n INT NOT NULL, s VARCHAR(40) NOT NULL, b BIGINT NULL)"
        ))
        .await
        .unwrap();
        let script = r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
local T = 'PFXg7c_stmt'
function event_command(e)
  if e.command == 'g7cr1' then
    rec('int', function() return Random.Int(5, 5) end)
    rec('intswap', function() local v = Random.Int(10, 1) return tostring(v >= 1 and v <= 10) end)
    rec('roll', function() return tostring(Random.Roll(100)) .. ',' .. tostring(Random.Roll(0)) end)
    rec('roll0', function() return Random.Roll0(1) end)
    rec('rollreal', function() return tostring(Random.RollReal(1)) end)
    rec('real', function() local v = Random.Real(5, 1) return tostring(v >= 1 and v < 5) end)
    rec('const', function() return Database.Default .. ',' .. Database.Content end)
  elseif e.command == 'g7cr2' then
    local db = Database()
    local ins = db:prepare('INSERT INTO ' .. T .. ' (n, s, b) VALUES (?, ?, ?)')
    ins:execute({5, 'hello', 7})
    rec('ins1', function() return ins:rows_affected() .. ',' .. tostring(ins:insert_id() > 0) end)
    local ins2 = db:prepare('INSERT INTO ' .. T .. ' (n, s, b) VALUES (?, ?, NULL)')
    ins2:execute({6, 'world'})
    rec('ins2', function() return ins2:rows_affected() end)
    local sel = db:prepare('SELECT id, n, s, b FROM ' .. T .. ' WHERE n >= ? ORDER BY n')
    sel:set_options({buffer_results = true, use_max_length = true})
    sel:execute({5})
    rec('counts', function() return sel:num_rows() .. ',' .. sel:num_fields() end)
    local r1 = sel:fetch()
    rec('row1', function()
      -- INT answers a number, BIGINT and VARCHAR a string
      return type(r1[1]) .. ',' .. type(r1[2]) .. ',' .. r1[2] .. ',' .. type(r1[3]) .. ',' .. r1[3] .. ',' .. type(r1[4]) .. ',' .. r1[4]
    end)
    local r2 = sel:fetch_hash()
    rec('row2', function() return r2.n .. ',' .. r2.s .. ',' .. tostring(r2.b) end)
    rec('end', function() return tostring(sel:fetch()) .. ',' .. tostring(sel:fetch_hash()) end)
    sel:close()
    rec('closed', function() return tostring(sel:fetch()) end)
    local upd = db:prepare('UPDATE ' .. T .. ' SET s = ? WHERE n >= ?')
    upd:execute({'same', 5})
    rec('upd', function() return upd:rows_affected() end)
    local sel2 = Database(Database.Content):prepare('SELECT s FROM ' .. T .. ' WHERE n = ?')
    sel2:execute({6})
    rec('content', function() return sel2:fetch_array()[1] .. ',' .. sel2:num_rows() end)
    sel2:close()
    ins:close()
    ins2:close()
    upd:close()
    db:close()
    rec('dbclosed', function() return tostring(db:prepare('SELECT 1')) end)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#
        .replace("PFX", &p);
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("dbbot", "Dbbot").await;
        st.enter(&mut bot, "Dbbot").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;

        let mut bad: Vec<String> = Vec::new();
        bot.say("#g7cr1");
        let mut have = wait_key(&mut c, &p, "doneg7cr1").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        bot.say("#g7cr2");
        have.extend(wait_key(&mut c, &p, "doneg7cr2").await);
        let mut check = |k: &str, want: &str| {
            let got = have.get(&format!("n{k}")).cloned().unwrap_or_default();
            if got != want {
                bad.push(format!("{k}: want {want:?} got {got:?}"));
            }
        };
        check("int", "5");
        check("intswap", "true");
        check("roll", "true,false");
        check("roll0", "0");
        check("rollreal", "true");
        check("real", "true");
        check("const", "0,1");
        check("ins1", "1,true");
        check("ins2", "1");
        check("counts", "2,4");
        check("row1", "number,number,5,string,hello,string,7");
        check("row2", "6,world,nil");
        check("end", "nil,nil");
        check("closed", "nil");
        check("upd", "2");
        check("content", "same,1");
        check("dbclosed", "nil");
        let rows: Vec<(u32, String)> = c
            .query(format!("SELECT n, s FROM {p}g7c_stmt ORDER BY n"))
            .await
            .unwrap();
        if rows != vec![(5, "same".to_string()), (6, "same".to_string())] {
            bad.push(format!("table rows: {rows:?}"));
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
