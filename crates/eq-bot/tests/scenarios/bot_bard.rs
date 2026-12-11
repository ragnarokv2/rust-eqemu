//! A bard bot sings its out-of-combat song to its owner's group (`Bot::AI_IdleCastCheck`, the song spell types of
//! zone/botspellsai.cpp, `Bot::DoCastSpell` with no cast time for a bard). The owner creates and spawns the bard and invites
//! it into the group; its spell list (npc spells 3008) holds Chant of Battle as an out-of-combat buff song, and the owner
//! gets the buff (a buff packet). In this crate "bot" is the test client: the EQEmu bot is Botbard. Skips without
//! EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;

#[test]
fn a_bard_bot_sings_its_out_of_combat_song_to_the_group() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    // the bard bot's spell list (npc spells 3008): Chant of Battle (700) as an out-of-combat buff song (type 19)
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 700".to_string(),
    );
    tweaks.push("CREATE TABLE IF NOT EXISTS {p}npc_spells LIKE npc_spells".to_string());
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_spells SELECT * FROM npc_spells WHERE id = 3008".to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         VALUES (3008, 700, 19, 1, 255, -1, -1, 1)"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        let mut owner = st.new_gm("botbardown", "Botbardown").await;
        st.enter(&mut owner, "Botbardown").await;
        owner.say("^create Botbard 8 1 male");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("Bot Created | Name: Botbard"))
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is created");
        owner.say("^spawn Botbard");
        owner
            .wait_until(
                |m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name.starts_with("Botbard"))
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is in the zone");
        let buffs0 = owner.op_count(eq_rof2::ops::OP_BuffCreate);
        owner.group_invite("Botbard");
        owner
            .wait_until(
                |m| m.group_members.iter().any(|n| n == "Botbard"),
                Duration::from_secs(15),
            )
            .await
            .expect("the bot joined the group");
        // the bard sings: the owner gets the song's buff
        assert!(
            owner
                .wait_op(eq_rof2::ops::OP_BuffCreate, buffs0, Duration::from_secs(60))
                .await,
            "the bard sang to the group: {:?}",
            owner.with_model(|m| m.texts.clone())
        );
        owner.camp(Duration::from_millis(500)).await.expect("camp");
    });
}
