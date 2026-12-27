//! Tests of shared tasks.

use super::*;

fn entry(id: u32, step: i32, req: i32, optional: bool, done: bool) -> ActivityEntry {
    ActivityEntry {
        activity_id: id,
        done_count: 0,
        max_done_count: 1,
        updated_time: 0,
        completed_time: 0,
        req_activity_id: req,
        step,
        optional,
        state: if done {
            ActState::Completed
        } else {
            ActState::Hidden
        },
    }
}

/// Activities in sequence: one at a time; all done is a complete task; an optional one is not needed.
#[test]
fn the_active_elements_follow_the_sequence_and_completion() {
    let state = vec![entry(0, 0, -1, false, false), entry(1, 0, -1, false, false)];
    assert_eq!(active_elements(&state), (false, vec![0]));
    let state = vec![entry(0, 0, -1, false, true), entry(1, 0, -1, false, false)];
    assert_eq!(active_elements(&state), (false, vec![1]));
    let state = vec![entry(0, 0, -1, false, true), entry(1, 0, -1, true, false)];
    assert!(
        active_elements(&state).0,
        "an optional activity is not needed"
    );
    let state = vec![entry(0, 1, -1, false, false), entry(1, 1, -1, false, false)];
    assert_eq!(
        active_elements(&state),
        (false, vec![0, 1]),
        "one step: both"
    );
}

/// An unanswered invitation is replaced by the next one and goes with its task.
#[test]
fn invitations_do_not_pile_up() {
    let mut s = SharedTasks::default();
    for _ in 0..50 {
        s.queue_invitation(1, 7);
    }
    s.queue_invitation(2, 7);
    s.queue_invitation(2, 8);
    assert_eq!(s.invitations.len(), 2, "one per player");
    s.drop_invitations_of_task(2);
    assert!(s.invitations.is_empty(), "gone with the task");
}

/// A player who leaves the zone without answering is no longer invited: an invitation left
/// behind refused every later one ("already invited") until its task ended.
#[test]
fn leaving_the_zone_withdraws_the_invitation() {
    let cfg = crate::config::Config::parse(
        r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
    )
    .unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut w = World::new(
        cfg,
        crate::rules::Rules::default(),
        crate::db::Db::offline(),
        tx,
    );
    w.shared_tasks.queue_invitation(1, 7);
    w.shared_tasks.queue_invitation(1, 8);
    w.shared_task_remove_invitation(7);
    let left: Vec<u32> = w
        .shared_tasks
        .invitations
        .iter()
        .map(|i| i.character_id)
        .collect();
    assert_eq!(left, [8]);
}

