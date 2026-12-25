use mysql_async::prelude::Queryable;

/// A skill-up does not wait for its row.
#[tokio::test]
async fn a_slow_skill_save_does_not_hold_the_zone() {
    crate::itest::with_scratch(&[("character_skills", "id = 0")], |db| async move {
        let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
        s.writer.set_sync(false);
        let table = db.t("character_skills");
        let mut lock = db.conn().await.unwrap();
        lock.query_drop(format!("LOCK TABLES {table} WRITE"))
            .await
            .unwrap();
        s.skill_saves.push((4244, 1, 7));
        eq_clock::real::timeout(std::time::Duration::from_secs(2), s.flush_skill_saves())
            .await
            .expect("the loop does not wait for the write");
        lock.query_drop("UNLOCK TABLES").await.unwrap();
        s.writer.flush(4244).await.unwrap();
        let rows = db
            .raw(&format!("SELECT value FROM {table} WHERE id = 4244"))
            .await;
        assert_eq!(rows[0][0].as_deref(), Some(b"7".as_slice()));
    })
    .await;
}
