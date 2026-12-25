//! Groups: invite, decline, accept, leader change, kick, leave, disband (DIFF_SOCIAL.md, area 2).

use super::*;

/// OP_GroupCancelInvite (GroupCancel_Struct, 152 bytes): name1 is the inviter the answer goes to, name2 the invitee.
fn cancel_invite(inviter: &str, invitee: &str) -> Vec<u8> {
    body(152, &[(0, inviter), (64, invitee)])
}

/// OP_GroupMakeLeader (RoF2 GroupMakeLeader_Struct, 456 bytes).
fn make_leader(current: &str, new: &str) -> Vec<u8> {
    body(456, &[(4, current), (68, new)])
}

/// OP_GroupDisband (GroupGeneric_Struct, 148 bytes).
fn disband(name1: &str, name2: &str) -> Vec<u8> {
    body(148, &[(0, name1), (64, name2)])
}

fn script(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        let n: Vec<String> = c.names.clone();
        let (a, b, d) = (&n[0], &n[1], &n[2]);
        let ids: Vec<u16> = (0..3).map(|i| c.id(i)).collect();

        // an invite and its refusal
        c.bots[0].group_invite(b);
        c.step("invite_b").await;
        c.bots[1].send_raw(eq_rof2::ops::OP_GroupCancelInvite, cancel_invite(a, b));
        c.step("decline_b").await;
        // the same invite, accepted
        c.bots[0].group_invite(b);
        c.step("invite_b_again").await;
        c.bots[1].group_accept(a);
        c.step("join_b").await;
        // the third member, and an invite to someone already grouped
        c.bots[0].group_invite(d);
        c.step("invite_c").await;
        c.bots[2].group_accept(a);
        c.step("join_c").await;
        c.bots[0].group_invite(b);
        c.step("invite_a_member").await;
        c.bots[1].group_say("hello group");
        c.step("group_say").await;
        // only the leader hands the lead on
        c.bots[1].send_raw(eq_rof2::ops::OP_GroupMakeLeader, make_leader(b, d));
        c.step("makeleader_by_member").await;
        c.bots[0].send_raw(eq_rof2::ops::OP_GroupMakeLeader, make_leader(a, b));
        c.step("makeleader_b").await;
        // the new leader kicks the one it targets
        c.bots[1].target_id(ids[2]);
        eq_bot::time::sleep(Duration::from_millis(300)).await;
        c.bots[1].send_raw(eq_rof2::ops::OP_GroupDisband, disband(d, b));
        c.step("kick_c").await;
        c.bots[1].target_id(0);
        c.bots[1].group_invite(d);
        c.step("invite_c_again").await;
        c.bots[2].group_accept(b);
        c.step("join_c_again").await;
        // a member (no target) leaves
        c.bots[2].send_raw(eq_rof2::ops::OP_GroupDisband, disband(d, d));
        c.step("member_leaves").await;
        // two left: the leader's disband ends the group
        c.bots[1].send_raw(eq_rof2::ops::OP_GroupDisband, disband(b, b));
        c.step("disband_of_two").await;
        // three again, the leader disbands them all
        c.bots[0].group_invite(b);
        c.step("invite_b_3").await;
        c.bots[1].group_accept(a);
        c.step("join_b_3").await;
        c.bots[0].group_invite(d);
        c.step("invite_c_3").await;
        c.bots[2].group_accept(a);
        c.step("join_c_3").await;
        // the leader leaves with itself targeted: a group of three goes with it (DelMember of the leader disbands)
        c.bots[0].target_id(ids[0]);
        eq_bot::time::sleep(Duration::from_millis(300)).await;
        c.bots[0].send_raw(eq_rof2::ops::OP_GroupDisband, disband(a, a));
        c.step("leader_leaves_three").await;
        c.bots[0].group_invite(b);
        c.step("invite_b_4").await;
        c.bots[1].group_accept(a);
        c.step("join_b_4").await;
        c.bots[0].group_invite(d);
        c.step("invite_c_4").await;
        c.bots[2].group_accept(a);
        c.step("join_c_4").await;
        c.bots[0].target_id(0);
        c.bots[0].send_raw(eq_rof2::ops::OP_GroupDisband, disband(a, a));
        c.step("leader_disbands_three").await;
        Ok(())
    })
}

#[test]
fn cpp_and_rust_agree_on_group_membership() {
    agree(Scenario::new("grp", 3, script));
}
