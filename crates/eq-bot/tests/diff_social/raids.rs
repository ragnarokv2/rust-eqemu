//! Raids: form, add a group, lock, loot rules, leader and group changes, remove, leave (DIFF_SOCIAL.md, area 2).

use super::*;
use eq_bot::wire;

fn raid(c: &Ctx, who: usize, action: u32, player: &str, leader: &str, parameter: u32) {
    c.bots[who].send_raw(
        eq_rof2::ops::OP_RaidInvite,
        wire::raid_general(action, player, leader, parameter),
    );
}

fn script(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        let n: Vec<String> = c.names.clone();
        let (a, b, d) = (n[0].as_str(), n[1].as_str(), n[2].as_str());
        // b and c are a group; a invites b into a raid, which takes b's group along
        c.bots[1].group_invite(d);
        c.step("invite_bc").await;
        c.bots[2].group_accept(b);
        c.step("group_bc").await;
        c.bots[0].raid_invite(b);
        c.step("raid_invite_b").await;
        c.bots[1].raid_accept(a);
        c.step("raid_accept_b").await;
        // a raid member that is not the leader invites nobody
        c.bots[1].raid_invite(a);
        c.step("raid_invite_by_member").await;
        c.bots[0].raid_say("hello raid");
        c.step("raid_say").await;
        raid(c, 0, 8, a, a, 0);
        c.step("lock").await;
        raid(c, 0, 8, a, a, 0);
        c.step("lock_again").await;
        raid(c, 0, 9, a, a, 0);
        c.step("unlock").await;
        // the loot rules
        raid(c, 0, 20, a, a, 2);
        c.step("loot_type_2").await;
        raid(c, 0, 21, a, b, 0);
        c.step("add_looter_b").await;
        raid(c, 0, 22, a, b, 0);
        c.step("remove_looter_b").await;
        raid(c, 1, 20, b, b, 4);
        c.step("loot_type_by_member").await;
        raid(c, 0, 20, a, a, 4);
        c.step("loot_type_4").await;
        // groups inside the raid
        c.bots[0].raid_move(d, 3);
        c.step("move_c_to_group_3").await;
        c.bots[0].raid_move(d, 0xFFFF_FFFF);
        c.step("move_c_groupless").await;
        c.bots[0].raid_delegate_assist(b);
        c.step("delegate_assist").await;
        c.bots[0].raid_delegate_marker(b);
        c.step("delegate_marker").await;
        // leadership
        raid(c, 1, 30, b, b, 0);
        c.step("make_leader_by_member").await;
        raid(c, 0, 30, a, b, 0);
        c.step("make_leader_b").await;
        // the new leader removes c, c comes back through the group, b leaves, the last one is alone
        raid(c, 1, 5, b, d, 0);
        c.step("remove_c").await;
        raid(c, 0, 5, a, a, 0);
        c.step("a_leaves").await;
        raid(c, 1, 5, b, b, 0);
        c.step("b_leaves").await;
        Ok(())
    })
}

#[test]
fn cpp_and_rust_agree_on_a_raid() {
    let mut sc = Scenario::new("rd", 3, script);
    // OP_RaidUpdate sequences of the raid's formation and of a member's move (DIFF_SOCIAL.md, "Open")
    sc.open = &["raid_accept_b", "move_c_to_group_3", "move_c_groupless"];
    agree(sc);
}
