//! EVENT_SPELL_EFFECT_TRANSLOCATE_COMPLETE: a GM bot casts Translocate: Fay on itself (`#castspell`) and accepts the
//! translocation (OP_Translocate with `Complete` set, 92 bytes). The spell's own script
//! (`global/spells/1336.lua`) records the event (zone/lua_parser_events.cpp: handle_spell_translocate_complete:
//! `e.target`, `e.spell_id`). Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const SPELL: &str = r#"
function event_spell_effect_translocate_complete(e)
  eq.set_data("g7l2:translocate_complete", e.target:GetName() .. " " .. e.spell_id)
end
"#;

#[test]
fn group7_translocate_complete_event() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 1336".to_string(),
        "UPDATE {p}spells_new SET resisttype = 0 WHERE id = 1336".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let spells = qdir.join("quests").join("global").join("spells");
        std::fs::create_dir_all(&spells).unwrap();
        std::fs::write(spells.join("1336.lua"), SPELL).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut gm = st.new_gm("translocgm", "Translocgm").await;
        st.enter(&mut gm, "Translocgm").await;
        let me = gm.with_model(|m| m.me.id);
        gm.target_id(me);
        eq_bot::time::sleep(Duration::from_millis(800)).await;
        let since = gm.op_count(ops::OP_Translocate);
        gm.say("#castspell 1336");
        assert!(
            gm.wait_op(ops::OP_Translocate, since, Duration::from_secs(10))
                .await,
            "the zone asks the client to accept"
        );
        // Translocate_Struct: Complete is the last u32 of 92 bytes
        let mut b = vec![0u8; 92];
        b[88..92].copy_from_slice(&1u32.to_le_bytes());
        gm.send_raw(ops::OP_Translocate, b);

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let q = format!(
            "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7l2:translocate_complete' LIMIT 1"
        );
        let mut v: Option<String> = None;
        for _ in 0..50 {
            v = c.query_first(q.clone()).await.unwrap();
            if v.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(v.as_deref(), Some("Translocgm 1336"));
        let _ = std::fs::remove_file(spells.join("1336.lua"));
    });
}