/// What world writes about a shared task is what a zone reads: CZMessage_Struct and
/// CZClientMessageString_Struct, both packed. Before, the CZMessage was written with padding.
#[test]
fn a_zone_reads_the_texts_world_sends() {
    let cfg = crate::config::Config::parse(
        r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
    )
    .unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut w = World::new(
        cfg,
        crate::rules::Rules::default(),
        crate::db::Db::offline(),
        tx,
    );
    let mut rx = crate::adventure::tests::add_zone(&mut w, 1, 1, 0);
    let mut c = crate::cle::Cle::blank(1);
    (c.char_id, c.name, c.server) = (7, b"Alice".to_vec(), Some(1));
    w.cles.push(c);
    let mut sent = || {
        let f = rx.try_recv().unwrap();
        let (op, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
        (op, b.to_vec())
    };

    w.st_message(7, 13, "Too low.");
    let (op, b) = sent();
    assert_eq!(
        rust_zone::czww::parse(op, &b),
        Some(rust_zone::czww::Msg {
            who: rust_zone::czww::Who::Name("Alice".into()),
            what: rust_zone::czww::What::Message {
                typ: 13,
                text: "Too low.".into()
            },
        })
    );

    w.st_message_id(7, 13, 8951, &["Bob", "Quest"]);
    let (op, b) = sent();
    assert_eq!(op, rust_zone::czww::OP_CZ_CLIENT_MESSAGE_STRING);
    assert_eq!(
        rust_zone::czww::client_message_string(&b),
        Some(("Alice".into(), 13, 8951, vec![&b"Bob"[..], &b"Quest"[..]]))
    );
}

#[test]
fn the_member_list_is_a_cereal_binary_vector() {
    let b = World::st_serialize_members(&[Member {
        character_id: 7,
        name: "Ab".into(),
        is_leader: true,
    }]);
    let mut want = 1u64.to_le_bytes().to_vec();
    want.extend(7u32.to_le_bytes());
    want.extend(2u64.to_le_bytes());
    want.extend(b"Ab");
    want.push(1);
    assert_eq!(b, want);
}

#[test]
fn timer_texts_fill_their_holes() {
    assert_eq!(
        timer_text(task_str::PLAYER_REQUEST_TIMER, &["Bob", "1", "2", "3"]),
        "You may not request this shared task because Bob must wait 1d:2h:3m before they can request another task of this type."
    );
    assert_eq!(dhm(90_061), ["1", "1", "1"].map(String::from));
}

/// The cereal archive a zone's `CreateTaskDynamicZone` sends.
fn cereal_request() -> Vec<u8> {
    let mut b = vec![];
    let s = |b: &mut Vec<u8>, t: &str| {
        b.extend((t.len() as u64).to_le_bytes());
        b.extend(t.as_bytes());
    };
    for v in [0u32, 2, 0, 1, 3, 6] {
        b.extend(v.to_le_bytes()); // id, zone, instance, version, min, max
    }
    b.extend(9i32.to_le_bytes()); // switch id
    b.extend([0u8, 1, 0, 0, 0]); // never expires, has zone in, statuses, locked, replay
    s(&mut b, "The Hall");
    s(&mut b, "");
    b.extend(0u32.to_le_bytes()); // leader id
    s(&mut b, "");
    b.extend(0u32.to_le_bytes()); // leader status
    b.extend(4u32.to_le_bytes()); // Mission
    for l in [
        [2.0f32, 1.0, 2.0, 3.0, 0.0],
        [3.0, 4.0, 5.0, 6.0, 7.0],
        [0.0, 8.0, 9.0, 10.0, 11.0],
    ] {
        b.extend((l[0] as u32).to_le_bytes());
        for f in &l[1..] {
            b.extend(f.to_le_bytes());
        }
    }
    b.extend(3600i64.to_le_bytes());
    b
}

#[test]
fn a_task_dz_request_is_read_from_its_cereal_archive() {
    let blob = cereal_request();
    let r = crate::dz_mgr::parse_dz_request(&blob).unwrap();
    assert_eq!((r.kind, r.zone_id, r.version, r.switch_id), (4, 2, 1, 9));
    assert_eq!((r.min_players, r.max_players, r.duration), (3, 6, 3600));
    assert_eq!(r.name, "The Hall");
    assert!(r.has_zone_in);
    assert_eq!((r.safe_return.zone_id, r.safe_return.heading), (3, 7.0));
    assert_eq!(r.zone_in.z, 10.0);
    // a cut archive is refused, never a panic
    for n in 0..blob.len() {
        let _ = crate::dz_mgr::parse_dz_request(&blob[..n]);
    }
    assert!(crate::dz_mgr::parse_dz_request(&blob[..blob.len() - 1]).is_none());
}

const SCRATCH: &str = "zz_rustworld_";
const DZ_TABLES: [&str; 6] = [
    "instance_list",
    "instance_list_player",
    "dynamic_zones",
    "dynamic_zone_members",
    "dynamic_zone_templates",
    "shared_task_dynamic_zones",
];

async fn scalar(w: &World, sql: String) -> Vec<i64> {
    w.db.rows(&sql)
        .await
        .iter()
        .filter_map(|r| r.get::<Option<i64>, _>(0).flatten())
        .collect()
}

/// The members of the shared tasks cannot be read (here: a column is gone). The load takes nothing
/// over and the process tick deletes nothing; before, the task was read without members and the
/// first tick deleted its rows. When the read works again the tick loads the task with its member.
#[test]
fn a_failed_load_deletes_no_shared_task_and_is_tried_again() {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set, skipping the shared task load test");
        return;
    };
    crate::run_big_stack(async move {
        let Ok(opts) =
            eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
        else {
            eprintln!("no database config, skipping the shared task load test");
            return;
        };
        let pool = mysql_async::Pool::new(opts);
        let Ok(mut c) = pool.get_conn().await else {
            eq_db_repos::conn::database_unreachable("the shared task load test");
        };
        use mysql_async::prelude::Queryable;
        let prefix = format!("{SCRATCH}load{}_", std::process::id());
        const TABLES: [&str; 7] = [
            "tasks",
            "task_activities",
            "shared_tasks",
            "shared_task_members",
            "shared_task_activity_state",
            "shared_task_dynamic_zones",
            "character_data",
        ];
        for t in TABLES {
            c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                .await
                .unwrap();
            c.query_drop(format!("CREATE TABLE {prefix}{t} LIKE {t}"))
                .await
                .unwrap();
        }
        let cfg = crate::config::Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
                "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
                "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
                "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let db = crate::db::Db::with_scratch_prefix(pool.clone(), &prefix);
        let mut w = World::new(cfg, crate::rules::Rules::default(), db, tx);
        w.db.repo::<Tasks>()
            .insert_many(
                &mut c,
                &[Tasks {
                    id: 900,
                    r#type: TASK_TYPE_SHARED,
                    enabled: 1,
                    ..Default::default()
                }],
            )
            .await
            .unwrap();
        w.db.repo::<TaskActivities>()
            .insert_many(
                &mut c,
                &[TaskActivities {
                    taskid: 900,
                    goalcount: 3,
                    ..Default::default()
                }],
            )
            .await
            .unwrap();
        c.query_drop(format!(
            "INSERT INTO {prefix}shared_tasks (id, task_id, accepted_time, expire_time, is_locked) \
                 VALUES (55, 900, NOW(), NOW() + INTERVAL 1 HOUR, 0)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
                "INSERT INTO {prefix}shared_task_activity_state (shared_task_id, activity_id, done_count) VALUES (55, 0, 1)"
            ))
            .await
            .unwrap();
        let members = format!("{prefix}shared_task_members");
        let add_member = format!(
            "INSERT INTO {members} (shared_task_id, character_id, is_leader) VALUES (55, 11, 1)"
        );
        c.query_drop(&add_member).await.unwrap();
        let stored = || format!("SELECT COUNT(*) FROM {prefix}shared_tasks");

        // the members table loses a column: its read fails (not as a table that is missing)
        c.query_drop(format!("ALTER TABLE {members} DROP COLUMN is_leader"))
            .await
            .unwrap();
        w.shared_tasks_load().await;
        assert!(w.shared_tasks.unread && w.shared_tasks.tasks.is_empty());
        w.shared_tasks.process_timer.trigger();
        w.shared_tasks_process().await;
        assert!(w.shared_tasks.unread, "the retry failed as well");
        assert_eq!(scalar(&w, stored()).await, [1], "the task is still stored");

        // the read works again: the next tick loads the task, with its member and its state
        c.query_drop(format!(
            "ALTER TABLE {members} ADD COLUMN is_leader tinyint(4) NOT NULL DEFAULT 1"
        ))
        .await
        .unwrap();
        w.shared_tasks.process_timer.trigger();
        w.shared_tasks_process().await;
        assert!(!w.shared_tasks.unread);
        // a save whose insert fails keeps the stored members
        c.query_drop(format!(
            "ALTER TABLE {members} ADD CONSTRAINT zz_member CHECK (character_id <> 999)"
        ))
        .await
        .unwrap();
        w.shared_tasks.tasks[0].members.push(Member {
            character_id: 999,
            name: String::new(),
            is_leader: false,
        });
        w.st_save_members(&w.shared_tasks.tasks[0]).await;
        let kept = format!("SELECT COUNT(*) FROM {members}");
        assert_eq!(scalar(&w, kept).await, [1], "the stored member stays");
        w.shared_tasks.tasks[0].members.pop();
        let t = &w.shared_tasks.tasks[0];
        assert_eq!((t.id, t.members.len(), t.state.len()), (55, 1, 1));

        assert_eq!(t.members[0].character_id, 11);
        assert_eq!(t.state[0].done_count, 1);
        assert_eq!(scalar(&w, stored()).await, [1]);

        // a table that does not exist holds nothing: the load is done, with no shared task
        c.query_drop(format!("DROP TABLE {members}")).await.unwrap();
        w.shared_tasks_load().await;
        assert!(!w.shared_tasks.unread);

        for t in TABLES {
            c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                .await
                .unwrap();
        }
        drop(c);
        let _ = pool.disconnect().await;
    });
}

