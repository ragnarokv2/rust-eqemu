//! The zone client opcodes that no other scenario names. An opcode with no number in `patch_RoF2.conf` cannot be
//! sent by a RoF2 client (the stream carries wire numbers; upstream's server never sees it), so the scenario
//! says that and does not fake a send: the first test asserts the opcode map has no number for each of those 26,
//! the second sends `OP_GMZoneRequest2`, the one with a number, as a player and as a GM, and asserts what
//! `Client::Handle_OP_GMZoneRequest2` does (zone/client_packet.cpp): a player is told off and stays, a GM is sent
//! to the zone's safe coordinates (`OP_RequestClientZoneChange`).

use std::time::Duration;

use crate::common::*;
use eq_bot::Event;
use eq_rof2::ops;

/// Handlers of `ConnectedOpcodes` / `ConnectingOpcodes` that no RoF2 number reaches: `emu_to_eq` answers 0.
const NO_WIRE_NUMBER: &[eq_rof2::EmuOp] = &[
    ops::OP_0x0193,
    ops::OP_ApproveZone,
    ops::OP_BazaarInspect,
    ops::OP_ClientError,
    ops::OP_ClientTimeStamp,
    ops::OP_DumpName,
    ops::OP_GetGuildsList,
    ops::OP_GroupCancelInvite,
    ops::OP_Heartbeat,
    ops::OP_LDoNDisarmTraps,
    ops::OP_LDoNSenseTraps,
    ops::OP_OpenContainer,
    ops::OP_OpenInventory,
    ops::OP_PDeletePetition,
    ops::OP_PetitionBug,
    ops::OP_PetitionCheckIn,
    ops::OP_PetitionCheckout,
    ops::OP_PetitionDelete,
    ops::OP_PetitionQue,
    ops::OP_PetitionRefresh,
    ops::OP_PetitionResolve,
    ops::OP_PetitionUnCheckout,
    ops::OP_ReloadUI,
    ops::OP_SafePoint,
    ops::OP_TributeNPC,
    ops::OP_ZoneComplete,
];

#[test]
fn opcodes_without_a_rof2_number_cannot_be_sent() {
    assert_eq!(NO_WIRE_NUMBER.len(), 26);
    let map = eq_rof2::opcodes();
    let bad: Vec<_> = NO_WIRE_NUMBER
        .iter()
        .filter(|op| map.emu_to_eq(**op) != 0)
        .collect();
    assert!(bad.is_empty(), "these have a RoF2 number: {bad:?}");
    assert_ne!(map.emu_to_eq(ops::OP_GMZoneRequest2), 0);
}

#[test]
fn gm_zone_request2_player_refused_gm_sent_to_safe_coords() {
    run_with(vec![], |st| async move {
        // a player: "Your account has been reported for hacking." and no zone change
        let mut pc = st.new_character("zonepc", "Zonepc").await;
        st.enter(&mut pc, "Zonepc").await;
        let zone = pc.model().me.zone_id;
        let mut ev = pc.events();
        let since = pc.op_count(ops::OP_RequestClientZoneChange);
        pc.send_raw(
            ops::OP_GMZoneRequest2,
            u32::from(zone).to_le_bytes().to_vec(),
        );
        ev.wait_for(
            |e| matches!(e, Event::Text(_, t) if t.contains("reported for hacking")),
            Duration::from_secs(10),
        )
        .await
        .expect("a player's /zone is refused");
        // a body under 4 bytes is ignored (the size error is only logged)
        pc.send_raw(ops::OP_GMZoneRequest2, vec![1, 2]);
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(pc.op_count(ops::OP_RequestClientZoneChange), since);

        // a GM: the zone's safe coordinates
        let mut gm = st.new_gm("zonegm", "Zonegm").await;
        st.enter(&mut gm, "Zonegm").await;
        let zone = gm.model().me.zone_id;
        let since = gm.op_count(ops::OP_RequestClientZoneChange);
        gm.send_raw(
            ops::OP_GMZoneRequest2,
            u32::from(zone).to_le_bytes().to_vec(),
        );
        assert!(
            gm.wait_op(
                ops::OP_RequestClientZoneChange,
                since,
                Duration::from_secs(10)
            )
            .await,
            "a GM's /zone answers OP_RequestClientZoneChange"
        );
    });
}
