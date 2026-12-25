//! questmgr.cpp: what a script does to where its client stands. A global player script (`global/global_player.lua`)
//! hears a word and calls `eq.safe_move` (the client goes to the zone's safe point), `eq.zone` (the client goes to the
//! named zone), `eq.zone_group` (every client of its group goes) and `eq.zone_raid` (every client of its raid
//! goes). The scenario watches the zone each client stands in and, for the safe move, where. Skips without
//! EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

const SCRIPT: &str = r#"
function event_say(e)
  if e.message == "safe" then
    eq.safe_move()
  elseif e.message == "zone" then
    eq.zone("qeynos2")
  elseif e.message == "zonegroup" then
    eq.zone_group("qeynos2")
  elseif e.message == "zoneraid" then
    -- the way back: the start zone's short name, which the scenario keeps in a data bucket
    eq.zone_raid(eq.get_data("names_back"))
  end
end
"#;

#[test]
fn a_script_sends_its_client_to_the_safe_point_and_its_group_and_raid_to_zones() {
    // the world runs two zone servers: the start zone and qeynos2
    run_with_quests(
        vec![],
        &[("global/global_player.lua", SCRIPT.to_string())],
        |st| async move {
            // the zone the script sends the group to is qeynos2 (2)
            if st.zid == 2 {
                eq_bot::skip("the start zone is the one the script sends the group to");
                return;
            }
            let p = st.prefix.clone();
            st.conn()
                .await
                .query_drop(format!(
                    "INSERT INTO {p}data_buckets (`key`, `value`, expires) VALUES ('names_back', '{}', 0)",
                    st.short
                ))
                .await
                .unwrap();
            let (sx, sy): (f32, f32) = st
                .conn()
                .await
                .query_first(format!(
                    "SELECT safe_x, safe_y FROM {p}zone WHERE zoneidnumber = {}",
                    st.zid
                ))
                .await
                .unwrap()
                .expect("the zone row");
            let mut a = st.new_character("namesda", "Namesda").await;
            st.enter(&mut a, "Namesda").await;
            let near = |m: &eq_bot::Model| (m.me.x - sx).abs() < 5.0 && (m.me.y - sy).abs() < 5.0;
            // away from the safe point (a walk of the zone's own points would not do: the client is put there)
            let (x0, y0, z0) = a.with_model(|m| (m.me.x, m.me.y, m.me.z));
            a.move_to_and_wait(x0 + 150.0, y0, z0, Duration::from_secs(150))
                .await
                .expect("walks");
            assert!(!a.with_model(near), "away from the safe point");
            a.say("safe");
            a.wait_until(near, Duration::from_secs(20))
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "no safe move to ({sx}, {sy}): {:?}",
                        a.with_model(|m| (m.me.x, m.me.y))
                    )
                });
            // eq.zone_group: a group of two goes together
            let mut b = st.new_character("namesdb", "Namesdb").await;
            st.enter(&mut b, "Namesdb").await;
            let mut ev = b.events();
            a.group_invite("Namesdb");
            ev.wait_for(
                |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
                Duration::from_secs(10),
            )
            .await
            .expect("the group invite");
            b.group_accept("Namesda");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            a.say("zonegroup");
            for who in [&a, &b] {
                who.wait_until(
                    |m| m.me.zone_id == 2 && m.zoned_in(),
                    Duration::from_secs(150),
                )
                .await
                .expect("the group zoned to qeynos2");
            }
            // eq.zone_raid: the two (no longer a group), made a raid, go together back to the start zone
            a.group_disband();
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            a.raid_invite("Namesdb");
            let mut ev = b.events();
            let _ = &mut ev;
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            b.raid_accept("Namesda");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            a.wait_until(|m| m.raid.contains_key("Namesdb"), Duration::from_secs(10))
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "no raid: {:?} {:?}",
                        a.with_model(|m| m.raid.clone()),
                        b.with_model(|m| m.raid.clone())
                    )
                });
            a.say("zoneraid");
            for who in [&a, &b] {
                who.wait_until(
                    |m| m.me.zone_id == st.zid as u16 && m.zoned_in(),
                    Duration::from_secs(150),
                )
                .await
                .unwrap_or_else(|err| {
                    panic!(
                        "the raid did not zone ({err:?}; start zone {}): {:?}",
                        st.zid,
                        who.with_model(|m| (
                            m.me.name.clone(),
                            m.me.zone_id,
                            m.zoned_in(),
                            m.texts.clone()
                        ))
                    )
                });
            }
            // eq.zone: only the one who says it goes, the other stays
            a.say("zone");
            a.wait_until(
                |m| m.me.zone_id == 2 && m.zoned_in(),
                Duration::from_secs(150),
            )
            .await
            .expect("zoned to qeynos2");
            assert_eq!(
                b.with_model(|m| m.me.zone_id),
                st.zid as u16,
                "the raid mate stays"
            );
            a.camp(Duration::from_millis(500)).await.expect("camp");
            b.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
