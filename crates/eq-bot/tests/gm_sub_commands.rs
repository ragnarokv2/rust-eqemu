//! The `#find`, `#show` and `#set` sub commands that no other scenario names: a GM bot says each in the zone and
//! waits for the answer (chat line or popup window), and the sub commands that change a character are checked
//! against the character's row after the bot has camped. Targets: none (the answer is the "you must have a
//! target" line), an NPC the GM spawns, or the GM itself. Each runs a real stack (scratch tables) with bots
//! speaking the RoF2 wire; they skip without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
mod common;

use std::time::Duration;

use common::*;
use eq_bot::Bot;
use eq_bot::scenario::{gm_say, gm_window};
use mysql_async::prelude::Queryable;

async fn says(gm: &Bot, cmd: &str, expect: &str) {
    gm_say(gm, cmd, expect)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
}

async fn window(gm: &Bot, cmd: &str, expect: &str) {
    gm_window(gm, cmd, expect)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
}

async fn many(gm: &Bot, rows: &[(&str, &str)]) {
    for (cmd, expect) in rows {
        says(gm, cmd, expect).await;
    }
}

/// A GM whose account has `status` (the stack's `new_gm` makes 250).
async fn gm_with_status(st: &Stack, user: &str, name: &str, status: u32) -> Bot {
    let gm = st.new_gm(user, name).await;
    let p = st.prefix.clone();
    st.conn()
        .await
        .query_drop(format!(
            "UPDATE {p}account SET status = {status} WHERE id = (SELECT account_id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
    drop(gm);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut bot = Bot::connect(st.config()).await.expect("connect");
    bot.login(user, &format!("{user}pw")).await.expect("login");
    bot
}

/// Spawn the first warrior NPC type next to the GM and target it; returns its entity id.
async fn target_new_npc(st: &Stack, gm: &Bot) -> u16 {
    let p = st.prefix.clone();
    let ty: u32 = st
        .conn()
        .await
        .query_first(format!(
            "SELECT id FROM {p}npc_types WHERE class = 1 ORDER BY id LIMIT 1"
        ))
        .await
        .unwrap()
        .expect("an npc type");
    let known: std::collections::HashSet<u16> =
        gm.with_model(|m| m.spawns.keys().copied().collect());
    gm.say(&format!("#npctypespawn {ty}"));
    gm.wait_until(
        |m| m.spawns.keys().any(|k| !known.contains(k)),
        Duration::from_secs(10),
    )
    .await
    .expect("the NPC spawns");
    let id = gm.with_model(|m| {
        m.spawns
            .keys()
            .copied()
            .find(|k| !known.contains(k))
            .unwrap()
    });
    gm.target_id(id);
    tokio::time::sleep(Duration::from_millis(500)).await;
    id
}

/// `#find`: the lookup tables of the zone, each answered with the row it found (or its "not found" line).
#[test]
fn group7b_find_sub_commands() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("findgm", "Findgm").await;
        st.enter(&mut gm, "Findgm").await;
        many(
            &gm,
            &[
                ("#find aa 1", "AA ID 1 was not found."),
                ("#find account findgm", "owns the character"),
                ("#find body_type 1", "Humanoid"),
                ("#find bug_category 1", "Video"),
                (
                    "#find character Findgm",
                    "1 Character found matching 'Findgm'.",
                ),
                ("#find class 1", "Warrior (1)"),
                ("#find comparison_type 1", "Not Equal"),
                (
                    "#find currency 1",
                    "There is no currency with an item ID of 1.",
                ),
                ("#find deity 396", "Agnostic (1)"),
                ("#find emote 1", "0 Emotes found matching ID '1'."),
                ("#find faction 1", "Faction ID 1 was not found."),
                ("#find item 1001", "Cloth Cap (1001)"),
                ("#find language 1", "Barbarian"),
                ("#find ldon_theme 1", "Deepest Guk (1)"),
                ("#find npctype 1", "No NPCs matching '1' were found."),
                ("#find object_type 1", "Large Bag"),
                ("#find race 1", "Human (1)"),
                ("#find recipe 1", "Recipe ID 1 could not be found."),
                ("#find skill 1", "1H Slashing"),
                ("#find special_ability 1", "Summon"),
                ("#find spell 1", "Spell ID 1 was not found."),
                ("#find stance 1", "Passive"),
                ("#find task 1", "Task ID 1 was not found."),
                ("#find zone 1", "South Qeynos (qeynos)"),
            ],
        )
        .await;
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

/// `#show` without a target: the state of a fresh character, the zone and the server.
#[test]
fn group7b_show_sub_commands_without_target() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("showgm", "Showgm").await;
        st.enter(&mut gm, "Showgm").await;
        many(
            &gm,
            &[
                ("#show aa_points", "You have no AA Points."),
                ("#show aas", "You have no purchased AAs."),
                ("#show aggro", "Usage: #show aggro"),
                ("#show auto_login", "status is not high enough"),
                ("#show buried_corpse_count", "You have 0 buried corpses."),
                ("#show client_version_summary", "Client Counts"),
                ("#show currencies", "You do not have any currencies."),
                ("#show distance", "You must have a target"),
                (
                    "#show emotes",
                    "You must target an NPC to view their emotes.",
                ),
                ("#show field_of_view", "You must have a target"),
                ("#show flags", "You have no zone flags."),
                ("#show group_info", "You are not in a group."),
                ("#show hatelist", "You must target an NPC"),
                ("#show inventory", "Usage: #show inventory equip"),
                ("#show ip_lookup", "CLEs in memory"),
                ("#show keyring", "Keys on Keyring:"),
                ("#show line_of_sight", "You must have a target"),
                ("#show npc_global_loot", "You must target an NPC"),
                ("#show npc_stats", "You must target an NPC"),
                ("#show npc_type", "Usage: #show npc_type"),
                ("#show peqzone_flags", "You have no PEQZone Flags."),
                ("#show petition", "0 Petitions found."),
                ("#show petition_info", "0 Petitions found."),
                ("#show proximity", "You must target an NPC"),
                ("#show quest_errors", "There are no Quest errors currently."),
                ("#show quest_globals", "0 Quest Globals found."),
                ("#show recipe", "Usage: #show recipe"),
                ("#show spawn_status", "Usage: #show spawn_status all"),
                ("#show special_abilities", "You must target an NPC"),
                ("#show spells", "Usages: #show spells disciplines"),
                ("#show spells_list", "You must target an NPC"),
                ("#show timers", "You have no recast timers."),
                ("#show traps", "No traps were found."),
                (
                    "#show variable g7bnone",
                    "Variable 'g7bnone' was not found.",
                ),
                ("#show waypoints", "You must target an NPC"),
                ("#show who", "1 player."),
                ("#show xtargets", "xtarget slot [0]"),
                ("#show zone_loot", "Items are dropping."),
                ("#show zone_points", "Listing zone points..."),
                ("#show zone_status", "World Locked: No"),
                ("#show zone_variables", "No zone variables set."),
            ],
        )
        .await;
        // the popup windows
        for (cmd, expect) in [
            ("#show buffs", "Spell ID"),
            ("#show content_flags", "flag_name"),
            ("#show network", "Max Packet Size"),
            ("#show network_stats", "Sent Bytes"),
            ("#show server_info", "Operating System Information"),
            ("#show skills", "1H Blunt"),
            ("#show version", "rust-zone"),
            ("#show zone_data", "Fog 1 Colors"),
            ("#show zone_global_loot", "Loottable ID"),
        ] {
            window(&gm, cmd, expect).await;
        }
        // `#show uptime` asks world, which answers on its own: the zone goes on
        gm.say("#show uptime");
        says(&gm, "#loc", "Location for Yourself").await;
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

/// `#set` of a GM at status 250 (the commands above 250 refuse), and the rows these leave behind.
#[test]
fn group7b_set_sub_commands_of_a_gm() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("setgm", "Setgm").await;
        st.enter(&mut gm, "Setgm").await;
        many(
            &gm,
            &[
                (
                    "#set adventure_points 1 1",
                    "Set Deepest Guk Points to 1 for yourself.",
                ),
                (
                    "#set alternate_currency 1 5",
                    "Currency ID 1 could not be found.",
                ),
                (
                    "#set animation 1",
                    "Set animation to Sitting (1) for yourself.",
                ),
                ("#set anon 1", "You are now Anonymous."),
                ("#set bind_point", "Set Bind Point for Yourself"),
                ("#set aa_exp 5", "Usage: #set aa_exp"),
                ("#set aa_points 3", "Usage: #set aa_points"),
                ("#set exp 100", "Usage: #set exp"),
                ("#set crystals 1 1", "Usage: #setcrystals"),
                ("#set endurance 10", "Set yourself to 10 Endurance."),
                ("#set endurance_full", "You now have full Endurance."),
                ("#set flymode 1", "Fly Mode for yourself is now Flying (1)."),
                (
                    "#set gender 1",
                    "Gender changed for yourself to Female (1).",
                ),
                ("#set gm on", "You are now flagged as a GM."),
                ("#set gm_speed on", "Turning GM Speed on for yourself."),
                ("#set god_mode on", "Turning God Mode on for yourself"),
                ("#set haste 50", "GM Haste Bonus set to 50"),
                ("#set hide_me on", "You are now invisible to players below"),
                ("#set hp 100", "Health."),
                ("#set hp_full", "full Health"),
                ("#set invulnerable on", "You are now invulnerable."),
                (
                    "#set last_name Disc",
                    "Last name has been changed and saved for yourself to 'Disc'.",
                ),
                ("#set mana 10", "Mana."),
                ("#set mana_full", "You now have full Mana."),
                ("#set ooc_mute off", "Server OOC is no longer muted."),
                ("#set pvp_points 4", "You now have 4 PVP Points."),
                ("#set race 1", "You are now temporarily a(n) Human (1)."),
                ("#set skill_all_max", "Maxed skills for yourself."),
                ("#set temporary_name Tempname", "Usage: #set temporary_name"),
                (
                    "#set title Sir",
                    "Title has been changed and saved for yourself to 'Sir'.",
                ),
                (
                    "#set title_suffix Esq",
                    "Title suffix has been changed and saved for yourself to 'Esq'.",
                ),
                ("#set weather 0", "The sky clears."),
                (
                    "#set gender_permanent 1",
                    "Gender changed for yourself to Female (1).",
                ),
                (
                    "#set race_permanent 2",
                    "Race changed for yourself to Barbarian (2).",
                ),
                ("#set start_zone 1", "Start Zone Changed for Yourself"),
                // above this status
                ("#set auto_login 1", "status is not high enough"),
                ("#set date 2026 1 1", "status is not high enough"),
                ("#set gm_status 250", "status is not high enough"),
                ("#set hero_model 1", "status is not high enough"),
                ("#set texture 1", "status is not high enough"),
                ("#set time 8 0", "status is not high enough"),
                ("#set time_zone 1 0", "status is not high enough"),
                ("#set zone sky 1", "status is not high enough"),
            ],
        )
        .await;
        // these answer nothing to a client that sets itself: the row says what they did
        for cmd in [
            "#set language 1 10",
            "#set pvp on",
            "#set skill 0 10",
            "#set skill_all 5",
        ] {
            gm.say(cmd);
        }
        says(&gm, "#loc", "Location for Yourself").await;
        gm.camp(Duration::from_millis(1500)).await.expect("camp");
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let row: (String, u8, u16) = c
            .query_first(format!(
                "SELECT last_name, gender, race FROM {p}character_data WHERE name = 'Setgm'"
            ))
            .await
            .unwrap()
            .expect("the character row");
        assert_eq!(
            row,
            ("Disc".to_string(), 1, 2),
            "last name, gender and race are saved"
        );
        let lang: Option<u32> = c
            .query_first(format!(
                "SELECT value FROM {p}character_languages WHERE id = (SELECT id FROM {p}character_data WHERE name = 'Setgm') AND lang_id = 1"
            ))
            .await
            .unwrap();
        assert_eq!(lang, Some(10), "#set language");
        let row: (String, i64, i64) = c
            .query_first(format!(
                "SELECT title, pvp_status, pvp_current_points FROM {p}character_data WHERE name = 'Setgm'"
            ))
            .await
            .unwrap()
            .expect("the character row");
        assert_eq!(
            row,
            ("Sir".to_string(), 1, 4),
            "#set title, pvp and pvp_points"
        );
    });
}

