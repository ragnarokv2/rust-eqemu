//! A character that zones into a zone which has just emptied and goes to sleep still arrives.

use std::time::Duration;

use mysql_async::prelude::Queryable;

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

/// Leave the start zone and ask to come back, once per trip `(after, slow)`: ask `after` ms after leaving, then
/// take `slow` ms from the accepted request to world. The client also waits `connect_delay` between world naming
/// the zone server and connecting to it.
async fn returns(st: Stack, connect_delay: Duration, trips: &[(u64, u64)]) {
    if st.zid == 3 {
        eq_bot::skip("the start zone is the test zone");
        return;
    }
    let mut failed = vec![];
    let mut bot = None;
    for (i, &(ms, slow)) in trips.iter().enumerate() {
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
        b.slow_return(Duration::ZERO);
        let left = eq_clock::Instant::now();
        b.zone_to(3, 0);
        b.wait_until(
            |m| m.me.zone_id == 3 && m.zoned_in(),
            Duration::from_secs(30),
        )
        .await
        .expect("zone 3");
        eq_clock::sleep_until(left + Duration::from_millis(ms)).await;
        let asked = left.elapsed();
        let mut events = b.events();
        b.slow_return(Duration::from_millis(slow));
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
const AROUND: [(u64, u64); 3] = [(4750, 0), (5000, 0), (5250, 0)];

/// The request is accepted while the zone is up and the client shows up 3 to 10 s later: inside the delay the
/// accepted request restarted, and after it.
const SLOW: [(u64, u64); 3] = [(3000, 4000), (4900, 3000), (3000, 10_000)];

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
        returns(st, Duration::from_millis(1500), &[(4200, 0)]).await
    });
}

#[test]
fn zone_sleep_client_still_on_the_way_hosted() {
    run_with(tweaks(true), |st| async move {
        returns(st, Duration::from_millis(1500), &[(4200, 0)]).await
    });
}

#[test]
fn zone_sleep_slow_return() {
    run_with(tweaks(false), |st| async move {
        returns(st, Duration::from_millis(150), &SLOW).await
    });
}

#[test]
fn zone_sleep_slow_return_hosted() {
    run_with(tweaks(true), |st| async move {
        returns(st, Duration::from_millis(150), &SLOW).await
    });
}

/// The request comes while the zone saves, after world agreed to it: world holds the client until the zone is
/// gone and boots it again.
#[test]
fn zone_sleep_asks_while_saving() {
    run_with(slow(false), |st| async move {
        returns(st, Duration::from_millis(150), &[(6000, 0)]).await
    });
}

#[test]
fn zone_sleep_asks_while_saving_hosted() {
    run_with(slow(true), |st| async move {
        returns(st, Duration::from_millis(150), &[(6000, 0)]).await
    });
}