/// A shared task with a dynamic zone template: the dynamic zone is made for its members, a new member is
/// added, a removed member loses the instance, the leader follows the task and the end empties it.
#[test]
fn a_shared_task_dz_follows_the_task_members() {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set, skipping the shared task dz test");
        return;
    };
    crate::run_big_stack(async move {
        let Ok(opts) =
            eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
        else {
            eprintln!("no database config, skipping the shared task dz test");
            return;
        };
        let pool = mysql_async::Pool::new(opts);
        let Ok(mut c) = pool.get_conn().await else {
            eq_db_repos::conn::database_unreachable("the shared task dz test");
        };
        use mysql_async::prelude::Queryable;
        let prefix = format!("{SCRATCH}{}_", std::process::id());
        for t in DZ_TABLES {
            c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                .await
                .unwrap();
            c.query_drop(format!("CREATE TABLE {prefix}{t} LIKE {t}"))
                .await
                .unwrap();
        }
        c.query_drop(format!(
                "INSERT INTO {prefix}dynamic_zone_templates (id, zone_id, zone_version, name, min_players, max_players, duration_seconds, dz_switch_id, compass_zone_id, return_zone_id, return_x, override_zone_in) VALUES (5, 2, 0, 'Test Mission', 1, 6, 1800, 77, 0, 3, 12.5, 0)"
            ))
            .await
            .unwrap();
        let cfg = crate::config::Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
                "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
                "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
                "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let db = crate::db::Db::with_scratch_prefix(pool.clone(), &prefix);
        let mut w = World::new(cfg, crate::rules::Rules::default(), db, tx);
        let task = Tasks {
            id: 900,
            min_players: 1,
            max_players: 6,
            duration: 3600,
            dz_template_id: 5,
            ..Default::default()
        };
        let member = |id, name: &str, leader| Member {
            character_id: id,
            name: name.into(),
            is_leader: leader,
        };
        w.shared_tasks.tasks.push(SharedTask {
            id: 55,
            task_id: 900,
            accepted_time: 0,
            expire_time: 0,
            completion_time: 0,
            is_locked: false,
            task,
            state: vec![],
            members: vec![member(11, "Aa", true), member(12, "Bb", false)],
            member_history: vec![],
            dynamic_zone_ids: vec![],
            terminate_timer: Timer::disabled(0),
        });

        // the template makes the dynamic zone, for both members, as a mission with the longer duration
        w.st_load_dz_template(55).await;
        let dz = w.shared_tasks.tasks[0].dynamic_zone_ids.clone();
        assert_eq!(dz.len(), 1);
        let dz = dz[0];
        let dzt = |t: &str| format!("{prefix}{t}");
        assert_eq!(
            scalar(
                &w,
                format!("SELECT type FROM {} WHERE id = {dz}", dzt("dynamic_zones"))
            )
            .await,
            [i64::from(crate::dz_mgr::DZ_TYPE_MISSION)]
        );
        assert_eq!(
            scalar(
                &w,
                format!(
                    "SELECT leader_id FROM {} WHERE id = {dz}",
                    dzt("dynamic_zones")
                )
            )
            .await,
            [11]
        );
        let inst = scalar(
            &w,
            format!(
                "SELECT instance_id FROM {} WHERE id = {dz}",
                dzt("dynamic_zones")
            ),
        )
        .await[0];
        assert_eq!(
            scalar(
                &w,
                format!(
                    "SELECT duration FROM {} WHERE id = {inst}",
                    dzt("instance_list")
                )
            )
            .await,
            [3600]
        );
        assert_eq!(
            scalar(
                &w,
                format!(
                    "SELECT zone FROM {} WHERE id = {inst}",
                    dzt("instance_list")
                )
            )
            .await,
            [2]
        );
        let players = || {
            format!(
                "SELECT charid FROM {prefix}instance_list_player WHERE id = {inst} ORDER BY charid"
            )
        };
        assert_eq!(scalar(&w, players()).await, [11, 12]);
        assert_eq!(
            scalar(
                &w,
                format!(
                    "SELECT dynamic_zone_id FROM {} WHERE shared_task_id = 55",
                    dzt("shared_task_dynamic_zones")
                )
            )
            .await,
            [i64::from(dz)]
        );

        // a new member enters (once), a removed member loses the instance
        assert!(w.dz_add_member(dz, 13).await);
        assert!(!w.dz_add_member(dz, 13).await);
        assert_eq!(scalar(&w, players()).await, [11, 12, 13]);
        w.st_remove_player(0, 12).await;
        assert_eq!(scalar(&w, players()).await, [11, 13]);
        assert_eq!(
                scalar(&w, format!("SELECT character_id FROM {} WHERE dynamic_zone_id = {dz} ORDER BY character_id", dzt("dynamic_zone_members"))).await,
                [11, 13]
            );
        assert!(!w.dz_remove_member(dz, 12).await, "not a member any more");

        // the leader follows the task; a non member cannot lead
        w.shared_tasks.tasks[0]
            .members
            .push(member(13, "Cc", false));
        w.st_make_leader(0, "Cc").await;
        assert_eq!(
            scalar(
                &w,
                format!(
                    "SELECT leader_id FROM {} WHERE id = {dz}",
                    dzt("dynamic_zones")
                )
            )
            .await,
            [13]
        );
        assert!(!w.dz_set_new_leader(dz, 99).await);

        // the end of the task empties the dynamic zone
        w.st_dz_remove_all(0).await;
        assert!(scalar(&w, players()).await.is_empty());
        assert!(
            scalar(
                &w,
                format!(
                    "SELECT character_id FROM {} WHERE dynamic_zone_id = {dz}",
                    dzt("dynamic_zone_members")
                )
            )
            .await
            .is_empty()
        );

        for t in DZ_TABLES {
            c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                .await
                .unwrap();
        }
        drop(c);
        pool.disconnect().await.ok();
    });
}

