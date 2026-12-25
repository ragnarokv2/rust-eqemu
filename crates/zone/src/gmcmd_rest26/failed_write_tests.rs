use crate::gmcmd_rest::tests::{gm, run};
use mysql_async::prelude::Queryable;

/// A command whose write failed does not say it worked.
#[tokio::test]
async fn a_bug_delete_that_fails_is_not_reported_as_done() {
    if crate::itest::db_pool().await.is_none() {
        return;
    }
    crate::itest::with_scratch(&[("bug_reports", "")], |db| async move {
        let (mut s, a, _) = gm();
        s.db = db.clone();
        let t = db.t("bug_reports");
        let mut c = db.conn().await.unwrap();
        for q in [
            format!("INSERT INTO {t} (id) VALUES (1)"),
            format!(
                "CREATE TRIGGER zz_bug BEFORE DELETE ON {t} FOR EACH ROW SIGNAL SQLSTATE '45000'"
            ),
        ] {
            c.query_drop(q).await.unwrap();
        }
        assert_eq!(
            run(&mut s, a, "#bugs delete 1").await,
            ["That failed: the database could not be written. See the server log."]
        );
    })
    .await;
}