/// Two members of an instance log in from character select, the first while the emptied instance saves, the second
/// just as that ends (when it boots again): one copy of it runs, and the corpse in it is there once.
async fn two_logins(st: Stack) {
    if st.zid == 3 {
        eq_bot::skip("the start zone is the test zone");
        return;
    }
    const NAMES: [&str; 3] = ["Napbota", "Napbotb", "Napbotc"];
    let mut bots = vec![];
    for name in NAMES {
        let user = name.to_lowercase();
        bots.push(st.new_character_with(st.config(), &user, name).await);
    }
    let (p, zid) = (st.prefix.clone(), st.zid);
    let mut c = st.conn().await;
    let mut sql = vec![format!(
        "INSERT INTO {p}instance_list (id, zone, version, is_global, start_time, duration, never_expires) \
         VALUES (6001, {zid}, 0, 0, {}, 3600, 1)",
        eq_clock::sql_unix_time()
    )];
    for name in NAMES {
        sql.push(format!(
            "INSERT INTO {p}instance_list_player (id, charid) SELECT 6001, id FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    sql.push(format!(
        "UPDATE {p}character_data SET zone_instance = 6001 WHERE name LIKE 'Napbot%'"
    ));
    // dated back: a corpse loaded in the second of its death decays at once, as in C++
    sql.push(format!(
        "INSERT INTO {p}character_corpses (charid, charname, zone_id, instance_id, x, y, z, time_of_death) \
         SELECT id, name, {zid}, 6001, x, y, z, {} - INTERVAL 1 MINUTE FROM {p}character_data WHERE name = 'Napbota'",
        eq_clock::sql_now()
    ));
    sql.push(format!(
        "INSERT INTO {p}character_corpse_items (corpse_id, equip_slot, item_id, charges) \
         SELECT id, 22, 1001, 1 FROM {p}character_corpses WHERE instance_id = 6001"
    ));
    for q in sql {
        c.query_drop(&q)
            .await
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }

    let mut third = bots.pop().unwrap();
    let mut second = bots.pop().unwrap();
    let mut first = bots.pop().unwrap();
    st.enter(&mut first, NAMES[0]).await;
    let left = eq_clock::Instant::now();
    first.zone_to(3, 0);
    first
        .wait_until(
            |m| m.me.zone_id == 3 && m.zoned_in(),
            Duration::from_secs(30),
        )
        .await
        .expect("zone 3");
    // shutdowndelay 5000, then 3000 ms of saving (`@slow_shutdown`), then the next boot, held
    // open by a lock on a table only a boot reads
    let at = |ms| left + Duration::from_millis(ms);
    let mut lock = st.conn().await;
    tokio::join!(
        async {
            eq_clock::sleep_until(at(6500)).await;
            lock.query_drop(format!("LOCK TABLES {p}traps WRITE"))
                .await
                .expect("lock");
            eq_clock::sleep_until(at(10_500)).await;
            lock.query_drop("UNLOCK TABLES").await.expect("unlock");
        },
        async {
            eq_clock::sleep_until(at(5600)).await;
            st.enter(&mut second, NAMES[1]).await;
        },
        async {
            eq_clock::sleep_until(at(9200)).await;
            st.enter(&mut third, NAMES[2]).await;
        }
    );
    let sees = |m: &eq_bot::model::Model, name: &str| {
        m.spawns.values().any(|s| s.info.name.starts_with(name))
    };
    second
        .wait_until(move |m| sees(m, NAMES[2]), Duration::from_secs(10))
        .await
        .expect("the second sees the third: one copy of the instance runs");
    third
        .wait_until(move |m| sees(m, NAMES[1]), Duration::from_secs(10))
        .await
        .expect("the third sees the second: one copy of the instance runs");
    for (bot, name) in [(&second, NAMES[1]), (&third, NAMES[2])] {
        let corpses: Vec<String> = bot
            .model()
            .spawns
            .values()
            .filter(|s| s.info.name.contains("corpse"))
            .map(|s| s.info.name.clone())
            .collect();
        assert_eq!(corpses.len(), 1, "{name} sees {corpses:?}");
    }
    let rows: Option<(u32, u32)> = c
        .query_first(format!(
            "SELECT COUNT(DISTINCT c.id), COUNT(i.corpse_id) FROM {p}character_corpses c \
             LEFT JOIN {p}character_corpse_items i ON i.corpse_id = c.id WHERE c.instance_id = 6001"
        ))
        .await
        .unwrap();
    assert_eq!(rows, Some((1, 1)), "corpse rows, item rows");
}

fn slow(hosted: bool) -> Vec<String> {
    let mut t = tweaks(hosted);
    t.push("@slow_shutdown=3000".into());
    t
}

#[test]
fn zone_sleep_two_logins_one_instance() {
    run_with(slow(false), |st| async move { two_logins(st).await });
}

#[test]
fn zone_sleep_two_logins_one_instance_hosted() {
    run_with(slow(true), |st| async move { two_logins(st).await });
}

/// The C++ default `Zone:KillProcessOnDynamicShutdown` with a launcher that starts the process again.
#[test]
fn zone_sleep_sweep_process_ends() {
    let mut t = tweaks(false);
    t.push("@launcher".into());
    run_with(t, |st| async move {
        returns(st, Duration::from_millis(150), &AROUND).await
    });
}