/// `#set` of the commands above status 250, and the NPC-target sub commands of `#show` and `#set`.
#[test]
fn group7b_set_and_show_sub_commands_of_an_admin_with_targets() {
    run_with(vec![], |st| async move {
        let mut gm = gm_with_status(&st, "admingm", "Admingm", 255).await;
        st.enter(&mut gm, "Admingm").await;
        many(
            &gm,
            &[
                ("#set auto_login 1", "Auto login is"),
                ("#show auto_login", "Auto login is"),
                ("#set date 2026 1 1", "Setting world time to 2026/1/1"),
                (
                    "#set gm_status 250",
                    "Usage: #set gm_status [Status] [Account Name]",
                ),
                ("#set texture 1", "Texture Changed for You"),
                ("#set time 8 0", "Setting world time to 08:00 AM."),
                ("#set time_zone 1 0", "Setting timezone to 01:00 AM."),
                ("#set zone sky 1", "Sky Changed"),
                ("#set server_locked off", "World unlocked."),
                ("#set loginserver_info", "Usage: #set lsinfo"),
                ("#set password newpw", "Usage: #set password"),
            ],
        )
        .await;
        // silent: the motd goes to world, the hero model to the client's own look
        gm.say("#set hero_model 1");
        gm.say("#set motd hello");
        says(&gm, "#loc", "Location for Yourself").await;

        // an NPC target
        let id = target_new_npc(&st, &gm).await;
        many(
            &gm,
            &[
                ("#show distance", "units from you."),
                ("#show emotes", "emotes on Emote ID"),
                ("#show field_of_view", "You are behind"),
                ("#show hatelist", "has nothing on its hatelist."),
                ("#show line_of_sight", "You have line of sight to"),
                ("#show special_abilities", "has no special abilities."),
                ("#show spells_list", "has no AI spells."),
                ("#show waypoints", "is not a part of any grid."),
                ("#show recipe 1", "has no entries or could not be found."),
                ("#show aggro 100", "Describing aggro for"),
                ("#show spawn_status all", "Spawns found."),
                ("#show spells spells", "any spells memorized."),
                ("#show spells disciplines", "any disciplines learned."),
                ("#set frozen on", "You have frozen"),
                ("#set frozen off", "You have unfrozen"),
                ("#set temporary_name Tempname", "temporarily."),
            ],
        )
        .await;
        says(&gm, "#show npc_stats", &format!("Entity ID: {id}")).await;
        window(&gm, "#show npc_global_loot", "Loottable ID").await;
        gm.say("#show proximity");
        says(&gm, "#show distance", "units from you.").await;

        // the GM itself
        let me = gm.with_model(|m| m.me.id);
        gm.target_id(me);
        tokio::time::sleep(Duration::from_millis(500)).await;
        many(
            &gm,
            &[
                ("#set frozen on", "You cannot use this command on yourself."),
                ("#show hatelist", "You must target an NPC"),
                ("#show npc_stats", "You must target an NPC"),
            ],
        )
        .await;
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}

/// `#set checksum` and `#set class_permanent` (which kicks the character: the row is saved).
#[test]
fn group7b_set_checksum_and_permanent_class() {
    run_with(vec![], |st| async move {
        let mut gm = gm_with_status(&st, "permgm", "Permgm", 255).await;
        st.enter(&mut gm, "Permgm").await;
        says(&gm, "#set checksum", "Attempting to reload Rules globally.").await;
        gm.say("#set class_permanent 2");
        let p = st.prefix.clone();
        let mut class = 0u8;
        for _ in 0..25 {
            class = st
                .conn()
                .await
                .query_first(format!(
                    "SELECT class FROM {p}character_data WHERE name = 'Permgm'"
                ))
                .await
                .unwrap()
                .unwrap_or(0);
            if class == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        assert_eq!(class, 2, "#set class_permanent saves the class");
    });
}

/// `#set name` on another client: the name filter refuses a short name, a good one is saved to the row.
#[test]
fn group7b_set_name_of_a_client() {
    run_with(vec![], |st| async move {
        let mut gm = gm_with_status(&st, "namegm", "Namegm", 255).await;
        st.enter(&mut gm, "Namegm").await;
        let mut other = st.new_character("nameother", "Nameother").await;
        st.enter(&mut other, "Nameother").await;
        tokio::time::sleep(Duration::from_millis(1000)).await;
        assert!(gm.target_name("Nameother"), "the other client is in sight");
        tokio::time::sleep(Duration::from_millis(800)).await;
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
