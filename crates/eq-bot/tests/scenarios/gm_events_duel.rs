//! EVENT_DUEL_WIN and EVENT_DUEL_LOSE: two bots agree to a duel (OP_RequestDuel by the challenger, OP_DuelAccept by the
//! challenged) and the challenger swings at the other until one of them falls. The players' scripts record the opponent
//! (zone/lua_parser_events.cpp: handle_player_duel_win/_loss: `e.other`). Runs a real stack (scratch tables);
//! skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const PLAYER: &str = r#"
function event_duel_win(e) eq.set_data("g7d2:duel_win", e.self:GetName() .. " " .. e.other:GetName()) end
function event_duel_lose(e) eq.set_data("g7d2:duel_lose", e.self:GetName() .. " " .. e.other:GetName()) end
"#;

#[test]
fn group7_duel_events() {
    run_with(vec![], |st| async move {
        let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
        let global = qdir.join("quests").join("global");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("global_player.lua"), PLAYER).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;

        let mut a = st.new_character("duelbota", "Duelbota").await;
        let mut b = st.new_character("duelbotb", "Duelbotb").await;
        st.enter(&mut a, "Duelbota").await;
        st.enter(&mut b, "Duelbotb").await;
        for (bot, other) in [(&a, "Duelbotb"), (&b, "Duelbota")] {
            bot.wait_until(
                |m| m.spawns.values().any(|s| s.info.name == other),
                Duration::from_secs(10),
            )
            .await
            .expect("they see each other");
        }
        let id_of = |bot: &eq_bot::Bot, name: &str| -> u32 {
            u32::from(
                bot.with_model(|m| {
                    m.spawns
                        .values()
                        .find(|s| s.info.name == name)
                        .map(|s| s.info.id)
                })
                .unwrap() as u16,
            )
        };
        let a_id = u32::from(a.with_model(|m| m.me.id));
        let b_id = id_of(&a, "Duelbotb");
        // Duel_Struct {duel_initiator, duel_target}: the challenger asks with (the asked, itself), the asked
        // accepts with (the challenger, itself)
        let pair = |x: u32, y: u32| {
            let mut v = x.to_le_bytes().to_vec();
            v.extend(y.to_le_bytes());
            v
        };
        a.send_raw(ops::OP_RequestDuel, pair(b_id, a_id));
        eq_bot::time::sleep(Duration::from_millis(1000)).await;
        b.send_raw(ops::OP_DuelAccept, pair(a_id, b_id));
        eq_bot::time::sleep(Duration::from_millis(1000)).await;

        // the challenger swings at the other until a duelist falls
        let (bx, by, bz) = a.with_model(|m| {
            let s = m
                .spawns
                .values()
                .find(|s| s.info.name == "Duelbotb")
                .unwrap();
            (s.info.x, s.info.y, s.info.z)
        });
        a.target_id(b_id as u16);
        a.move_to_and_wait(bx - 1.0, by, bz, Duration::from_secs(10))
            .await
            .expect("walk next to the other");
        a.face(bx, by);
        a.auto_attack(true);

        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut got = Vec::new();
        for key in ["g7d2:duel_win", "g7d2:duel_lose"] {
            let q =
                format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%{key}' LIMIT 1");
            let mut v: Option<String> = None;
            for _ in 0..300 {
                v = c.query_first(q.clone()).await.unwrap();
                if v.is_some() {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(200)).await;
            }
            got.push(v.unwrap_or_else(|| panic!("no bucket {key}")));
        }
        // either duelist may fall: the winner's other is the loser, the loser's the winner
        let (win, lose) = (
            got[0].split(' ').collect::<Vec<_>>(),
            got[1].split(' ').collect::<Vec<_>>(),
        );
        assert_eq!((win[0], win[1]), (lose[1], lose[0]), "{got:?}");
        assert!(
            ["Duelbota", "Duelbotb"].contains(&win[0]) && win[0] != win[1],
            "{got:?}"
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
