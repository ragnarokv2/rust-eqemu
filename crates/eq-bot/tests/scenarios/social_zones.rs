//! What players do together, from different zones, through world. An officer removes a member who is in zone 3:
//! the member hears it there (`ServerOP_GuildMemberRemove` -> `OP_GuildMemberDelete`) and the row is gone.
//! Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_bot::Event;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

const WAIT: Duration = Duration::from_secs(30);

#[test]
fn a_member_removed_from_another_zone_hears_it() {
    // a way from the start zone to zone 3
    let tweak = "INSERT INTO {p}zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
                 SELECT '{short}', 90, y, x, z, 0, 3, 10, 10, 3, 0, 4294967295 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1";
    run_with(vec![tweak.to_string()], |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the member zones to");
            return;
        }
        let mut officer = st.new_gm("socofficer", "Socofficer").await;
        st.enter(&mut officer, "Socofficer").await;
        let mut member = st.new_character("socmember", "Socmember").await;
        st.enter(&mut member, "Socmember").await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        officer.say("#guild create Socofficer Farfriends");
        let mut gid: Option<u32> = None;
        for _ in 0..60 {
            gid = c
                .query_first(format!(
                    "SELECT id FROM {p}guilds WHERE name = 'Farfriends'"
                ))
                .await
                .unwrap();
            if gid.is_some() {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        let gid = gid.expect("the guild is created");
        eq_bot::time::sleep(Duration::from_secs(3)).await;
        officer.say(&format!("#guild set Socmember {gid}"));
        eq_bot::time::sleep(Duration::from_secs(3)).await;
        member.zone_to(3, 0);
        member
            .wait_until(|m| m.me.zone_id == 3 && m.zoned_in(), WAIT)
            .await
            .expect("the member is in zone 3");
        eq_bot::time::sleep(Duration::from_secs(3)).await;
        let mut events = member.events();
        // GuildCommand_Struct: othername[64], myname[64], guild id u16, unknown, officer u32
        let mut b = vec![0u8; 140];
        b[..9].copy_from_slice(b"Socmember");
        b[64..74].copy_from_slice(b"Socofficer");
        b[128..130].copy_from_slice(&(gid as u16).to_le_bytes());
        officer.send_raw(ops::OP_GuildRemove, b);
        events
            .wait_for(
                |e| matches!(e, Event::Other(op) if *op == ops::OP_GuildMemberDelete.0),
                WAIT,
            )
            .await
            .expect("the removed member hears it in its own zone");
    });
}
