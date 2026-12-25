//! `#set name` on another client (gate G7): the name filter refuses a short name, a good one is saved to the row.
//! Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;
use eq_bot::scenario::gm_say;
use mysql_async::prelude::Queryable;

async fn says(gm: &eq_bot::Bot, cmd: &str, expect: &str) {
    gm_say(gm, cmd, expect)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
}

/// `#set name` on another client: the name filter refuses a short name, a good one is saved to the row.
/// A GM whose account has status 255 (the stack's `new_gm` makes 250).
async fn gm255(st: &Stack, user: &str, name: &str) -> eq_bot::Bot {
    let gm = st.new_gm(user, name).await;
    let p = st.prefix.clone();
    st.conn()
        .await
        .query_drop(format!(
            "UPDATE {p}account SET status = 255 WHERE id = (SELECT account_id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
    drop(gm);
    eq_bot::time::sleep(Duration::from_millis(500)).await;
    let mut bot = eq_bot::Bot::connect(st.config()).await.expect("connect");
    bot.login(user, &format!("{user}pw")).await.expect("login");
    bot
}

#[test]
fn group7b_set_name_of_a_client() {
    run(|st| async move {
        let mut gm = gm255(&st, "namegm", "Namegm").await;
        st.enter(&mut gm, "Namegm").await;
        let mut other = st.new_character("nameother", "Nameother").await;
        st.enter(&mut other, "Nameother").await;
        eq_bot::time::sleep(Duration::from_millis(1000)).await;
        assert!(gm.target_name("Nameother"), "the other client is in sight");
        eq_bot::time::sleep(Duration::from_millis(800)).await;
        says(&gm, "#set name", "Usage: #set name [Name]").await;
        says(&gm, "#set name Abc", "Unable to rename Nameother").await;
        says(
            &gm,
            "#set name Renamedother",
            "Successfully renamed Nameother to Renamedother",
        )
        .await;
        let p = st.prefix.clone();
        let n: u32 = st
            .conn()
            .await
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}character_data WHERE name = 'Renamedother'"
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(n, 1, "the new name is in the character row");
    });
}
