//! GM commands that no other scenario names: a GM bot (status 250) says each command in the zone and waits for
//! the server's own answer. Most are said without arguments, where the command answers with its usage line: that
//! drives the command table of the zone, the status check and the argument parsing of each command without
//! touching anything. Each runs a real stack (scratch tables) with bots speaking the RoF2 wire; they skip
//! without `EQEMU_SERVER_DIR`.

#[allow(dead_code, unused_imports)]
use crate::common;

use common::*;
use eq_bot::scenario::gm_say;
use mysql_async::prelude::Queryable;

/// Say `cmd` and wait for a server text with `expect`.
async fn answers(gm: &eq_bot::Bot, cmd: &str, expect: &str) {
    gm_say(gm, cmd, expect)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
}

/// The usage line of a command said without arguments (the answer of `Command::...` when nothing is given).
#[test]
fn group7_gm_commands_without_arguments_answer_their_usage() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("usagegm", "Usagegm").await;
        st.enter(&mut gm, "Usagegm").await;
        for (cmd, expect) in [
            ("#appearance", "Usage: #appearance"),
            ("#chat", "Usage: #chat"),
            ("#copycharacter", "Usage: #copycharacter"),
            ("#countitem", "Usage: #countitem"),
            ("#delpetition", "Usage: #delpetition"),
            ("#doanim", "Usage: #doanim"),
            ("#exptoggle", "Usage: #exptoggle"),
            ("#ipban", "Usage: #ipban"),
            ("#kick", "Usage: #kick"),
            ("#lootsim", "Usage: #lootsim"),
            ("#makepet", "Usage: #makepet"),
            ("#memspell", "Usage: #memspell"),
            ("#movechar", "Usage: #movechar"),
            ("#nudge", "Usage: #nudge"),
            ("#nukeitem", "Usage: #nukeitem"),
            ("#peqzone", "Usage: #peqzone"),
            ("#push", "Usage: #push"),
            ("#removeitem", "Usage: #removeitem"),
            ("#resetaa", "Usage: #resetaa"),
            ("#resetaa_timer", "Usage: #resetaa_timer"),
            ("#revoke", "Usage: #revoke"),
            ("#scribespell", "Usage: #scribespell"),
            ("#scribespells", "Usage: #scribespells"),
            ("#stun", "Usage: #stun"),
            ("#suspend", "Usage: #suspend"),
            ("#suspendmulti", "Usage: #suspendmulti"),
            ("#traindisc", "Usage: #traindisc"),
            ("#unmemspell", "Usage: #unmemspell"),
            ("#unscribespell", "Usage: #unscribespell"),
            ("#untraindisc", "Usage: #untraindisc"),
            ("#wc", "Usage: #wc"),
            ("#zonebootup", "Usage: #zonebootup"),
        ] {
            answers(&gm, cmd, expect).await;
        }
        // AccountStatus::GMImpossible upstream: nobody has the status
        answers(
            &gm,
            "#mysql",
            "Your status is not high enough to use this command.",
        )
        .await;
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// `#loc`, the zone and entity variables (set, delete, clear) and `#countitem` of an item that does not exist.
#[test]
fn group7_gm_commands_with_state_answer_what_they_did() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("stategm", "Stategm").await;
        st.enter(&mut gm, "Stategm").await;
        answers(&gm, "#loc", "Location for Yourself | XYZ:").await;
        answers(
            &gm,
            "#zonevariable set g7zone hello",
            "Set a zone variable named 'g7zone' to a value of 'hello'.",
        )
        .await;
        answers(
            &gm,
            "#zonevariable delete g7zone",
            "Deleted a zone variable named 'g7zone'.",
        )
        .await;
        answers(
            &gm,
            "#zonevariable clear",
            "There are no zone variables to clear.",
        )
        .await;
        answers(
            &gm,
            "#entityvariable set g7ent 42",
            "Set an entity variable named 'g7ent' to a value of '42'",
        )
        .await;
        answers(
            &gm,
            "#entityvariable delete g7ent",
            "Deleted an entity variable named 'g7ent'",
        )
        .await;
        answers(
            &gm,
            "#entityvariable clear",
            "not have any entity variables to clear",
        )
        .await;
        answers(
            &gm,
            "#countitem 99999999",
            "Item ID 99999999 could not be found.",
        )
        .await;
        // the zone's loot tables are read again (Zone::ReloadLootTables)
        answers(&gm, "#reload loot", "Loot reloaded").await;
        // the skills window of the GM itself (Client::ShowSkillsWindow)
        eq_bot::scenario::gm_window(&gm, "#myskills", "<table>")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        // the GM's own corpses go (Client::DepopAllCorpses; it has none, the command still answers)
        let me = gm.with_model(|m| m.me.id);
        gm.target_id(me);
        gm.wait_until(|m| m.target == Some(me), std::time::Duration::from_secs(5))
            .await
            .expect("target itself");
        answers(&gm, "#corpse depopall", "Depopping all player corpses for").await;
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// Commands that answer their usage line when said without arguments or with `help` (zone/gm_commands/ban.cpp,
/// bugs.cpp, dye.cpp, emote.cpp, flagedit.cpp, givemoney.cpp, takeplatinum.cpp, nukebuffs.cpp, scale.cpp, rules.cpp).
/// Before, no scenario said them, so a command missing from the table or answering differently went unseen.
#[test]
fn group7_gm_commands_usage_second_batch() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("usagetwogm", "Usagetwogm").await;
        st.enter(&mut gm, "Usagetwogm").await;
        for (cmd, expect) in [
            ("#ban", "Usage: #ban [Character Name] [Reason]"),
            ("#bugs", "Usage: #bugs close [Bug ID]"),
            ("#dye", "Command Syntax: #dye help"),
            ("#emote", "Usage: #emote [Name] [Type] [Message]"),
            ("#flagedit", "Usage: #flagedit lock"),
            ("#givemoney", "Usage: #givemoney [Platinum]"),
            ("#takeplatinum", "Usage: #takeplatinum [Platinum]"),
            ("#nukebuffs help", "Usage: #nukebuffs beneficial"),
            ("#scale", "Usage: #scale [Scale Type]"),
            ("#rules", "Usage: #rules listsets"),
        ] {
            answers(&gm, cmd, expect).await;
        }
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// Commands that change the GM itself and answer what they did (zone/gm_commands/givemoney.cpp,
/// takeplatinum.cpp, nukebuffs.cpp: `Strings::Money` text, `GetTargetDescription` says "yourself").
/// Before, no scenario said them.
#[test]
fn group7_gm_commands_on_self_answer_what_they_did() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("selfgm", "Selfgm").await;
        st.enter(&mut gm, "Selfgm").await;
        answers(
            &gm,
            "#givemoney 5 2 1",
            "Added 5 platinum, 2 gold, and 1 silver to yourself.",
        )
        .await;
        answers(
            &gm,
            "#takeplatinum 3",
            "Subtracted 3 platinum from yourself.",
        )
        .await;
        answers(
            &gm,
            "#takeplatinum 999999",
            "Unable to subtract 999,999 platinum from yourself.",
        )
        .await;
        answers(&gm, "#nukebuffs", "Faded all buffs for yourself.").await;
        answers(
            &gm,
            "#nukebuffs beneficial",
            "Faded all beneficial buffs for yourself.",
        )
        .await;
        answers(
            &gm,
            "#nukebuffs detrimental",
            "Faded all detrimental buffs for yourself.",
        )
        .await;
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// Commands that answer their usage lines when said without arguments (zone/gm_commands/list.cpp, gmzone.cpp,
/// grid.cpp, interrogateinv.cpp (`help`), instance.cpp, worldwide.cpp, profanity.cpp, tune.cpp).
/// Before, no scenario said them.
#[test]
fn group7_gm_commands_usage_third_batch() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("usagethreegm", "Usagethreegm").await;
        st.enter(&mut gm, "Usagethreegm").await;
        for (cmd, expect) in [
            (
                "#list",
                "Usage: #list [bots|corpses|doors|npcs|objects|players]",
            ),
            ("#gmzone", "Usage: #gmzone [Zone ID|Zone Short Name]"),
            ("#grid", "Usage: #grid add [Grid ID]"),
            (
                "#interrogateinv help",
                "Usage: #interrogateinv [log] [silent]",
            ),
            (
                "#instance",
                "Usage: #instance create [Zone ID|Zone Short Name]",
            ),
            ("#worldwide", "Usage: #worldwide cast [Spell ID]"),
            ("#profanity", "Usage: #profanity add [Word]"),
            ("#tune", "Syntax: #tune [subcommand]."),
        ] {
            answers(&gm, cmd, expect).await;
        }
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// NPC commands (zone/gm_commands/attack.cpp, npcsay.cpp, npcshout.cpp, npcemote.cpp): without an NPC target
/// each says "You must target an NPC to use this command."; with one, the usage lines, `#attack` of a name
/// nobody has, and `#npcsay` / `#npcshout` (the NPC's `Say` / `Shout` reach the GM as channel messages).
/// Before, no scenario said them.
#[test]
fn group7_gm_npc_commands_answer_with_and_without_a_target() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("npccmdgm", "Npccmdgm").await;
        st.enter(&mut gm, "Npccmdgm").await;
        for cmd in ["#attack x", "#npcsay x", "#npcshout x", "#npcemote x"] {
            answers(&gm, cmd, "You must target an NPC to use this command.").await;
        }
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let ty: u32 = c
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
            std::time::Duration::from_secs(10),
        )
        .await
        .expect("the NPC spawns");
        let npc = gm
            .with_model(|m| m.spawns.keys().copied().find(|k| !known.contains(k)))
            .unwrap();
        gm.target_id(npc);
        gm.wait_until(|m| m.target == Some(npc), std::time::Duration::from_secs(5))
            .await
            .expect("target the NPC");
        answers(&gm, "#attack", "Usage: #attack [Entity Name]").await;
        answers(&gm, "#npcsay", "Usage: #npcsay [Message]").await;
        answers(&gm, "#npcshout", "Usage: #npcshout [Message]").await;
        answers(&gm, "#npcemote", "Usage: #npcemote [Message]").await;
        answers(
            &gm,
            "#attack Nobodyhere",
            "No entity by the name of 'Nobodyhere' could be found.",
        )
        .await;
        // Mob::Say / Mob::Shout: MessageCloseString of string id 1032 / 1034 (GENERIC_SAY / GENERIC_SHOUT)
        for (cmd, string_id) in [
            ("#npcsay g7say hello", 1032),
            ("#npcshout g7shout hello", 1034),
        ] {
            gm.say(cmd);
            gm.wait_until(
                |m| m.messages.contains(&string_id),
                std::time::Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|e| panic!("`{cmd}`: the NPC does not speak: {e}"));
        }
        gm.say("#depop");
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// Usage lines of commands said without arguments (zone/gm_commands/camerashake.cpp, disablerecipe.cpp,
/// enablerecipe.cpp, goto.cpp, movement.cpp, resetdisc_timer.cpp, appearanceeffects.cpp, ai.cpp,
/// modifynpcstat.cpp, faction.cpp), and `#acceptrules` twice (acceptrules.cpp: the agreement is recorded,
/// then "You have already agreed to the rules."). Before, no scenario said them.
#[test]
fn group7_gm_commands_usage_fifth_batch() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("usagefivegm", "Usagefivegm").await;
        st.enter(&mut gm, "Usagefivegm").await;
        for (cmd, expect) in [
            (
                "#camerashake",
                "Usage: #camerashake [Duration (Milliseconds)]",
            ),
            ("#disablerecipe", "Usage: #disablerecipe [Recipe ID]"),
            ("#enablerecipe", "Usage: #enablerecipe [Recipe ID]"),
            ("#goto", "Usage: #goto [x y z] [h]"),
            (
                "#movement",
                "Usage: #movement [clear|packet|rotate|run|stats|stop|walk]",
            ),
            ("#resetdisc_timer", "Usage: #resetdisc_timer all"),
            ("#appearanceeffects", "Usage: #appearanceeffects help"),
            ("#ai", "Usage: #ai consider [Mob Name]"),
            ("#modifynpcstat", "Usage: #modifynpcstat [Stat] [Value]"),
            ("#faction", "Usage: #faction review"),
            ("#acceptrules", "agreed to the rules."),
            ("#acceptrules", "You have already agreed to the rules."),
        ] {
            answers(&gm, cmd, expect).await;
        }
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// Commands of a GM on itself that empty something (zone/gm_commands/undye.cpp, untraindiscs.cpp,
/// unmemspells.cpp, emptyinventory.cpp). The first `#unmemspells` / `#emptyinventory` may answer nothing or
/// a count (it depends on the character); the second always finds nothing left.
/// Before, no scenario said them.
#[test]
fn group7_gm_commands_that_empty_something_on_self() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("emptygm", "Emptygm").await;
        st.enter(&mut gm, "Emptygm").await;
        answers(&gm, "#undye", "Undyed armor for yourself.").await;
        answers(&gm, "#untraindiscs", "All disciplines removed.").await;
        gm.say("#unmemspells");
        answers(&gm, "#unmemspells", "You have no spells to unmemorize.").await;
        gm.say("#emptyinventory");
        answers(&gm, "#emptyinventory", "You have no items to delete.").await;
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// Commands that need a target answer so when the GM has none (zone/gm_commands/save.cpp, giveitem.cpp,
/// grantaa.cpp, npcloot.cpp, npcedit.cpp, roambox.cpp, petitems.cpp, fleeinfo.cpp, randomfeatures.cpp,
/// picklock.cpp, sensetrap.cpp, disarmtrap.cpp). Before, no scenario said them.
#[test]
fn group7_gm_commands_without_a_target_say_what_they_need() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("notargetgm", "Notargetgm").await;
        st.enter(&mut gm, "Notargetgm").await;
        for (cmd, expect) in [
            (
                "#save",
                "You must target a player or player corpse to use this command.",
            ),
            (
                "#giveitem 1425",
                "You must target a player to use this command.",
            ),
            (
                "#grantaa 1",
                "You must target a player to use this command.",
            ),
            (
                "#npcloot",
                "You must target an NPC or a Corpse to use this command.",
            ),
            ("#npcedit", "You must target an NPC to use this command."),
            ("#roambox", "You need a valid NPC target for this command"),
            (
                "#petitems",
                "You must have a pet or target a bot's pet to use this command.",
            ),
            ("#fleeinfo", "Please target a NPC to use this command on."),
            (
                "#randomfeatures",
                "You must have a target to use this command.",
            ),
            ("#picklock", "You must target an NPC to use this command."),
            ("#sensetrap", "You must target an NPC to use this command."),
            ("#disarmtrap", "You must target an NPC to use this command."),
        ] {
            answers(&gm, cmd, expect).await;
        }
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// With an NPC targeted: `#npcloot`, `#npcedit`, `#npcspawn` without arguments say their usage and
/// `#modifynpcstat` refuses a stat that does not exist (zone/gm_commands/npcloot.cpp, npcedit.cpp, npcspawn.cpp,
/// modifynpcstat.cpp); `#npceditmass usage` and `#spawneditmass` say theirs with no target. Before, no scenario
/// said them.
#[test]
fn group7_gm_npc_edit_commands_say_their_usage() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("npceditgm", "Npceditgm").await;
        st.enter(&mut gm, "Npceditgm").await;
        answers(
            &gm,
            "#npceditmass usage",
            "#npceditmass search_column [exact_match: =]search_value change_column change_value (apply)",
        )
        .await;
        answers(
            &gm,
            "#spawneditmass",
            "Usage: #spawneditmass [Search Criteria] [Edit Option] [Edit Value] [Apply]",
        )
        .await;
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let ty: u32 = c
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
            std::time::Duration::from_secs(10),
        )
        .await
        .expect("the NPC spawns");
        let npc = gm
            .with_model(|m| m.spawns.keys().copied().find(|k| !known.contains(k)))
            .unwrap();
        gm.target_id(npc);
        gm.wait_until(|m| m.target == Some(npc), std::time::Duration::from_secs(5))
            .await
            .expect("target the NPC");
        answers(&gm, "#npcloot", "Usage: #npcloot add [Item ID]").await;
        answers(&gm, "#npcedit", "Usage: #npcedit name [Name]").await;
        answers(
            &gm,
            "#npcspawn",
            "Command Syntax: #npcspawn [Add|Create|Delete|Remove|Update|Clone|Help]",
        )
        .await;
        answers(
            &gm,
            "#modifynpcstat",
            "Usage: #modifynpcstat [Stat] [Value]",
        )
        .await;
        answers(
            &gm,
            "#modifynpcstat nosuchstat 1",
            "Stat 'nosuchstat' does not exist.",
        )
        .await;
        gm.say("#depop");
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// Usage and refusal lines of commands said without arguments or a target (zone/gm_commands/advnpcspawn.cpp,
/// dbspawn2.cpp, delacct.cpp, editmassrespawn.cpp, raidloot.cpp, zoneshutdown.cpp, petname.cpp, refreshgroup.cpp,
/// spawnfix.cpp, merchantshop.cpp, clearxtargets.cpp). Before, no scenario said them.
#[test]
fn group7_gm_commands_usage_and_refusals_ninth_batch() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("ninthgm", "Ninthgm").await;
        st.enter(&mut gm, "Ninthgm").await;
        for (cmd, expect) in [
            ("#advnpcspawn", "Usage: #advnpcspawn addentry"),
            ("#dbspawn2", "Usage: #dbspawn2 [Spawngroup ID]"),
            ("#delacct", "Format: #delacct [Account ID|Account Name]"),
            (
                "#editmassrespawn usage",
                "#editmassrespawn [exact_match: =]npc_type_name new_respawn_seconds (apply)",
            ),
            (
                "#raidloot",
                "Usage: #raidloot [All|GroupLeader|RaidLeader|Selected]",
            ),
            (
                "#zoneshutdown",
                "Usage: #zoneshutdown instance [Instance ID]",
            ),
            ("#petname", "You must target your pet to use this command."),
            ("#refreshgroup", "You are not in a group."),
            ("#spawnfix", "You must target an NPC to use this command."),
            ("#merchantshop", "You must target a merchant."),
            ("#clearxtargets help", "Usage: #clearxtargets"),
        ] {
            answers(&gm, cmd, expect).await;
        }
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// The first line of the help or usage that commands say without arguments (zone/gm_commands/logs.cpp, wp.cpp,
/// wpadd.cpp, feature.cpp, fixmob.cpp, guild.cpp, object_manipulation.cpp, parcels.cpp, databuckets.cpp, dz.cpp,
/// zone_instance.cpp, faction_association.cpp, evolving_items.cpp, npccast.cpp) and the answers of `#zsave`.
/// Before, no scenario said them.
#[test]
fn group7_gm_commands_help_lines_tenth_batch() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("tenthgm", "Tenthgm").await;
        st.enter(&mut gm, "Tenthgm").await;
        for (cmd, expect) in [
            ("#logs", "#logs list - Shows current log settings"),
            (
                "#wp",
                "Usage: #wp [add|delete] [grid_id] [pause] [waypoint_id] [-h]",
            ),
            ("#wpadd", "You must target an NPC to use this."),
            ("#feature", "Usage: #feature beard [Beard]"),
            ("#fixmob", "Usage: #fixmob beard [Next|Previous]"),
            (
                "#guild",
                "#guild create [Character ID|Character Name] [Guild Name]",
            ),
            ("#object", "# Object Commands"),
            ("#parcels", "#parcels listdb [Character Name]"),
            (
                "#databuckets",
                "Usage: #databuckets delete [Key] [Character ID] [NPC ID] [Bot ID]",
            ),
            ("#dz", "#dz usage:"),
            (
                "#zoneinstance",
                "Usage: #zoneinstance [Instance ID] [X] [Y] [Z]",
            ),
            (
                "#factionassociation",
                "Usage: #factionassociation <factionid> <amount>",
            ),
            (
                "#evolve",
                "#evolve item item_id (Shows evolve values within the iteminstance)",
            ),
            ("#npccast", "You must target an NPC to use this command."),
            ("#zsave", "Zone header saved successfully."),
        ] {
            answers(&gm, cmd, expect).await;
        }
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// `#rl` and `#opcode` are `#reload logs` and `#reload opcodes`, `#rq` is `#reload quest` (`command_reload`
/// rewrites the command and drops its arguments); `#summonburiedplayercorpse` of a GM with no buried corpse.
/// Before, `#rl` and `#opcode` answered the list of reload types instead of reloading.
#[test]
fn group7_gm_reload_aliases_and_buried_corpses() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("aliasgm", "Aliasgm").await;
        st.enter(&mut gm, "Aliasgm").await;
        for (cmd, expect) in [
            (
                "#rl",
                "Attempting to reload [Logs] locally from command [#reload logs]",
            ),
            (
                "#opcode",
                "Attempting to reload [Opcodes] locally from command [#reload opcodes]",
            ),
            (
                "#rq",
                "Attempting to reload [Quests] locally from command [#reload quest]",
            ),
            (
                "#summonburiedplayercorpse",
                "You do not have any buried corpses.",
            ),
        ] {
            answers(&gm, cmd, expect).await;
        }
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}

