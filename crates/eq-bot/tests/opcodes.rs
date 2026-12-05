//! Zone client opcodes sent well-formed (RoF2 sizes, upstream's size check of the handler in
//! `zone/client_packet.cpp`) with the answer the handler gives (gate G7). They skip without
//! `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
mod common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Send `op` and wait for the zone's answer `reply`.
async fn ask(bot: &eq_bot::Bot, op: eq_rof2::EmuOp, body: Vec<u8>, reply: eq_rof2::EmuOp) {
    let seen = bot.op_count(reply);
    bot.send_raw(op, body);
    assert!(
        bot.wait_op(reply, seen, Duration::from_secs(10)).await,
        "no answer to a well-formed packet"
    );
}

/// The packets upstream answers: `Handle_OP_RandomReq` (OP_RandomReply to the clients near),
/// `Handle_OP_Assist` and `Handle_OP_AssistGroup` (OP_Assist with the assisted mob's target),
/// `Handle_OP_Consider` (OP_Consider: the client's own entity is a valid target), `Handle_OP_YellForHelp`.
/// Then the packets whose handler reads nothing or only a size, and a roll that proves the zone still answers.
#[test]
fn opcodes_answered_and_ignored() {
    run_with(vec![], |st| async move {
        let mut bot = st.new_character("opsbot", "Opsbot").await;
        st.enter(&mut bot, "Opsbot").await;
        let me = bot.with_model(|m| m.me.id) as u32;

        ask(&bot, ops::OP_RandomReq, u32s(&[1, 6]), ops::OP_RandomReply).await;
        ask(&bot, ops::OP_Assist, u32s(&[me]), ops::OP_Assist).await;
        ask(
            &bot,
            ops::OP_Consider,
            u32s(&[me, me, 0, 0, 0]),
            ops::OP_Consider,
        )
        .await;

        // handlers that read nothing (or ignore a packet of the wrong size): the zone must go on
        for op in [
            ops::OP_Jump,
            ops::OP_SenseHeading,
            ops::OP_SenseTraps,
            ops::OP_SafeFallSuccess,
            ops::OP_TrackUnknown,
            ops::OP_ItemViewUnknown,
            ops::OP_WorldUnknown001,
            ops::OP_DzListTimers,
            ops::OP_DzPlayerList,
            ops::OP_TaskTimers,
            ops::OP_YellForHelp,
            ops::OP_Rewind,
            ops::OP_AutoAttack2,
            ops::OP_GroupDelete,
            ops::OP_LeaveBoat,
            ops::OP_LDoNInspect,
            ops::OP_LDoNOpen,
            ops::OP_LDoNPickLock,
        ] {
            bot.send_raw(op, vec![]);
        }
        ask(&bot, ops::OP_RandomReq, u32s(&[1, 6]), ops::OP_RandomReply).await;
        bot.camp(Duration::from_secs(20)).await.ok();
    });
}
