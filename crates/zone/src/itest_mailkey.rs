//! A relog: world writes a fresh mailkey at enter-world while the previous session (kicked or
//! linkdead) still has its zone-in copy of the old key. The old session's save must not write the
//! old key back, or UCS refuses the new session ("Chat Key ... does not match").

use mysql_async::prelude::Queryable;

use crate::itest::{Scratch, db_pool, with_scratch_at};
use crate::pod;

#[tokio::test]
async fn save_character_data_keeps_the_mailkey_world_wrote() {
    let Some(pool) = db_pool().await else { return };
    let row: Option<(u32, u32)> = pool
        .get_conn()
        .await
        .unwrap()
        .query_first("SELECT id, account_id FROM character_data WHERE deleted_at IS NULL AND account_id > 0 ORDER BY id LIMIT 1")
        .await
        .unwrap();
    pool.disconnect().await.ok();
    let Some((id, account)) = row else {
        eprintln!("test database has no character, skipping");
        return;
    };
    let filter = format!("id = {id}");
    with_scratch_at(
        Scratch("zz_"),
        &[("character_data", filter.as_str())],
        move |db| async move {
            let ch = db.t("character_data");
            let mut c = db.conn().await.unwrap();
            // the old session loaded OLD at zone-in; world then wrote NEW for the relog
            let old = "D3654299AAAAAAAA";
            let new = "D3654299BBBBBBBB";
            c.query_drop(format!("UPDATE {ch} SET mailkey = '{new}' WHERE id = {id}"))
                .await
                .unwrap();
            let (pp, epp) = (pod::zeroed(), pod::zeroed());
            assert!(
                db.save_character_data(id, account, &pp, &epp, true, old, false)
                    .await
            );
            let key: Option<String> = c
                .query_first(format!("SELECT mailkey FROM {ch} WHERE id = {id}"))
                .await
                .unwrap();
            assert_eq!(
                key.as_deref(),
                Some(new),
                "the old session overwrote the new mailkey"
            );
        },
    )
    .await;
}
