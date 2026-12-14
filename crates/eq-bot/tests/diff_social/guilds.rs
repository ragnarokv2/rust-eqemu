//! Guilds: create (`#guild create`), invite, decline, accept, promote, demote, chat, leader change, remove, leave
//! (DIFF_SOCIAL.md, area 2).

use super::*;

/// GuildCommand_Struct (RoF2, 140 bytes): othername, myname, guild id, officer.
fn command(other: &str, me: &str, guild: u16, officer: u32) -> Vec<u8> {
    let mut b = body(140, &[(0, other), (64, me)]);
    b[128..130].copy_from_slice(&guild.to_le_bytes());
    b[132..136].copy_from_slice(&officer.to_le_bytes());
    b
}

/// GuildInviteAccept_Struct: inviter, new member, response (9 declines), guild id.
fn accept(inviter: &str, new_member: &str, response: u32, guild: u32) -> Vec<u8> {
    let mut b = body(136, &[(0, inviter), (64, new_member)]);
    b[128..132].copy_from_slice(&response.to_le_bytes());
    b[132..136].copy_from_slice(&guild.to_le_bytes());
    b
}

/// GuildPromoteStruct: target, name, rank, myrank (the rank to give).
fn promote(target: &str, name: &str, rank: u32) -> Vec<u8> {
    let mut b = body(136, &[(0, target), (64, name)]);
    b[132..136].copy_from_slice(&rank.to_le_bytes());
    b
}

/// GuildDemoteStruct: name, target, rank.
fn demote(name: &str, target: &str, rank: u32) -> Vec<u8> {
    let mut b = body(132, &[(0, name), (64, target)]);
    b[128..132].copy_from_slice(&rank.to_le_bytes());
    b
}

fn script(c: &mut Ctx) -> Fut<'_> {
    Box::pin(async move {
        let n: Vec<String> = c.names.clone();
        let (a, b, d) = (&n[0], &n[1], &n[2]);
        c.bots[0].say(&format!("#guild create {a} Socialguild"));
        c.step("create").await;
        // world makes the guild and tells the zone: a moment more than the other steps
        tokio::time::sleep(Duration::from_secs(3)).await;
        let gid: u32 = c
            .rows("SELECT id FROM {p}guilds ORDER BY id LIMIT 1")
            .await
            .first()
            .and_then(|r| r[0].parse().ok())
            .ok_or("the guild was not created")?;
        // the id is part of the packets: both stacks number their guilds from 1 in a fresh database
        c.note("guild id", gid.to_string());
        let g = gid as u16;
        // an invite, refused, then accepted
        c.bots[0].send_raw(eq_rof2::ops::OP_GuildInvite, command(b, a, g, 0));
        c.step("invite_b").await;
        c.bots[1].send_raw(eq_rof2::ops::OP_GuildInviteAccept, accept(a, b, 9, gid));
        c.step("decline_b").await;
        c.bots[0].send_raw(eq_rof2::ops::OP_GuildInvite, command(b, a, g, 0));
        c.bots[1].send_raw(eq_rof2::ops::OP_GuildInviteAccept, accept(a, b, 0, gid));
        c.step("join_b").await;
        c.bots[0].send_raw(eq_rof2::ops::OP_GuildInvite, command(d, a, g, 0));
        c.bots[2].send_raw(eq_rof2::ops::OP_GuildInviteAccept, accept(a, d, 0, gid));
        c.step("join_c").await;
        c.bots[1].guild_say("hello guild");
        c.step("guild_say").await;
        // ranks: the leader promotes, a member tries to
        c.bots[0].send_raw(eq_rof2::ops::OP_GuildPromote, promote(b, a, 3));
        c.step("promote_b_officer").await;
        c.bots[2].send_raw(eq_rof2::ops::OP_GuildPromote, promote(b, d, 2));
        c.step("promote_by_recruit").await;
        c.bots[0].send_raw(eq_rof2::ops::OP_GuildDemote, demote(a, b, 5));
        c.step("demote_b_member").await;
        c.bots[0].send_raw(eq_rof2::ops::OP_GuildPromote, promote(d, a, 4));
        c.step("promote_c_senior").await;
        // the leader hands the guild to b, who takes it
        c.bots[0].send_raw(eq_rof2::ops::OP_GuildLeader, body(128, &[(0, a), (64, b)]));
        c.step("leader_to_b").await;
        // remove c (by the leader, b now), then a leaves
        c.bots[1].send_raw(eq_rof2::ops::OP_GuildRemove, command(d, b, g, 0));
        c.step("remove_c").await;
        c.bots[0].send_raw(eq_rof2::ops::OP_GuildRemove, command(a, a, g, 0));
        c.step("a_leaves").await;
        c.bots[1].say(&format!("#guild delete {gid}"));
        c.step("delete").await;
        Ok(())
    })
}

#[test]
fn cpp_and_rust_agree_on_guild_membership() {
    let mut sc = Scenario::new("gld", 3, script);
    sc.status = 250;
    sc.dump = &["guilds"];
    // the notification model: Rust refreshes the whole guild where the C++ sends one member packet (DIFF_SOCIAL.md,
    // "Open")
    sc.open = &[
        "create",
        "invite_b",
        "join_b",
        "join_c",
        "guild_say",
        "promote_b_officer",
        "demote_b_member",
        "promote_c_senior",
        "leader_to_b",
        "remove_c",
        "a_leaves",
        "delete",
    ];
    agree(sc);
}
