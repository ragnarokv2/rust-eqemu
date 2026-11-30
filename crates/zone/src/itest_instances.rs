//! Integration test for the instance database functions (database_instances.cpp) on zz_ scratch tables.

use crate::instances::unix_now;
use crate::itest::with_scratch;
use crate::rules::Rules;

const TABLES: &[(&str, &str)] = &[
    ("instance_list", ""),
    ("instance_list_player", ""),
    ("respawn_times", ""),
    ("spawn_condition_values", ""),
    ("dynamic_zones", ""),
    ("dynamic_zone_members", ""),
    ("character_corpses", ""),
    ("data_buckets", ""),
    ("zone_state_spawns", ""),
    ("group_id", ""),
    ("raid_members", ""),
];

#[tokio::test]
async fn instances_are_created_assigned_verified_and_deleted() {
    with_scratch(TABLES, |db| async move {
        let rules = Rules::default();
        // ids start above the reserved block
        let a = db.get_unused_instance_id(&rules).await.expect("an id");
        assert!(u32::from(a) > rules.i("Instances:ReservedInstances") as u32);
        assert!(db.create_instance(a, 2, 0, 3600).await);
        assert!(db.check_instance_exists(a).await);
        assert_eq!(db.get_instance_zone_id(a).await, 2);
        let b = db.get_unused_instance_id(&rules).await.expect("another id");
        assert_ne!(a, b, "the first one is reserved by its row");

        // membership
        assert!(!db.check_instance_by_char_id(a, 77).await);
        assert!(db.add_client_to_instance(a, 77).await);
        assert!(db.check_instance_by_char_id(a, 77).await);
        assert_eq!(db.get_instance_id(2, 77, 0).await, a);
        assert_eq!(db.get_instance_id(2, 77, 1).await, 0, "another version");
        assert_eq!(db.get_instance_ids(2, 77).await, vec![a]);
        assert_eq!(db.get_characters_in_instance(a).await, vec![77]);
        assert!(db.verify_zone_instance(2, a).await);
        assert!(!db.verify_zone_instance(3, a).await);
        // a character that was not added is refused; an expired instance too (and is cleaned)
        assert!(db.verify_instance_alive(a, 77, &rules).await);
        assert!(!db.verify_instance_alive(a, 78, &rules).await);
        let (left, perma) = db.get_time_remaining_instance(a).await;
        assert!(!perma && left > 3500 && left <= 3600, "left {left}");

        // an expired one: start in the past
        assert!(db.create_instance(b, 2, 0, 60).await);
        assert!(db.add_client_to_instance(b, 77).await);
        db.set_instance_duration(b, 1).await;
        let mut c = db.conn().await.unwrap();
        mysql_async::prelude::Queryable::query_drop(
            &mut c,
            format!(
                "UPDATE {} SET start_time = {} WHERE id = {b}",
                db.t("instance_list"),
                unix_now() - 100
            ),
        )
        .await
        .unwrap();
        drop(c);
        assert!(db.check_instance_expired(b).await);
        assert!(!db.verify_instance_alive(b, 77, &rules).await);
        assert!(
            !db.check_instance_by_char_id(b, 77).await,
            "DeleteInstance took the members"
        );

        // groups join the leader's instance
        let mut c = db.conn().await.unwrap();
        mysql_async::prelude::Queryable::query_drop(
            &mut c,
            format!(
                "INSERT INTO {} (group_id, character_id, name, bot_id, merc_id) VALUES (5, 78, 'Two', 0, 0), (5, 79, 'Three', 0, 0)",
                db.t("group_id")
            ),
        )
        .await
        .unwrap();
        drop(c);
        db.assign_group_to_instance(5, a).await;
        assert!(db.check_instance_by_char_id(a, 78).await);
        assert!(db.check_instance_by_char_id(a, 79).await);
        assert!(db.remove_client_from_instance(a, 78).await);
        assert!(!db.check_instance_by_char_id(a, 78).await);
        assert!(db.remove_clients_from_instance(a).await);
        assert!(!db.check_instance_by_char_id(a, 77).await);
    })
    .await;
}