/// The safe commands that were left: ones with an answer are asserted on it (zone/gm_commands/corpsefix.cpp,
/// devtools.cpp, mystats.cpp, path.cpp); `#apply_shared_memory` / `#load_shared_memory` answer Rust-only text
/// (C++ runs the shared memory loader process; this server keeps no shared memory), and `#door` / `#gearup`
/// answer that their tool table is missing (C++ also does for `#gearup`; for `#door` it downloads the SQL, which
/// this port never does). The commands that answer nothing (`#hp` sends HP, `#interrupt`, `#illusionblock`,
/// `#sendzonespawns`, `#fish`, `#forage`, `#dzkickplayers`, `#invsnapshot`, `#augmentitem`, `#serverrules`,
/// `#unscribespells`, `#zoneshard`) are said and a following `#loc` shows the zone still answers.
/// Before, no scenario said them.
#[test]
fn group7_gm_commands_safe_rest() {
    run_with(vec![], |st| async move {
        let mut gm = st.new_gm("restgm", "Restgm").await;
        st.enter(&mut gm, "Restgm").await;
        for (cmd, expect) in [
            ("#corpsefix", "There were no nearby NPC corpses to fix."),
            ("#devtools", "Developer Tools Menu"),
            ("#mystats", "Base Race:"),
            (
                "#path",
                "#path show: Plots a path from the user to their target.",
            ),
            (
                "#apply_shared_memory",
                "This server keeps no shared memory: items and spells are read from the database, reloading them.",
            ),
            (
                "#load_shared_memory",
                "This server keeps no shared memory: items and spells are read from the database, reloading them.",
            ),
            ("#door", "does not exist"),
            ("#gearup", "Table [tool_gearup_armor_sets] does not exist."),
        ] {
            answers(&gm, cmd, expect).await;
        }
        for cmd in [
            "#hp",
            "#interrupt",
            "#illusionblock",
            "#sendzonespawns",
            "#fish",
            "#forage",
            "#dzkickplayers",
            "#invsnapshot",
            "#augmentitem",
            "#serverrules",
            "#unscribespells",
            "#zoneshard",
        ] {
            gm.say(cmd);
            answers(&gm, "#loc", "Location for Yourself").await;
        }
        gm.camp(std::time::Duration::from_millis(500))
            .await
            .expect("camp");
    });
}
