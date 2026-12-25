//! Zone client opcodes sent with the struct a client sends (RoF2 sizes), whose answers a bot can read: the
//! reply opcode arrives, and where a table keeps the result, the row says it (a surname). The opcodes the
//! sweeps of `zone_opcodes_g7b.rs` send with zeroed bodies are the same here, with real fields. Runs a real
//! stack (scratch tables) with bots speaking the RoF2 wire; skips without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

/// Send `op` with `body` and wait for the answer opcode.
async fn answered(gm: &eq_bot::Bot, op: eq_rof2::EmuOp, body: Vec<u8>, reply: eq_rof2::EmuOp) {
    let since = gm.op_count(reply);
    gm.send_raw(op, body);
    assert!(
        gm.wait_op(reply, since, Duration::from_secs(5)).await,
        "{op:?} is answered with {reply:?}"
    );
}

fn le(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[test]
fn group7b_zone_opcodes_with_their_structs() {
    // Cloth Cap (1001) for the item opcodes
    let tweaks =
        vec!["INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1001".to_string()];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut gm = st.new_gm("happygm", "Happygm").await;
        st.conn()
            .await
            .query_drop(format!(
                "UPDATE {p}character_data SET level = 25 WHERE name = 'Happygm'"
            ))
            .await
            .unwrap();
        st.enter(&mut gm, "Happygm").await;
        let mut mate = st.new_character("happymate", "Happymate").await;
        st.enter(&mut mate, "Happymate").await;

        // /random 1 6 (RandomReq_Struct: low, high)
        answered(&gm, ops::OP_RandomReq, le(&[1, 6]), ops::OP_RandomReply).await;
        // the title list, the adventure statistics
        answered(&gm, ops::OP_RequestTitles, vec![], ops::OP_SendTitleList).await;
        answered(
            &gm,
            ops::OP_AdventureStatsRequest,
            vec![],
            ops::OP_AdventureStatsReply,
        )
        .await;
        // /who all (Who_All_Struct, 156 bytes: the name filter, class, race, levels, type 0: this zone)
        answered(
            &gm,
            ops::OP_WhoAllRequest,
            vec![0u8; 156],
            ops::OP_WhoAllResponse,
        )
        .await;
        // an item link click (item id, six augments, link hash, ...: 52 bytes) and the item's name (72 bytes)
        let mut link = le(&[1001, 0, 0, 0, 0, 0, 0]);
        link.resize(52, 0);
        answered(&gm, ops::OP_ItemLinkClick, link, ops::OP_ItemLinkResponse).await;
        let mut name = le(&[1001]);
        name.resize(72, 0);
        // (upstream answers OP_ItemName only to a client that asks for an item the zone has loaded: the
        // zone must go on serving the bot)
        gm.send_raw(ops::OP_ItemName, name);

        // /surname (Surname_Struct: the character's name[64], a flag, the surname[32]): a GM of level 20
        // and up; the answer carries the flag, the first letter is made a capital and the row keeps it
        eq_bot::scenario::gm_say(&gm, "#loc", "Location for")
            .await
            .expect("answered after the item name request");
        let mut sur = vec![0u8; 100];
        sur[..7].copy_from_slice(b"Happygm");
        sur[68..76].copy_from_slice(b"testson\0");
        answered(&gm, ops::OP_Surname, sur, ops::OP_Surname).await;

        // /emote (1028 bytes: a word, the text[1024]) and a filter set (29 words): both reach their handlers
        // and the zone goes on serving the bots (the emote goes out under the receiver's social filter, which
        // a bot cannot read)
        let mut emote = vec![0u8; 1028];
        emote[4..4 + 12].copy_from_slice(b"g7b waves hi");
        mate.send_raw(ops::OP_SetServerFilter, le(&[1; 29]));
        gm.send_raw(ops::OP_Emote, emote);
        eq_bot::scenario::gm_say(&mate, "#loc", "Location for")
            .await
            .ok();
        eq_bot::scenario::gm_say(&gm, "#loc", "Location for")
            .await
            .expect("answered after the emote");

        gm.camp(Duration::from_millis(1000)).await.expect("camp");
        let mut last: Option<String> = None;
        for _ in 0..25 {
            last = st
                .conn()
                .await
                .query_first(format!(
                    "SELECT last_name FROM {p}character_data WHERE name = 'Happygm'"
                ))
                .await
                .unwrap();
            if last.as_deref() == Some("Testson") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(400)).await;
        }
        assert_eq!(last.as_deref(), Some("Testson"), "the surname is saved");
    });
}