/// The accept is sent after the new member is saved: the zone reloads the member's state from those rows.
/// Before, it was sent first, and a zone quicker than the save found no membership.
#[test]
fn a_new_member_is_saved_before_the_zone_is_told() {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set, skipping the shared task add player test");
        return;
    };
    crate::run_big_stack(async move {
        let Ok(opts) =
            eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
        else {
            eprintln!("no database config, skipping the shared task add player test");
            return;
        };
        let pool = mysql_async::Pool::new(opts);
        let Ok(mut c) = pool.get_conn().await else {
            eq_db_repos::conn::database_unreachable("the shared task add player test");
        };
        use mysql_async::prelude::Queryable;
        let prefix = format!("{SCRATCH}add{}_", std::process::id());
        const TABLES: [&str; 2] = ["shared_task_members", "character_task_timers"];
        for t in TABLES {
            c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                .await
                .unwrap();
            c.query_drop(format!("CREATE TABLE {prefix}{t} LIKE {t}"))
                .await
                .unwrap();
        }
        let members = format!("{prefix}shared_task_members");
        c.query_drop(format!(
            "INSERT INTO {members} (shared_task_id, character_id, is_leader) VALUES (55, 11, 1)"
        ))
        .await
        .unwrap();

        let mut w = crate::zones::barter_route_tests::world();
        w.db = crate::db::Db::with_scratch_prefix(pool.clone(), &prefix);
        let mut rx = crate::zones::barter_route_tests::add_zone(&mut w, 1, 2, 0);
        let mut cle = crate::cle::Cle::blank(1);
        cle.char_id = 12;
        cle.name = b"Bb".to_vec();
        cle.server = Some(1);
        w.cles.push(cle);
        w.shared_tasks.tasks.push(SharedTask {
            id: 55,
            task_id: 900,
            accepted_time: 0,
            expire_time: 0,
            completion_time: 0,
            is_locked: false,
            task: Tasks::default(),
            state: vec![],
            members: vec![Member {
                character_id: 11,
                name: "Aa".into(),
                is_leader: true,
            }],
            member_history: vec![],
            dynamic_zone_ids: vec![],
            terminate_timer: Timer::disabled(0),
        });

        // the save is held back by another transaction's row lock
        c.query_drop("BEGIN").await.unwrap();
        c.query_drop(format!("SELECT * FROM {members} FOR UPDATE"))
            .await
            .unwrap();
        let accepted = |rx: &mut crate::zones::barter_route_tests::Rx| {
            let want = ops::SharedTaskAcceptNewTask.to_le_bytes();
            std::iter::from_fn(|| rx.try_recv().ok()).any(|p| p.windows(2).any(|b| b == want))
        };
        {
            let mut add = std::pin::pin!(w.st_add_player(0, 12, "Bb"));
            let held = tokio::time::timeout(std::time::Duration::from_secs(2), &mut add).await;
            assert!(held.is_err(), "the save waits for the lock");
            assert!(!accepted(&mut rx), "the zone was told before the save");
            c.query_drop("COMMIT").await.unwrap();
            add.await;
        }
        assert!(accepted(&mut rx), "the zone is told after the save");

        for t in TABLES {
            c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                .await
                .unwrap();
        }
        drop(c);
        pool.disconnect().await.unwrap();
    });
}
