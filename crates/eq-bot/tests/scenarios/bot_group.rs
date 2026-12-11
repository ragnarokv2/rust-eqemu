//! A cleric bot in its owner's group heals the group's members (`Bot::AI_Process`, the heal types of
//! zone/botspellsai.cpp) and only them. The owner (a GM, to wound people with `#damage`) creates the bot,
//! spawns it and invites it into the group (`Bot::ProcessBotGroupInvite`, a client's invite of a bot's name),
//! another player joins the group and is wounded: the bot casts a heal and the player's hit points come back.
//! The player leaves the group, is wounded again and the bot lets the wound be. The tables and rules are those
//! of `bot_commands.rs`; the player sees the hit points as its own hit point updates. In this crate "bot" is the
//! test client: the EQEmu bot is Botheal. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;

use crate::merc_common::sees_heal;

#[test]
fn a_cleric_bot_heals_a_group_member_and_not_one_who_left() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    // the cleric bot's spell list (npc spells 3002) is Minor Healing as its regular heal; the scratch copy of the
    // spells has only a few rows, so Minor Healing comes from the real table
    tweaks.push(crate::merc_common::minor_healing());
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3002".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3002, 200, 1, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        let mut owner = st.new_gm("botgroupa", "Botgroupa").await;
        st.enter(&mut owner, "Botgroupa").await;
        owner.say("^create Botheal 2 1 male");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("Bot Created | Name: Botheal"))
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is created");
        owner.say("^spawn Botheal");
        owner
            .wait_until(
                |m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name.starts_with("Botheal"))
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        // the owner invites the bot, then the other player, into the group
        owner.group_invite("Botheal");
        owner
            .wait_until(
                |m| m.group_members.iter().any(|n| n == "Botheal"),
                Duration::from_secs(15),
            )
            .await
            .expect("the bot joined the group");
        let mut b = st.new_character("botgroupb", "Botgroupb").await;
        st.enter(&mut b, "Botgroupb").await;
        let mut ev_b = b.events();
        owner.group_invite("Botgroupb");
        ev_b.wait_for(
            |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
            Duration::from_secs(10),
        )
        .await
        .expect("the group invite");
        b.group_accept("Botgroupa");
        b.wait_until(
            |m| m.group_members.iter().any(|n| n == "Botheal"),
            Duration::from_secs(15),
        )
        .await
        .expect("the member's group lists the bot");

        // wound the member (about 66 hit points at level 1): the bot heals it
        let b_id = b.with_model(|m| m.me.id);
        owner.target_id(b_id);
        owner.say("#damage 40");
        b.wait_until(|m| m.me.hp_pct < 50, Duration::from_secs(10))
            .await
            .expect("the member is wounded");
        assert!(
            sees_heal(&b, 10, 60).await,
            "the bot healed the member: {:?}",
            b.with_model(|m| (m.me.hp_pct, m.texts.clone()))
        );

        // the member leaves the group and is wounded again: nobody heals it
        b.group_disband();
        b.wait_until(
            |m| {
                m.op_counts
                    .get(&eq_rof2::ops::OP_GroupDisbandYou.0)
                    .is_some_and(|&n| n > 0)
            },
            Duration::from_secs(10),
        )
        .await
        .expect("the member left the group");
        owner.target_id(b_id);
        owner.say("#damage 25");
        let hurt = b.with_model(|m| m.me.hp_pct);
        b.wait_until(move |m| m.me.hp_pct < hurt, Duration::from_secs(10))
            .await
            .expect("the member is wounded again");
        assert!(
            !sees_heal(&b, 10, 25).await,
            "the bot healed a player who left the group: {:?}",
            b.with_model(|m| m.me.hp_pct)
        );
        owner.camp(Duration::from_millis(500)).await.expect("camp");
        b.camp(Duration::from_millis(500)).await.expect("camp");
    });
}
