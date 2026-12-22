//! A character that zones into a zone which has just emptied and goes to sleep still arrives.

use std::time::Duration;

use crate::common::{Stack, run_with};

/// A line at the start point to zone 3 and one back from the arrival point there to the start point;
/// empty zones shut down after 5 s.
fn tweaks(hosted: bool) -> Vec<String> {
    let cols = "(zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask)";
    let mut t = vec![
        format!(
            "INSERT INTO {{p}}zone_points {cols} SELECT '{{short}}', 90, y, x, z, 0, 3, 10, 10, 3, 0, 4294967295 \
             FROM {{p}}start_zones WHERE zone_id = {{zid}} LIMIT 1"
        ),
        format!(
            "INSERT INTO {{p}}zone_points {cols} SELECT z.short_name, 90, 10, 10, 3, 0, {{zid}}, s.y, s.x, s.z, 0, 4294967295 \
             FROM {{p}}zone z, (SELECT x, y, z FROM {{p}}start_zones WHERE zone_id = {{zid}} LIMIT 1) s \
             WHERE z.zoneidnumber = 3 AND z.version = 0"
        ),
        "UPDATE {p}zone SET shutdowndelay = 5000".into(),
    ];
    if hosted {
        t.push("@hosted".into());
    }
    t
}

/// Leave the start zone and come back `after` later, once per entry; the client waits `connect_delay`
/// between world naming the zone server and connecting to it.
async fn returns(st: Stack, connect_delay: Duration, after: &[u64]) {
    if st.zid == 3 {
        eq_bot::skip("the start zone is the test zone");
        return;
    }
    let mut failed = vec![];
    let mut bot = None;
    for (i, &ms) in after.iter().enumerate() {
        let name = format!("Napbot{}", (b'a' + i as u8) as char);
        let b = match bot.take() {
            Some(b) => b,
            None => {
                let mut cfg = st.config();
                cfg.zone_connect_delay = connect_delay;
                let user = name.to_lowercase();
                let mut b = st.new_character_with(cfg, &user, &name).await;
                st.enter(&mut b, &name).await;
                b
            }
        };
        let left = tokio::time::Instant::now();
        b.zone_to(3, 0);
        b.wait_until(
            |m| m.me.zone_id == 3 && m.zoned_in(),
            Duration::from_secs(30),
        )
        .await
        .expect("zone 3");
        tokio::time::sleep_until(left + Duration::from_millis(ms)).await;
        let asked = left.elapsed();
        let mut events = b.events();
        b.zone_to(st.zid as u16, 0);
        let zid = st.zid;
        let back = b
            .wait_until(
                move |m| u32::from(m.me.zone_id) == zid && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await;
        match back {
            Ok(()) => {
                eprintln!(
                    "zone_sleep: asked {asked:?} after leaving: arrived after {:?}",
                    left.elapsed() - asked
                );
                bot = Some(b);
            }
            Err(_) => {
                let mut seen = vec![];
                while let Ok(e) = events.wait_for(|_| true, Duration::ZERO).await {
                    let e = format!("{e:?}");
                    if e.starts_with("ZoneServer") || e.starts_with("Disconnected") {
                        seen.push(e);
                    }
                }
                eprintln!("zone_sleep: asked {asked:?} after leaving: NEVER ARRIVED {seen:?}");
                failed.push(ms);
            }
        }
    }
    assert!(
        failed.is_empty(),
        "never arrived when asking at {failed:?} ms"
    );
}

/// Just before, at and after the end of the shutdown delay.
const AROUND: [u64; 3] = [4750, 5000, 5250];

#[test]
fn zone_sleep_sweep() {
    run_with(tweaks(false), |st| async move {
        returns(st, Duration::from_millis(150), &AROUND).await
    });
}

#[test]
fn zone_sleep_sweep_hosted() {
    run_with(tweaks(true), |st| async move {
        returns(st, Duration::from_millis(150), &AROUND).await
    });
}

/// The zone's shutdown falls between world's answer and the client's connect.
#[test]
fn zone_sleep_client_still_on_the_way() {
    run_with(tweaks(false), |st| async move {
        returns(st, Duration::from_millis(1500), &[4200]).await
    });
}

#[test]
fn zone_sleep_client_still_on_the_way_hosted() {
    run_with(tweaks(true), |st| async move {
        returns(st, Duration::from_millis(1500), &[4200]).await
    });
}
