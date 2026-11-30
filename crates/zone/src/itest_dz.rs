//! Integration test for dynamic zones and expeditions on zz_ scratch tables: the request (members,
//! conflicts, replay timers), creation, members, lockouts, the instance expiry cleanup.

use mysql_async::prelude::Queryable;

use crate::dz_db::{Dz, DzLockout, DzMember, REPLAY_TIMER, status};
use crate::instances::unix_now;
use crate::itest::{db_pool, with_scratch};
use crate::rules::Rules;

async fn two_characters() -> Option<Vec<(u32, String)>> {
    let pool = db_pool().await?;
    let mut c = pool.get_conn().await.ok()?;
    let rows: Vec<(u32, String)> = c
        .query("SELECT id, name FROM character_data WHERE deleted_at IS NULL AND name <> '' ORDER BY id LIMIT 2")
        .await
        .ok()?;
    drop(c);
    pool.disconnect().await.ok();
    (rows.len() == 2).then_some(rows)
}

#[tokio::test]
async fn an_expedition_is_requested_created_changed_and_cleaned_up() {
    let Some(chars) = two_characters().await else {
        eprintln!("test database does not have 2 characters, skipping");
        return;
    };
    let ids = format!("{},{}", chars[0].0, chars[1].0);
    let filter = format!("id IN ({ids})");
    let tables: Vec<(&str, &str)> = vec![
        ("character_data", filter.as_str()),
        ("instance_list", ""),
        ("instance_list_player", ""),
        ("respawn_times", ""),
        ("spawn_condition_values", ""),
        ("dynamic_zones", ""),
        ("dynamic_zone_members", ""),
        ("dynamic_zone_lockouts", ""),
        ("character_expedition_lockouts", ""),
        ("character_corpses", ""),
        ("data_buckets", ""),
        ("zone_state_spawns", ""),
        ("group_id", ""),
        ("group_leaders", ""),
        ("raid_members", ""),
    ];
    let (a, b) = (chars[0].clone(), chars[1].clone());
    with_scratch(&tables, move |db| async move {
        let rules = Rules::default();
        let now = unix_now() as i64;
        let template = || Dz {
            kind: crate::dz_db::DZ_TYPE_EXPEDITION,
            name: "Test Expedition".into(),
            min_players: 2,
            max_players: 6,
            zone_id: 2,
            duration: 3600,
            ..Default::default()
        };

        // a lone character does not meet the minimum of two
        let req = db.dz_request(&template(), a.0, &a.1, false, now).await;
        assert!(!req.allowed && req.members.len() == 1);
        // ... unless a GM
        assert!(db.dz_request(&template(), a.0, &a.1, true, now).await.allowed);

        // a group of two: the leader first
        let mut c = db.conn().await.unwrap();
        c.query_drop(format!(
            "INSERT INTO {} (group_id, character_id, name, bot_id, merc_id) VALUES (9, {}, '{}', 0, 0), (9, {}, '{}', 0, 0)",
            db.t("group_id"), a.0, a.1, b.0, b.1
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "INSERT INTO {} SET gid = 9, leadername = '{}', marknpc = '', leadershipaa = '', maintank = '', assist = '', puller = '', mentoree = '', mentor_percent = 0",
            db.t("group_leaders"), b.1
        ))
        .await
        .unwrap();
        drop(c);
        let req = db.dz_request(&template(), a.0, &a.1, false, now).await;
        assert!(req.allowed, "{:?}", req.messages);
        assert_eq!(req.leader_name, b.1);
        assert_eq!(req.members.iter().map(|m| m.id).collect::<Vec<_>>(), vec![b.0, a.0]);

        // create it
        let mut dz = template();
        dz.leader = DzMember { id: req.leader_id, name: req.leader_name.clone(), status: status::ONLINE };
        let id = db.dz_create(&mut dz, &rules).await;
        assert!(id > 0 && dz.instance_id > 0);
        for m in &req.members {
            db.dz_add_member(&dz, m.id).await;
        }
        let lockout = DzLockout {
            expedition: dz.name.clone(),
            event: "Boss".into(),
            expire_time: now + 600,
            duration: 600,
            uuid: dz.uuid.clone(),
        };
        db.dz_save_lockouts(id, std::slice::from_ref(&lockout)).await;
        let loaded = db.dz_load(id).await.expect("the new dynamic zone");
        assert_eq!(loaded.name, "Test Expedition");
        assert_eq!(loaded.leader.name, b.1);
        assert_eq!(loaded.members.len(), 2);
        assert!(loaded.has_lockout("Boss", now));
        assert!(db.check_instance_by_char_id(dz.instance_id as u16, a.0).await);
        assert!(loaded.seconds_remaining(now) > 3500);

        // both belong to an expedition now: a second request is refused
        let again = db.dz_request(&template(), a.0, &a.1, false, now).await;
        assert!(!again.allowed);
        assert!(again.messages.iter().any(|m| matches!(m, crate::dz_db::RequestMessage::Text(t) if t.contains("already belongs"))));

        // settings
        db.dz_set_locked(id, true).await;
        db.dz_set_replay_on_join(id, true).await;
        db.dz_set_switch_id(id, 7).await;
        let l = db.dz_load(id).await.unwrap();
        assert!(l.locked && l.replay_on_join && l.switch_id == 7);

        // a replay timer of a character blocks a new request for it
        db.dz_remove_all_members(&dz).await;
        assert!(db.dz_load(id).await.unwrap().members.is_empty());
        db.dz_add_character_lockout(
            &[a.0],
            &DzLockout {
                expedition: "Test Expedition".into(),
                event: REPLAY_TIMER.into(),
                expire_time: now + 7200,
                duration: 7200,
                uuid: "other".into(),
            },
        )
        .await;
        let blocked = db.dz_request(&template(), a.0, &a.1, false, now).await;
        assert!(!blocked.allowed);
        assert!(blocked.messages.iter().any(|m| matches!(m, crate::dz_db::RequestMessage::Str(3504, _) | crate::dz_db::RequestMessage::Str(3501, _))));
        let own = db.dz_character_lockouts(a.0).await;
        assert_eq!(own.len(), 1);
        assert!(own[0].is_replay());

        // the instance ends: its dynamic zone and members go with it
        db.delete_instance(dz.instance_id as u16, &rules).await;
        assert!(db.dz_load(id).await.is_none());
    })
    .await;
}
