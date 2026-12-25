//! questmgr.cpp: zone-wide calls of a script. A global player script (`global/global_player.lua`) hears a word and
//! calls `eq.discord_send` (no webhook of that name: the zone logs it), `eq.toggle_spawn_event` (the row of an event
//! of this zone and of another zone change), `eq.clear_opcode` / `eq.map_opcodes` (a consider the zone answered is
//! now an unhandled opcode, and answered again), `eq.summon_all_player_corpses` (the corpses of the character come to
//! the point, unburied), `eq.flag_instance_by_group_leader` / `eq.flag_instance_by_raid_leader` (a member joins the
//! instance its leader is in) and `eq.rename` (the client takes the name). Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::merc_common::{dummy_type, spawn_dummy};
use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const SCRIPT: &str = r#"
function event_say(e)
  if e.message == "discord" then
    eq.discord_send("namesnohook", "hello from names")
  elseif e.message == "toggleon" then
    eq.toggle_spawn_event(99101, true, true)
    eq.toggle_spawn_event(99102, true)
  elseif e.message == "toggleoff" then
    eq.toggle_spawn_event(99101, false, false)
  elseif e.message == "clear" then
    eq.clear_opcode(Opcode.Consider)
  elseif e.message == "map" then
    eq.map_opcodes()
  elseif e.message == "corpses" then
    eq.summon_all_player_corpses(e.self:CharacterID(), 111, 222, 3, 64)
  elseif e.message == "flaggroup" then
    eq.flag_instance_by_group_leader(2, 0)
  elseif e.message == "flagraid" then
    eq.flag_instance_by_raid_leader(2, 0)
  elseif e.message == "rename" then
    eq.rename("Namesfnew")
  end
end
function event_unhandled_opcode(e)
  if e.packet:GetOpcode() == Opcode.Consider then
    eq.set_data("namesf:unhandled", "1")
  end
end
"#;

async fn char_id(st: &Stack, name: &str) -> u32 {
    let p = &st.prefix;
    st.conn()
        .await
        .query_first(format!(
            "SELECT id FROM {p}character_data WHERE name = '{name}'"
        ))
        .await
        .unwrap()
        .expect("the character")
}

/// poll a query until it gives `want`
async fn until<T: mysql_async::prelude::FromRow + PartialEq + std::fmt::Debug + Send + 'static>(
    st: &Stack,
    q: String,
    want: Option<T>,
) -> Option<T> {
    let mut c = st.conn().await;
    let mut got = None;
    for _ in 0..40 {
        got = c.query_first::<T, _>(q.clone()).await.unwrap();
        if got == want {
            break;
        }
        eq_bot::time::sleep(Duration::from_millis(250)).await;
    }
    got
}

fn consider(bot: &eq_bot::Bot, target: u16) {
    let me = bot.with_model(|m| m.me.id);
    let mut b = Vec::new();
    b.extend(u32::from(me).to_le_bytes());
    b.extend(u32::from(target).to_le_bytes());
    b.resize(20, 0);
    bot.send_raw(ops::OP_Consider, b);
}

