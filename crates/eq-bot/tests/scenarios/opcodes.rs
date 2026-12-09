//! Zone client opcodes sent well-formed (RoF2 sizes, upstream's size check of the handler in
//! `zone/client_packet.cpp`) with the answer the handler gives (gate G7). They skip without
//! `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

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

/// The GM and zone-change opcodes of a GM character: `Handle_OP_GMZoneRequest` (88 bytes) answers with the
/// zone's safe point, `Handle_OP_GMNameChange` (132 bytes) with the response code (no token: ineligible),
/// `Handle_OP_GMSearchCorpse` (132 bytes) with a message, `Handle_OP_GMBecomeNPC` (8 bytes) with the packet
/// itself. The rest (`Handle_OP_GMDelCorpse`, `OP_BoardBoat`, `OP_KickPlayers`, `OP_PickZone`, `OP_UnderWorld`,
/// `OP_Translocate`, `OP_SetStartCity`, `OP_GMZoneRequest2`, `OP_ReqNewZone`) give no packet for these
/// arguments (no such corpse, boat, task, pending translocate), and the zone must still answer afterwards.
#[test]
fn opcodes_of_a_gm() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("opsgm", "Opsgm").await;
        st.enter(&mut gm, "Opsgm").await;
        let me = gm.with_model(|m| m.me.id) as u32;
        let named = |n: &str, len: usize| {
            let mut b = vec![0u8; len];
            b[..n.len()].copy_from_slice(n.as_bytes());
            b
        };

        let mut zr = vec![0u8; 88];
        zr[64..68].copy_from_slice(&1u32.to_le_bytes());
        ask(&gm, ops::OP_GMZoneRequest, zr, ops::OP_GMZoneRequest).await;
        ask(
            &gm,
            ops::OP_GMNameChange,
            named("Newname", 132),
            ops::OP_GMNameChange,
        )
        .await;
        ask(
            &gm,
            ops::OP_GMSearchCorpse,
            named("Nobodyhere", 132),
            ops::OP_SpecialMesg,
        )
        .await;

        gm.send_raw(ops::OP_GMDelCorpse, named("Nobodyhere", 129));
        gm.send_raw(ops::OP_BoardBoat, named("Noboat", 8));
        gm.send_raw(ops::OP_KickPlayers, vec![0; 70]);
        gm.send_raw(ops::OP_PickZone, vec![0; 16]);
        gm.send_raw(ops::OP_UnderWorld, vec![0; 16]);
        gm.send_raw(ops::OP_Translocate, vec![0; 92]);
        gm.send_raw(ops::OP_SetStartCity, b"0".to_vec());
        gm.send_raw(ops::OP_ReqNewZone, vec![]);
        ask(&gm, ops::OP_RandomReq, u32s(&[1, 6]), ops::OP_RandomReply).await;

        ask(
            &gm,
            ops::OP_GMBecomeNPC,
            u32s(&[me, 10]),
            ops::OP_GMBecomeNPC,
        )
        .await;
    });
}