#[test]
fn zone_wide_calls_of_a_script() {
    let tweaks = vec![
        dummy_type(1900095, "Dummy_NamesF"),
        "INSERT INTO {p}spawn_events (id, zone, cond_id, name, period, next_minute, next_hour, next_day, next_month, next_year, enabled, action, argument, strict) VALUES \
         (99101, '{short}', 99101, 'names here', 1440, 0, 12, 1, 1, 4000, 0, 0, 1, 0), \
         (99102, 'qeynos2', 99102, 'names there', 1440, 0, 12, 1, 1, 4000, 0, 0, 1, 0)"
            .to_string(),
        "INSERT INTO {p}instance_list (id, zone, version, is_global, start_time, duration, never_expires) VALUES (6001, 2, 0, 0, {sql_unix_time}, 3600, 1)"
            .replace("{sql_unix_time}", &eq_clock::sql_unix_time()),
    ];
    run_with_quests(
        tweaks,
        &[("global/global_player.lua", SCRIPT.to_string())],
        |st| async move {
            let sink = Arc::new(Mutex::new(Vec::<String>::new()));
            eq_log::instance().capture_console(Some(sink.clone()));
            eq_log::instance().set_settings_of(
                eq_log::Category::Discord,
                eq_log::LogSettings {
                    log_to_console: 1,
                    is_category_enabled: 1,
                    ..Default::default()
                },
            );
            let p = st.prefix.clone();
            let mut a = st.new_gm("namesfa", "Namesfa").await;
            let a_id = char_id(&st, "Namesfa").await;
            {
                let mut c = st.conn().await;
                c.query_drop(format!(
                    "INSERT INTO {p}instance_list_player (id, charid) VALUES (6001, {a_id})"
                ))
                .await
                .unwrap();
                for (id, buried) in [(95001, 1), (95002, 0)] {
                    c.query_drop(format!(
                        "INSERT INTO {p}character_corpses (id, charid, charname, zone_id, x, y, z, heading, is_buried) \
                         VALUES ({id}, {a_id}, 'Namesfa', 2, 1, 2, 3, 4, {buried})"
                    ))
                    .await
                    .unwrap();
                }
            }
            st.enter(&mut a, "Namesfa").await;
            let dummy = spawn_dummy(&mut a, 1900095, "Dummy_NamesF").await;
            // eq.discord_send with no such webhook: the zone says so
            a.say("discord");
            let mut logged = false;
            for _ in 0..40 {
                logged = sink.lock().unwrap().iter().any(|l| {
                    l.contains("Did not find valid webhook by webhook name [namesnohook]")
                });
                if logged {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(250)).await;
            }
            eq_log::instance().capture_console(None);
            assert!(logged, "the zone logs the missing webhook");
            // eq.toggle_spawn_event: the event of this zone and the one of another zone are enabled (strict for the first)
            a.say("toggleon");
            for (id, want) in [(99101, (1u8, 1u8)), (99102, (1, 0))] {
                let q = format!("SELECT enabled, strict FROM {p}spawn_events WHERE id = {id}");
                assert_eq!(until(&st, q, Some(want)).await, Some(want), "event {id} on");
            }
            a.say("toggleoff");
            let q = format!("SELECT enabled, strict FROM {p}spawn_events WHERE id = 99101");
            assert_eq!(until(&st, q, Some((0u8, 0u8))).await, Some((0, 0)));
            // eq.clear_opcode: the consider is not answered and the script hears it as unhandled; eq.map_opcodes
            // gives the handler back
            let replies = a.op_count(ops::OP_Consider);
            consider(&a, dummy);
            assert!(
                a.wait_op(ops::OP_Consider, replies, Duration::from_secs(5))
                    .await,
                "a consider is answered"
            );
            a.say("clear");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let replies = a.op_count(ops::OP_Consider);
            consider(&a, dummy);
            assert!(
                !a.wait_op(ops::OP_Consider, replies, Duration::from_secs(4))
                    .await,
                "a cleared opcode is not answered"
            );
            let q =
                format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%namesf:unhandled'");
            assert_eq!(
                until(&st, q, Some("1".to_string())).await.as_deref(),
                Some("1"),
                "the script hears the cleared opcode"
            );
            a.say("map");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let replies = a.op_count(ops::OP_Consider);
            consider(&a, dummy);
            assert!(
                a.wait_op(ops::OP_Consider, replies, Duration::from_secs(5))
                    .await,
                "a mapped opcode is answered again"
            );
            // eq.summon_all_player_corpses: both corpses (the buried one too) come to the point
            a.say("corpses");
            let q = format!(
                "SELECT COUNT(*) FROM {p}character_corpses WHERE charid = {a_id} AND is_buried = 0 \
                 AND x = 111 AND y = 222 AND z = 3 AND heading = 64"
            );
            assert_eq!(
                until(&st, q, Some(2u64)).await,
                Some(2),
                "the corpses moved"
            );
            a.wait_until(
                |m| {
                    m.spawns
                        .values()
                        .filter(|s| s.info.name.contains("Namesfa"))
                        .count()
                        >= 2
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the corpses stand in the zone");
            // the flags: a group member and a raid member join the instance of the leader
            let mut b = st.new_character("namesfb", "Namesfb").await;
            let b_id = char_id(&st, "Namesfb").await;
            st.enter(&mut b, "Namesfb").await;
            let mut ev = b.events();
            a.group_invite("Namesfb");
            ev.wait_for(
                |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
                Duration::from_secs(10),
            )
            .await
            .expect("the group invite");
            b.group_accept("Namesfa");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            b.say("flaggroup");
            let q = format!(
                "SELECT COUNT(*) FROM {p}instance_list_player WHERE id = 6001 AND charid = {b_id}"
            );
            assert_eq!(
                until(&st, q.clone(), Some(1u64)).await,
                Some(1),
                "group flag"
            );
            st.conn()
                .await
                .query_drop(format!(
                    "DELETE FROM {p}instance_list_player WHERE charid = {b_id}"
                ))
                .await
                .unwrap();
            a.group_disband();
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            a.raid_invite("Namesfb");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            b.raid_accept("Namesfa");
            a.wait_until(|m| m.raid.contains_key("Namesfb"), Duration::from_secs(10))
                .await
                .expect("the raid forms");
            b.say("flagraid");
            assert_eq!(until(&st, q, Some(1u64)).await, Some(1), "raid flag");
            // eq.rename
            a.say("rename");
            a.wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t == "Successfully renamed to Namesfnew.")
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the rename is answered");
            let q = format!("SELECT COUNT(*) FROM {p}character_data WHERE name = 'Namesfnew'");
            assert_eq!(
                until(&st, q, Some(1u64)).await,
                Some(1),
                "the new name is saved"
            );
        },
    );
}
