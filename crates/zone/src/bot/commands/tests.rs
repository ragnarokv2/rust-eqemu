//! The bot command parser and the commands of B3. The C++ is zone/bot_command.cpp and zone/bot_commands/*.cpp
//! at 1d9cb5c. The tests that need a database make the `bot_*` tables under a scratch prefix
//! (`eq_db_repos::bot_scratch`) and skip without `EQEMU_SERVER_DIR`.

use eq_db_repos::tables::bot_data::BotData;
use eq_rof2::ops::{OP_FormattedMessage, OP_OnLevelMessage, OP_SpecialMesg};

use super::BotCommands;
use super::manage::{is_valid_bot_stance, is_valid_name, stance_name};
use crate::Server;
use crate::bot::spawn::bot_from_data;
use crate::client::{Client, ClientState, ConnState};
use crate::itest;

fn server() -> (Server, u16) {
    let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
    s.rules.set("Bots:Enabled", "true");
    // the table without a database: every command under its own name (bot_command_init adds the aliases)
    s.bot_commands = BotCommands::built_in();
    s.bot_commands.loaded = true;
    let id = client(&mut s, "Owner", 42, 0);
    (s, id)
}

fn client(s: &mut Server, name: &str, character_id: u32, admin: i16) -> u16 {
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = name.as_bytes().to_vec();
    c.character_id = character_id;
    c.admin = admin;
    c.level = 10;
    c.position = [10.0, 20.0, 30.0, 0.0];
    s.entity.add_client(c)
}

fn row(bot_id: u32, owner: u32, name: &str, class: i8) -> BotData {
    BotData {
        bot_id,
        owner_id: owner,
        name: name.into(),
        class_: class,
        race: 1,
        level: 10,
        hp: 100,
        ..Default::default()
    }
}

/// A spawned bot of the client `owner` (an entity of the zone, owner link set).
fn spawned(s: &mut Server, owner: u16, bot_id: u32, name: &str, class: i8) -> u16 {
    let cid = s.entity.clients[&owner].character_id;
    let mut n = bot_from_data(&row(bot_id, cid, name, class), None);
    n.bot.as_deref_mut().unwrap().owner = Some(owner);
    s.add_bot(n)
}

/// The text of the chat messages the client got (other packets stay in its outbox).
fn said(s: &mut Server, id: u16) -> Vec<String> {
    let c = s.entity.clients.get_mut(&id).unwrap();
    let (mine, rest): (Vec<_>, Vec<_>) = c
        .outbox
        .drain(..)
        .partition(|(op, _)| *op == OP_SpecialMesg);
    c.outbox.extend(rest);
    mine.into_iter()
        .map(|(_, d)| {
            let text = &d[d.len().min(24)..];
            String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default()).into_owned()
        })
        .collect()
}

/// The (string id, type, arguments) of the formatted messages the client got.
fn formatted(s: &mut Server, id: u16) -> Vec<(u32, u32, Vec<String>)> {
    let c = s.entity.clients.get_mut(&id).unwrap();
    let (mine, rest): (Vec<_>, Vec<_>) = c
        .outbox
        .drain(..)
        .partition(|(op, _)| *op == OP_FormattedMessage);
    c.outbox.extend(rest);
    mine.into_iter()
        .map(|(_, d)| {
            let n = |i: usize| u32::from_le_bytes(d[i..i + 4].try_into().unwrap());
            let args = d[12..]
                .split(|&b| b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect();
            (n(4), n(8), args)
        })
        .collect()
}

async fn run(s: &mut Server, id: u16, line: &str) -> (i32, Vec<String>) {
    let r = s.bot_command_dispatch(id, line.as_bytes()).await;
    (r, said(s, id))
}

fn target(s: &mut Server, id: u16, t: u16) {
    s.entity.clients.get_mut(&id).unwrap().combat.target = Some(t);
}

/// bot.cpp:1370 `Bot::IsValidName`: 4 to 15 characters, no space or underscore, a lower case first letter
/// is raised, no capital after the first unless `Bots:AllowCamelCaseNames`.
#[test]
fn bot_names_follow_is_valid_name() {
    let mut n = "alpha".to_string();
    assert!(is_valid_name(&mut n, false));
    assert_eq!(n, "Alpha");
    for (name, camel, ok) in [
        ("", false, false),
        ("Abc", false, false),
        ("Abcdefghijklmnop", false, false),
        ("Abcdefghijklmno", false, true),
        ("Al pha", false, false),
        ("Al_pha", false, false),
        ("AlPha", false, false),
        ("AlPha", true, true),
        ("Alpha1", false, true),
    ] {
        assert_eq!(is_valid_name(&mut name.to_string(), camel), ok, "{name}");
    }
}

/// common/emu_constants.h:739 `stance_names`, bot.cpp:13458 `Bot::IsValidBotStance` (Reactive, Efficient2 and
/// Unknown are not stances a bot can be set to).
#[test]
fn stances_have_the_upstream_names_and_valid_ids() {
    assert_eq!(stance_name(9), "AE Burn");
    assert_eq!(stance_name(8), "Efficient");
    assert_eq!(stance_name(0), "Unknown");
    let valid: Vec<u8> = (0..=10).filter(|&s| is_valid_bot_stance(s)).collect();
    assert_eq!(valid, vec![1, 2, 3, 5, 6, 7, 9]);
}

/// bot_command.cpp:349 `bot_command_real_dispatch`: -2 for a word that is no command, -1 and the message for
/// a status below the command's access (`^botclone` is GM Mgmt, 200), 0 for a command that ran. Without the
/// `bot_command_settings` table (`bot_command_not_avail`) the answer is "Bot commands not available.".
#[tokio::test]
async fn dispatch_checks_the_name_and_the_access_level() {
    let (mut s, id) = server();
    assert_eq!(run(&mut s, id, "^nosuchcommand").await, (-2, vec![]));
    let (r, m) = run(&mut s, id, "^botclone").await;
    assert_eq!(r, -1);
    assert_eq!(
        m,
        vec!["Your access level is not high enough to use this bot command."]
    );
    let gm = client(&mut s, "Gm", 43, 200);
    // a command of the table that is not ported answers, it is not "not recognized"
    assert_eq!(run(&mut s, gm, "^botclone help").await.0, 0);

    // no table: the init finds none (a dead database), the dispatch is bot_command_not_avail
    let (mut s, id) = server();
    s.bot_commands = Default::default();
    assert_eq!(
        run(&mut s, id, "^help").await,
        (-1, vec!["Bot commands not available.".to_string()])
    );
}

/// bot_help.cpp:20 `bot_command_help`: every command the status may use, `^name - description`, the count
/// and the last line; an argument is a substring of the name.
#[tokio::test]
async fn help_lists_the_commands_of_the_status() {
    let (mut s, id) = server();
    let (r, m) = run(&mut s, id, "^help").await;
    assert_eq!(r, 0);
    // 123 commands at Player access (^botclone and ^timer are GM Mgmt), "help" and the 2 lines around
    let listed = super::table::BOT_COMMANDS
        .iter()
        .filter(|c| c.2 == 0)
        .count();
    assert_eq!(m.len(), listed + 3);
    assert_eq!(m[0], "Available EQEMu bot commands:");
    assert_eq!(
        m[1],
        "^actionable - Lists actionable command arguments and use descriptions"
    );
    assert_eq!(m[m.len() - 2], format!("{listed} bot commands listed."));
    assert_eq!(
        m[m.len() - 1],
        "type ^command [help | usage] for more information"
    );
    let (_, m) = run(&mut s, id, "^help guar").await;
    assert_eq!(
        m[1],
        "^guard - Orders bots to guard their current positions"
    );
    assert_eq!(m[2], "1 bot command listed.");
}

/// bot_command.h:617 `ActionableBots::PopulateSBL`: the "no bots" message for each kind of argument. The
/// upstream tests the mask with the enum value of the type, not its bit (`ab_mask & ab_type`): `target`
/// is 1 and a mask with bit 0 (`ABM_Target`) passes it, `byname` is 2 and `ABM_ByName` is 2.
#[test]
fn populate_sbl_says_why_it_found_none() {
    use super::actionable::{AbType, abm};
    let (mut s, id) = server();
    let (t, l) = s.bot_populate_sbl(id, "", abm::TARGET | abm::TYPE2, Some(""), 0);
    assert_eq!((t, l), (AbType::None, vec![]));
    let (t, _) = s.bot_populate_sbl(id, "byclass", abm::TYPE2, None, 2);
    assert_eq!(t, AbType::None);
    let (t, _) = s.bot_populate_sbl(id, "bogus", abm::TYPE2, Some("x"), 0);
    assert_eq!(t, AbType::None);
    let (t, l) = s.bot_populate_sbl(id, "all", abm::SPAWNED_ALL, None, 0);
    assert_eq!((t, l), (AbType::All, vec![]));
    assert_eq!(
        said(&mut s, id),
        vec![
            "You have no spawned bots meeting this criteria - type: 'target', name: ''",
            "You have no spawned bots meeting this criteria - type: 'byclass', class: '2'",
            // `bogus` is ABT_None (0): no mask bit is set by it
            "This command does not allow 'ActionableBot' criteria 'bogus'",
        ]
    );
}

/// `ActionableBots::PopulateSBL` with bots: `spawned` is all of the owner's bots in entity order, `byname`
/// ignores case, `byclass` and `byrace` filter, a bot of another owner is never selected.
#[test]
fn populate_sbl_selects_the_owners_bots() {
    use super::actionable::{AbType, abm};
    let (mut s, id) = server();
    let other = client(&mut s, "Other", 43, 0);
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    let b = spawned(&mut s, id, 2, "Beta", 2);
    let _c = spawned(&mut s, other, 3, "Gamma", 1);
    let sel = |s: &mut Server, arg: &str, name: Option<&str>, cr: u16| {
        s.bot_populate_sbl(id, arg, abm::TYPE1, name, cr)
    };
    assert_eq!(
        sel(&mut s, "spawned", None, 0),
        (AbType::Spawned, vec![a, b])
    );
    assert_eq!(
        sel(&mut s, "byname", Some("bETA"), 0),
        (AbType::ByName, vec![b])
    );
    assert_eq!(sel(&mut s, "byclass", None, 1), (AbType::Class, vec![a]));
    assert_eq!(sel(&mut s, "byrace", None, 1), (AbType::Race, vec![a, b]));
    target(&mut s, id, b);
    assert_eq!(sel(&mut s, "", Some(""), 0), (AbType::Target, vec![b]));
    // somebody else's bot is no target of ours
    target(&mut s, id, _c);
    assert_eq!(sel(&mut s, "target", Some(""), 0).0, AbType::None);
}

/// bot_guard.cpp:20 and bot_hold.cpp:20: `guard` stops the bot and sets the guard point and flag, `clear` drops
/// it; one bot answers with `RaidGroupSay` (GENERIC_SAY, 1032, in `Chat::PetResponse`), more with a count.
#[tokio::test]
async fn guard_and_hold_set_and_clear_the_flags() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    let b = spawned(&mut s, id, 2, "Beta", 2);
    s.entity.npcs.get_mut(&a).unwrap().position = [1.0, 2.0, 3.0, 4.0];
    assert_eq!(
        run(&mut s, id, "^guard spawned").await.1,
        vec!["2 of your bots are guarding their positions."]
    );
    assert!(s.entity.npcs[&a].bot.as_deref().unwrap().orders.guard);
    assert_eq!(s.entity.npcs[&a].guard_point, [1.0, 2.0, 3.0, 4.0]);
    assert_eq!(
        run(&mut s, id, "^guard clear spawned").await.1,
        vec!["2 of your bots are no longer guarding their positions."]
    );
    assert!(!s.entity.npcs[&a].bot.as_deref().unwrap().orders.guard);

    assert_eq!(
        run(&mut s, id, "^hold spawned").await.1,
        vec!["2 of your bots are holding their attacks."]
    );
    assert!(s.entity.npcs[&b].bot.as_deref().unwrap().orders.hold);
    target(&mut s, id, b);
    assert_eq!(run(&mut s, id, "^hold clear").await.1, Vec::<String>::new());
    assert!(!s.entity.npcs[&b].bot.as_deref().unwrap().orders.hold);
    let f = formatted(&mut s, id);
    assert_eq!(
        f,
        vec![(
            1032,
            337,
            vec![
                "Beta".to_string(),
                "No longer holding my attacks.".to_string()
            ]
        )]
    );
    // without an actionable and without a target: "target" is not an error here, the target is
    assert_eq!(
        run(&mut s, id, "^hold clear target").await.1,
        Vec::<String>::new()
    );
}

/// bot_follow.cpp:20: the target must be a client, bot or merc in the group or raid of the owner (the owner
/// itself is); `current` reports who each bot follows.
#[tokio::test]
async fn follow_needs_a_target_in_the_group_and_current_reports() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    let (_, m) = run(&mut s, id, "^follow spawned").await;
    assert_eq!(
        m,
        vec![
            "You must <target> a friendly player, bot or merc within your group or raid to use this command"
        ]
    );
    assert_eq!(
        run(&mut s, id, "^follow current spawned").await.1,
        vec!["Alpha says, 'I am currently following no one.'"]
    );
    s.entity.npcs.get_mut(&a).unwrap().follow_id = id;
    assert_eq!(
        run(&mut s, id, "^follow current spawned").await.1,
        vec!["Alpha says, 'I am currently following Owner.'"]
    );
    // a bot that is in no group is in no group with its owner: it is skipped and keeps its follow id (B7)
    target(&mut s, id, id);
    assert_eq!(
        run(&mut s, id, "^follow spawned").await.1,
        Vec::<String>::new()
    );
    assert_eq!(s.entity.npcs[&a].follow_id, id);
}

/// bot_attack.cpp:20: no attackable target is "You must <target> an enemy"; a bot that is not in the owner's
/// group is not capable (`Bot::ValidStateCheck` needs `IsInGroupOrRaid`).
#[tokio::test]
async fn attack_needs_an_enemy_and_a_bot_in_the_group() {
    let (mut s, id) = server();
    let _a = spawned(&mut s, id, 1, "Alpha", 1);
    assert_eq!(
        run(&mut s, id, "^attack").await.1,
        vec!["You must <target> an enemy to use this command"]
    );
}

/// bot_inventory.cpp:94 and :190 on an empty inventory (B4 fills it).
#[tokio::test]
async fn inventory_commands_answer_for_an_empty_inventory() {
    let (mut s, id) = server();
    // `inv` is an alias of `bot_command_settings`, not a name of the table
    assert_eq!(run(&mut s, id, "^inv").await, (-2, vec![]));
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    target(&mut s, id, a);
    let (_, m) = run(&mut s, id, "^inventorylist").await;
    assert_eq!(m.len(), 23);
    assert_eq!(m[0], "Slot 0 (Charm) | Empty");
    assert_eq!(m[22], "Slot 22 (Ammo) | Empty");
    // Bot::OwnerMessage: "<bot> tells you, '..'" (slot 7 is the arms: "are")
    let (_, m) = run(&mut s, id, "^inventoryremove 7").await;
    assert_eq!(
        m,
        vec!["Alpha tells you, 'My Arms (Slot 7) are already unequipped.'"]
    );
    let (_, m) = run(&mut s, id, "^inventoryremove 13").await;
    assert_eq!(
        m,
        vec!["Alpha tells you, 'My Primary (Slot 13) is already unequipped.'"]
    );
    let (_, m) = run(&mut s, id, "^inventoryremove 99").await;
    assert_eq!(m, vec!["Valid slots are 0 to 22."]);
    let (_, m) = run(&mut s, id, "^inventoryremove x").await;
    assert_eq!(m, vec!["Slot ID must be a number."]);
}

/// bot_bot.cpp:1063 `bot_command_stance` without a database: a number that is no stance, and text that is not
/// `current`, answer with the saylink of `^stance help`; `current` reports each bot.
#[tokio::test]
async fn stance_checks_its_argument_and_reports_current() {
    let (mut s, id) = server();
    let _a = spawned(&mut s, id, 1, "Alpha", 1);
    let (_, m) = run(&mut s, id, "^botstance current spawned").await;
    assert_eq!(
        m,
        vec!["Alpha says, 'My current stance is Aggressive (5).'"]
    );
    let (_, m) = run(&mut s, id, "^botstance 4").await;
    assert!(
        m[0].starts_with("You must choose a valid stance ID, use "),
        "{m:?}"
    );
    assert!(m[0].ends_with(" for information regarding this command."));
    let (_, m) = run(&mut s, id, "^botstance bogus").await;
    assert!(m[0].starts_with("Incorrect argument, use "), "{m:?}");
    // the help is a popup (Client::SendBotCommandHelpWindow inside DialogueWindow::Table)
    run(&mut s, id, "^botstance help").await;
    let c = s.entity.clients.get_mut(&id).unwrap();
    assert!(c.outbox.iter().any(|(op, _)| *op == OP_OnLevelMessage));
}

/// Hits the world of the PEQ database: create, spawn, list, stance, camp and delete a bot through `^` chat,
/// the rows the C++ writes (bot_database.cpp:466 `SaveNewBot`, bot_stances) and the messages it sends.
#[tokio::test]
async fn a_bot_is_created_spawned_listed_camped_and_deleted() {
    let tables: &[(&str, &str)] = &[
        ("character_data", ""),
        ("name_filter", ""),
        ("saylink", ""),
        ("data_buckets", ""),
        ("quest_globals", ""),
        // AI_AddBotSpells reads the bot's spell list (npc_spells 3001 is the warrior's) at ^spawn
        ("npc_spells", "id >= 3000 AND id < 3100"),
    ];
    itest::with_scratch(tables, |db| async move {
        let prefix = db.t("");
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
        for q in eq_db_repos::bot_scratch::statements(&prefix) {
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
        }
        // no combination yet: the first create is refused for it
        db.raw(&format!("DELETE FROM `{prefix}bot_create_combinations`")).await;
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        s.rules.set("Bots:Enabled", "true");
        let id = client(&mut s, "Owner", 9_100_001, 0);

        // ^create: the checks come first, in the order of helper_bot_create
        let (r, m) = run(&mut s, id, "^create").await;
        assert_eq!((r, m), (0, vec!["You must name your bot!".to_string()]));
        assert_eq!(run(&mut s, id, "^create Alpha").await.1, vec!["Invalid class!"]);
        assert_eq!(run(&mut s, id, "^create Alpha 1").await.1, vec!["Invalid race!"]);
        assert_eq!(run(&mut s, id, "^create Alpha 1 1").await.1, vec!["Invalid gender!"]);
        let (_, m) = run(&mut s, id, "^create ab 1 1 m").await;
        assert!(m[0].starts_with("'Ab' is an invalid name."), "{m:?}");
        let (_, m) = run(&mut s, id, "^create Alpha 1 1 m").await;
        assert_eq!(m.len(), 1);
        assert!(
            m[0].starts_with("Human Warrior is an invalid race-class combination, would you like to ")
                && m[0].ends_with(" proper combinations for Human?"),
            "{m:?}"
        );
        db.raw(&format!(
            "INSERT INTO `{prefix}bot_create_combinations` (`race`, `classes`) VALUES (1, 65535) \
             ON DUPLICATE KEY UPDATE `classes` = 65535"
        ))
        .await;
        assert_eq!(
            run(&mut s, id, "^create Alpha 1 1 9").await.1,
            vec!["Gender: Male (0) or Female (1)"]
        );
        // bot_command.cpp:561-572: EVENT_BOT_CREATE comes after the "Bot Created" line, "name id race class gender"
        let dir = std::env::temp_dir().join(format!("zz_botcreate_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("testzone")).unwrap();
        std::fs::write(
            dir.join("testzone").join("player_v0.lua"),
            "function event_bot_create(e)
  e.self:Message(15, string.format('made %s %d %d %d %d', e.bot_name, e.bot_id, e.bot_race, e.bot_class, e.bot_gender))
end",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "testzone",
            0,
            vec![],
            std::collections::HashMap::new(),
            (1, 0, "Test".into()),
            None,
        ));
        assert_eq!(
            run(&mut s, id, "^create Alpha 1 1 male").await.1,
            vec![
                "Bot Created | Name: Alpha ID: 1 Race: Human Class: Warrior",
                "made Alpha 1 1 1 0"
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
        let rows = db
            .raw(&format!(
                "SELECT `name`, `owner_id`, `class`, `race`, `gender`, `level`, `size` FROM `{prefix}bot_data`"
            ))
            .await;
        let cell = |r: usize, c: usize| {
            String::from_utf8_lossy(rows[r][c].as_deref().unwrap()).into_owned()
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (0..7).map(|c| cell(0, c)).collect::<Vec<_>>(),
            ["Alpha", "9100001", "1", "1", "0", "10", "6"]
        );
        // the same name is a used name now (Database::IsNameUsed looks at bot_data with the rule on)
        let (_, m) = run(&mut s, id, "^create Alpha 1 1 male").await;
        assert!(m[0].starts_with("The name 'Alpha' is already being used or prohibited."), "{m:?}");
        // a warrior is aggressive
        let st = db
            .raw(&format!("SELECT `stance_id` FROM `{prefix}bot_stances` WHERE `bot_id` = 1"))
            .await;
        assert_eq!(st[0][0].as_deref(), Some(&b"5"[..]));

        // ^list
        let (_, m) = run(&mut s, id, "^list").await;
        assert!(m[0].contains("Bot 1 | ") && m[0].contains("Alpha") && m[0].ends_with(" is a Level 10 Male Human Warrior owned by You."), "{m:?}");
        assert_eq!(m[1], "1 Of 1 bot shown, 1 is owned by you.");
        assert_eq!(
            m[2],
            "Note: You can spawn any owned bots by clicking their name if they are not already spawned."
        );
        assert_eq!(m[3], "Your bot creation limits are as follows:");
        assert_eq!(m[4], "Overall | 150 Bots");
        assert_eq!(m.len(), 5);

        // ^spawn
        assert_eq!(
            run(&mut s, id, "^spawn nobody").await.1,
            vec!["You don't own a bot named 'nobody'."]
        );
        let (_, m) = run(&mut s, id, "^spawn Alpha").await;
        assert_eq!(m, vec!["Alpha saved.", "Alpha tells you, 'A solid weapon is my ally!'"]);
        assert_eq!(
            run(&mut s, id, "^spawn Alpha").await.1,
            vec!["'Alpha' is already spawned."]
        );
        let bot = s.spawned_bots_of(id)[0];
        assert_eq!(&s.entity.npcs[&bot].position[..3], &[10.0, 20.0, 30.0]);

        // ^stance
        target(&mut s, id, bot);
        assert_eq!(
            run(&mut s, id, "^stance 7").await.1,
            vec!["Alpha says, 'I am now set to the stance [Burn].'"]
        );
        let st = db
            .raw(&format!("SELECT `stance_id` FROM `{prefix}bot_stances` WHERE `bot_id` = 1"))
            .await;
        assert_eq!(st[0][0].as_deref(), Some(&b"7"[..]));

        // ^camp, then the bot is gone from the zone and spawns again
        assert_eq!(
            run(&mut s, id, "^camp spawned").await.1,
            vec!["1 of your bots have been camped."]
        );
        s.entity.npcs.retain(|_, n| !n.p_depop);
        assert!(s.spawned_bots_of(id).is_empty());
        run(&mut s, id, "^spawn Alpha").await;
        let bot = s.spawned_bots_of(id)[0];
        assert_eq!(s.entity.npcs[&bot].bot.as_deref().unwrap().stance, 7);

        // ^delete needs a target and the word confirm
        target(&mut s, id, bot);
        assert_eq!(
            run(&mut s, id, "^delete").await.1,
            vec!["You must type ^delete confirm to confirm the deletion of Alpha."]
        );
        assert_eq!(
            run(&mut s, id, "^delete confirm").await.1,
            vec!["Successfully deleted bot 'Alpha' (id: 1)"]
        );
        let left = db.raw(&format!("SELECT 1 FROM `{prefix}bot_data`")).await;
        assert!(left.is_empty());
        // Bots:BotSoftDeletes (on) keeps the rows of the bot's stance, items and settings (bot.cpp:1462)
        let left = db.raw(&format!("SELECT 1 FROM `{prefix}bot_stances`")).await;
        assert_eq!(left.len(), 1);
        assert_eq!(run(&mut s, id, "^list").await.1, vec!["You have no bots."]);

        // bot_database.cpp `DeleteItems` calls `DeleteOne(bot_id)`, which deletes the inventory row whose index
        // is the bot's id (another bot's item); here the rows go by bot_id, and only with soft deletes off
        db.raw(&format!(
            "INSERT INTO `{prefix}bot_inventories` (`inventories_index`, `bot_id`, `slot_id`, `item_id`) VALUES (1, 77, 0, 1001), (2, 1, 0, 1002)"
        ))
        .await;
        assert!(super::db::delete_bot(&db, 1, "Alpha", false).await);
        let left = db.raw(&format!("SELECT `bot_id` FROM `{prefix}bot_inventories`")).await;
        assert_eq!(left.len(), 1);
        assert_eq!(left[0][0].as_deref(), Some(&b"77"[..]));

        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
    })
    .await;
}

/// client_bot.cpp:38 and bot.cpp:8783 `CheckCreateLimit`: `Bots:CreationLimit` caps the bots of a character
/// ("You cannot create anymore than 1 bot."), 0 is "You cannot create any bots."; a GM at
/// `Bots:MinStatusToBypassCreateLimit` gets `Bots:MinStatusBypassCreateLimit`.
#[tokio::test]
async fn the_creation_limit_stops_a_second_bot() {
    let tables: &[(&str, &str)] = &[
        ("character_data", ""),
        ("name_filter", ""),
        ("saylink", ""),
        ("data_buckets", ""),
    ];
    itest::with_scratch(tables, |db| async move {
        let prefix = db.t("");
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
        for q in eq_db_repos::bot_scratch::statements(&prefix) {
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
        }
        db.raw(&format!(
            "INSERT INTO `{prefix}bot_create_combinations` (`race`, `classes`) VALUES (1, 65535) \
             ON DUPLICATE KEY UPDATE `classes` = 65535"
        ))
        .await;
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        s.rules.set("Bots:Enabled", "true");
        s.rules.set("Bots:CreationLimit", "1");
        let id = client(&mut s, "Owner", 9_100_001, 0);
        assert!(run(&mut s, id, "^create Alpha 1 1 m").await.1[0].starts_with("Bot Created"));
        assert_eq!(
            run(&mut s, id, "^create Bravo 2 1 m").await.1,
            vec!["You cannot create anymore than 1 bot."]
        );
        s.rules.set("Bots:CreationLimit", "0");
        assert_eq!(
            run(&mut s, id, "^create Bravo 2 1 m").await.1,
            vec!["You cannot create any bots."]
        );
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
    })
    .await;
}

/// client.cpp:1245 and :1580: `^` chat with `Bots:Enabled` off is "Bots are disabled on this server." (red),
/// and is not said; with it on and no command of that name, "Bot command '..' not recognized.".
#[tokio::test]
async fn caret_chat_is_a_bot_command_or_an_error() {
    let (mut s, id) = server();
    s.rules.set("Bots:Enabled", "false");
    s.bot_chat_command(id, b"^help").await;
    assert_eq!(said(&mut s, id), vec!["Bots are disabled on this server."]);
    s.rules.set("Bots:Enabled", "true");
    s.bot_chat_command(id, b"^nosuch arg").await;
    assert_eq!(
        said(&mut s, id),
        vec!["Bot command '^nosuch arg' not recognized."]
    );
    s.rules.set("Chat:SuppressCommandErrors", "true");
    s.bot_chat_command(id, b"^nosuch arg").await;
    assert!(said(&mut s, id).is_empty());
}

/// bot_cast.cpp:183-295: with its `Bots:Allow*` rule off a commanded cast is refused.
#[tokio::test]
async fn commanded_casts_obey_their_rules() {
    use crate::bot::spells::types as t;
    const OFF: &str = "This commanded type is currently disabled.";
    for (rule, line) in [
        ("Bots:AllowCastAAs", "^cast aa 1".to_string()),
        (
            "Bots:AllowForcedCastsBySpellID",
            "^cast spellid 5".to_string(),
        ),
        ("Bots:AllowCommandedCharm", format!("^cast {}", t::CHARM)),
        ("Bots:AllowCommandedMez", format!("^cast {}", t::MEZ)),
        (
            "Bots:AllowCommandedResurrect",
            format!("^cast {}", t::RESURRECT),
        ),
        ("Bots:AllowCommandedLull", format!("^cast {}", t::LULL)),
        (
            "Bots:AllowCommandedSummonCorpse",
            format!("^cast {}", t::SUMMON_CORPSE),
        ),
    ] {
        let (mut s, id) = server();
        for on in [true, false] {
            s.rules.set(rule, if on { "true" } else { "false" });
            let heard = run(&mut s, id, &line).await.1;
            assert_eq!(
                heard.iter().any(|m| m == OFF),
                !on,
                "{rule} {on}: {heard:?}"
            );
        }
    }
}

/// bot_bot.cpp:1439 `bot_command_summon`: each bot forgets its hate and target and is teleported to the owner;
/// one bot is named, more are counted.
#[tokio::test]
async fn summon_brings_the_bots_to_the_owner() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    assert_eq!(
        run(&mut s, id, "^botsummon spawned").await.1,
        vec!["Summoned Alpha to you."]
    );
    let _b = spawned(&mut s, id, 2, "Beta", 2);
    assert_eq!(
        run(&mut s, id, "^botsummon spawned").await.1,
        vec!["Summoned 2 bots to you."]
    );
    assert!(
        !s.entity.npcs[&a].mv.commands.is_empty(),
        "the teleport is queued"
    );
    // the follow goal is the owner's place, so the AI's NavigateTo does not drop the queued teleport
    let nav = s.entity.npcs[&a].mv.nav;
    assert_eq!((nav[0], nav[1], nav[2]), (10.0, 20.0, 30.0));
}

/// bot_suspend.cpp:20 and bot_release.cpp:20: `_pauseAI` set and cleared, with the count line.
#[tokio::test]
async fn suspend_and_release_pause_the_ai() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    assert_eq!(
        run(&mut s, id, "^suspend spawned").await.1,
        vec!["1 of your bots is suspended."]
    );
    assert!(s.entity.npcs[&a].bot.as_deref().unwrap().orders.pause_ai);
    let _b = spawned(&mut s, id, 2, "Beta", 2);
    assert_eq!(
        run(&mut s, id, "^release spawned").await.1,
        vec!["2 of your bots are released."]
    );
    assert!(!s.entity.npcs[&a].bot.as_deref().unwrap().orders.pause_ai);
}

/// bot_bot.cpp:1479-1489, bot_release.cpp:38: a bot's pet is teleported with it (`^botsummon`), and `^release` makes a
/// controllable pet forget its fight; an enchanter's animation pet is not controllable without the AA.
#[tokio::test]
async fn a_bots_pet_goes_with_summon_and_release() {
    use crate::pets::{PetState, pet_type};
    let (mut s, id) = server();
    let b = spawned(&mut s, id, 1, "Alpha", 1);
    assert!(!s.bot_has_controllable_pet(b, 3), "no pet");
    let mut st = PetState::new(b, b"Alpha".to_vec(), pet_type::NORMAL, 5, 0);
    st.owner_npc = true;
    st.owner_bot = true;
    let mut pet = crate::npc::Npc::new(std::sync::Arc::new(Default::default()), 0, [0.0; 4], None);
    pet.pet = Some(st);
    pet.combat.hate.add(99, 1, 0);
    let pet = s.add_npc(pet);
    assert!(s.bot_has_controllable_pet(b, 3));
    assert_eq!(
        run(&mut s, id, "^botsummon spawned").await.1,
        vec!["Summoned Alpha to you."]
    );
    assert!(s.entity.npcs[&pet].combat.hate.target().is_none());
    assert!(!s.entity.npcs[&pet].mv.commands.is_empty());
    // the pet fights again; an enchanter's animation pet is not controllable (no AA), so it keeps its hate
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .combat
        .hate
        .add(99, 1, 0);
    s.entity.npcs.get_mut(&b).unwrap().class_ = 14;
    s.entity
        .npcs
        .get_mut(&pet)
        .unwrap()
        .pet
        .as_mut()
        .unwrap()
        .pet_type = pet_type::ANIMATION;
    assert!(!s.bot_has_controllable_pet(b, 1));
    run(&mut s, id, "^release spawned").await;
    assert!(s.entity.npcs[&pet].combat.hate.target().is_some());
    s.entity.npcs.get_mut(&b).unwrap().class_ = 1;
    run(&mut s, id, "^release spawned").await;
    assert!(s.entity.npcs[&pet].combat.hate.target().is_none());
}

/// bot_taunt.cpp:20: a bad first word answers with the saylink of the help; a bot whose class has no taunt
/// skill (here: no skill caps loaded) is "None of your bots are capable of taunting.".
#[tokio::test]
async fn taunt_checks_its_argument_and_the_skill() {
    let (mut s, id) = server();
    let _a = spawned(&mut s, id, 1, "Alpha", 1);
    let (_, m) = run(&mut s, id, "^taunt maybe").await;
    assert!(m[0].starts_with("Incorrect argument, use "), "{m:?}");
    assert_eq!(
        run(&mut s, id, "^taunt on spawned").await.1,
        vec!["None of your bots are capable of taunting."]
    );
    assert_eq!(
        run(&mut s, id, "^taunt on pet spawned").await.1,
        vec!["None of your bots' pets are capable of taunting."]
    );
}

/// bot_taunt.cpp:172: a bot's pet taunts when told to, and says so to scripts (one flag in C++).
#[tokio::test]
async fn taunt_reaches_the_pet_of_a_bot() {
    use crate::pets::{PetState, pet_type};
    let (mut s, id) = server();
    let b = spawned(&mut s, id, 1, "Alpha", 1);
    let mut pet = crate::npc::Npc::new(std::sync::Arc::new(Default::default()), 0, [0.0; 4], None);
    pet.pet = Some(PetState::new(b, b"Alpha".to_vec(), pet_type::NORMAL, 5, 0));
    let taunt = crate::bot::commands::actions::SKILL_TAUNT as u8;
    let mut data = (*s.combat_data).clone();
    data.caps.insert((pet.class_, pet.level, taunt), 100);
    s.combat_data = data.into();
    let pet = s.add_npc(pet);
    for (word, on) in [("on", true), ("off", false)] {
        run(&mut s, id, &format!("^taunt {word} pet spawned")).await;
        let n = &s.entity.npcs[&pet];
        assert_eq!(
            (n.is_taunting(), n.pet.as_ref().unwrap().taunting),
            (on, on)
        );
    }
}

/// bot_pull.cpp:20: without an attackable NPC target "Your current target is not attackable!" (a client, bot or
/// no target is none).
#[tokio::test]
async fn pull_needs_an_attackable_target() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    assert_eq!(
        run(&mut s, id, "^pull").await.1,
        vec!["Your current target is not attackable!"]
    );
    target(&mut s, id, a);
    assert_eq!(
        run(&mut s, id, "^pull spawned").await.1,
        vec!["Your current target is not attackable!"]
    );
}

/// bot_pet.cpp:63 `bot_command_pet_remove`: only Druid, Necromancer and Enchanter bots (the ones that charm) are
/// taken; a bot toggles between "Available for Charming" and "Using a summoned pet".
#[tokio::test]
async fn petremove_toggles_the_charmer_flag_of_charming_classes() {
    let (mut s, id) = server();
    let w = spawned(&mut s, id, 1, "Warbot", 1);
    // `spawned` is no type of this command's mask
    assert_eq!(
        run(&mut s, id, "^petremove spawned").await.1,
        vec!["You have no spawned bots meeting this criteria - type: 'spawned', name: ''"]
    );
    target(&mut s, id, w);
    assert_eq!(
        run(&mut s, id, "^petremove").await.1,
        vec!["You have no spawned bots capable of charming"]
    );
    let e = spawned(&mut s, id, 2, "Encbot", 14);
    target(&mut s, id, e);
    run(&mut s, id, "^petremove").await;
    assert!(s.entity.npcs[&e].bot.as_deref().unwrap().orders.charmer);
    assert_eq!(formatted(&mut s, id)[0].2[1], "Available for Charming");
    run(&mut s, id, "^petremove").await;
    assert!(!s.entity.npcs[&e].bot.as_deref().unwrap().orders.charmer);
    assert_eq!(formatted(&mut s, id)[0].2[1], "Using a summoned pet");
}

/// bot_pet.cpp:104 `bot_command_pet_set_type`, :63 `bot_command_pet_get_lost`: an unknown type names the help;
/// epic is refused with `Bots:AllowMagicianEpicPet` off; no pets are released (B7).
#[tokio::test]
async fn petsettype_checks_the_type_and_petgetlost_counts() {
    let (mut s, id) = server();
    let _m = spawned(&mut s, id, 1, "Magebot", 13);
    let (_, m) = run(&mut s, id, "^petsettype lava spawned").await;
    assert!(
        m[0].starts_with("You must specify a pet [type: auto | water"),
        "{m:?}"
    );
    assert_eq!(
        run(&mut s, id, "^petsettype epic spawned").await.1,
        vec!["Epic pets are currently disabled for bots."]
    );
    assert_eq!(
        run(&mut s, id, "^petgetlost spawned").await.1,
        vec!["0 of your bots released their summoned pets"]
    );
}

/// bot_depart.cpp:20: no destination names the help (and lists); with no bot able to port, "No bots are capable of
/// that on <target>" (the owner when nothing is targeted).
#[tokio::test]
async fn depart_without_port_spells_says_no_bot_is_capable() {
    let (mut s, id) = server();
    let _a = spawned(&mut s, id, 1, "Alpha", 2);
    let (_, m) = run(&mut s, id, "^depart nexus spawned").await;
    assert_eq!(
        m,
        vec![
            "No bots are capable of that on Owner. Be sure they are in the same group, raid or raid group if necessary."
        ]
    );
    let (_, m) = run(&mut s, id, "^depart").await;
    assert!(
        m[0].starts_with("Use ") && m[0].ends_with(" for information regarding this command."),
        "{m:?}"
    );
    assert!(m[1].starts_with("No bots are capable of that on Owner."));
}

/// The (title, text) of the popup windows the client got.
fn popups(s: &mut Server, id: u16) -> Vec<(String, String)> {
    let c = s.entity.clients.get_mut(&id).unwrap();
    let (mine, rest): (Vec<_>, Vec<_>) = c
        .outbox
        .drain(..)
        .partition(|(op, _)| *op == OP_OnLevelMessage);
    c.outbox.extend(rest);
    let text = |b: &[u8]| {
        String::from_utf8_lossy(b.split(|&c| c == 0).next().unwrap_or_default()).into_owned()
    };
    mine.into_iter()
        .map(|(_, d)| (text(&d[..128]), text(&d[128..128 + 4096])))
        .collect()
}

/// bot_class_race_list.cpp:20 and bot_actionable.cpp:20: the popups, the class and race lists four to a line.
#[tokio::test]
async fn class_race_list_and_actionable_open_popups() {
    let (mut s, id) = server();
    run(&mut s, id, "^classracelist").await;
    let p = popups(&mut s, id);
    assert_eq!(p[0].0, "Bot Creation Options");
    assert!(
        p[0].1
            .starts_with("<c \"#EDDA74\">Classes<br><c \"#357EC7\"><c \"#D4A017\">-----"),
        "{}",
        p[0].1
    );
    assert!(
        p[0].1
            .contains(" WAR (1), CLR (2), PAL (3), RNG (4), <br>SHD (5)"),
        "{}",
        p[0].1
    );
    assert!(
        p[0].1
            .contains("IKS (128), VAH (130), FRG (330), DRK (522)")
    );
    run(&mut s, id, "^actionable").await;
    let p = popups(&mut s, id);
    assert_eq!(p[0].0, "^actionable");
    assert!(p[0].1.contains("[spawned] - selects all spawned bots."));
}

/// bot_view_combos.cpp:20: a non-number is "Invalid Race!", a race bots cannot be is refused with its name and id.
#[tokio::test]
async fn viewcombos_checks_the_race() {
    let (mut s, id) = server();
    assert_eq!(
        run(&mut s, id, "^viewcombos").await.1,
        vec!["Invalid Race!"]
    );
    assert_eq!(
        run(&mut s, id, "^viewcombos 15").await.1,
        vec!["Brownie (15) is not a race bots can use."]
    );
    let (_, m) = run(&mut s, id, "^viewcombos help").await;
    assert_eq!(m, vec!["Usage: ^viewcombos [Race]"]);
    assert_eq!(popups(&mut s, id)[0].0, "Bot Races");
}

/// bot_click_item.cpp:20: the rule, the slot argument and the closing message.
#[tokio::test]
async fn clickitem_checks_rule_and_slot() {
    let (mut s, id) = server();
    let _a = spawned(&mut s, id, 1, "Alpha", 1);
    assert_eq!(
        run(&mut s, id, "^clickitem x").await.1,
        vec!["You must specify a slot ID. Use ^clickitem help for more information."]
    );
    assert_eq!(
        run(&mut s, id, "^clickitem 23 spawned").await.1,
        vec![
            "You must specify a valid inventory slot from 0 to 22. Use ^clickitem help for more information"
        ]
    );
    // the bot is in no group of the owner: not capable (B7)
    assert_eq!(
        run(&mut s, id, "^clickitem 5 spawned").await.1,
        vec!["None of your bots are capable of doing that currently."]
    );
    s.rules.set("Bots:BotsCanClickItems", "false");
    assert_eq!(
        run(&mut s, id, "^clickitem 5").await.1,
        vec!["The ability for bots to click equipped items is currently disabled."]
    );
}

/// bot_item_use.cpp:20: no cursor item, a bad subtype; with a Primary-slot item a warrior bot (level 10) says it
/// can use it for its empty slot, a cleric bot (class bits) does not when the item is warrior-only.
#[tokio::test]
async fn itemuse_lists_the_bots_that_can_use_the_cursor_item() {
    let (mut s, id) = server();
    let _w = spawned(&mut s, id, 1, "Warbot", 1);
    let _c = spawned(&mut s, id, 2, "Clerbot", 2);
    assert_eq!(
        run(&mut s, id, "^itemuse bogus").await.1,
        vec!["Please choose the correct subtype. For help use ^itemuse help."]
    );
    assert_eq!(
        run(&mut s, id, "^itemuse").await.1,
        vec!["No item found on cursor! For help use ^itemuse help."]
    );
    let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    d.ID = 1001;
    d.ItemClass = 0;
    d.Slots = 1 << 13;
    d.Races = 0xFFFF;
    d.Classes = 1; // warriors
    let inst = crate::item_instance::ItemInstance::new(
        std::sync::Arc::new(d),
        1,
        &mut crate::item_instance::Serials::default(),
    );
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .items
        .inv
        .push_cursor(inst);
    let (_, m) = run(&mut s, id, "^itemuse").await;
    assert_eq!(m.len(), 1, "{m:?}");
    assert!(m[0].contains("Warbot") && !m[0].contains("Clerbot"));
    assert!(
        m[0].contains("says, 'I can use that for my Primary! Would you like to "),
        "{m:?}"
    );
}

/// bot_name.cpp:20-93: the argument checks of ^botsurname, ^bottitle and ^botsuffix, and the new text on the
/// bot (`_` is a space, `-remove` clears). The "saved" line needs the database (not here: SaveBot fails).
#[tokio::test]
async fn surname_title_and_suffix_validate_and_set() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    assert_eq!(
        run(&mut s, id, "^botsurname").await.1,
        vec![
            "You must specify a [surname] to use this command (use _ to define spaces or -remove to clear.)"
        ]
    );
    assert_eq!(
        run(&mut s, id, "^bottitle Sir").await.1,
        vec!["You must <target> a bot that you own to use this command"]
    );
    target(&mut s, id, a);
    assert_eq!(
        run(&mut s, id, &format!("^botsuffix {}", "x".repeat(32)))
            .await
            .1,
        vec!["Suffix must be 31 characters or less."]
    );
    run(&mut s, id, "^bottitle Lord_of_Tests").await;
    run(&mut s, id, "^botsurname Smith").await;
    let b = s.entity.npcs[&a].bot.as_deref().unwrap();
    assert_eq!(
        (b.title.as_str(), b.surname.as_str()),
        ("Lord of Tests", "Smith")
    );
    assert_eq!(s.entity.npcs[&a].lastname, b"Smith");
    run(&mut s, id, "^botsurname -remove").await;
    assert_eq!(s.entity.npcs[&a].bot.as_deref().unwrap().surname, "");
}

/// bot_bot.cpp:872 `bot_command_report`: "<Class> <name> reports: 100.0% health" and mana for a class that casts.
#[tokio::test]
async fn report_lists_health_and_mana() {
    let (mut s, id) = server();
    let w = spawned(&mut s, id, 1, "Warbot", 1);
    let c = spawned(&mut s, id, 2, "Clerbot", 2);
    for (b, hp, mana, maxmana) in [(w, 50, 0, 0), (c, 100, 25, 100)] {
        let n = s.entity.npcs.get_mut(&b).unwrap();
        n.current_hp = hp;
        n.max_hp = 100;
        n.mana = mana;
        n.max_mana = maxmana;
    }
    assert_eq!(
        run(&mut s, id, "^botreport spawned").await.1,
        vec![
            "Warrior Warbot reports: 50.0% health",
            "Cleric Clerbot reports: 100.0% health: 25.0% mana"
        ]
    );
}

/// bot_bot.cpp:1674 `bot_command_toggle_helm`: value 0 or 1, `current` reports, a passive bot refuses
/// (bot.cpp `BotPassiveCheck`).
#[tokio::test]
async fn togglehelm_sets_and_reports() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    assert_eq!(
        run(&mut s, id, "^bottogglehelm 2 spawned").await.1,
        vec!["You must enter either 0 for disabled or 1 for enabled."]
    );
    assert_eq!(
        run(&mut s, id, "^bottogglehelm 0 spawned").await.1,
        vec!["Alpha says, 'I will no longer show my helm.'"]
    );
    assert!(!s.entity.npcs[&a].bot.as_deref().unwrap().show_helm);
    assert_eq!(
        run(&mut s, id, "^bottogglehelm current spawned").await.1,
        vec!["Alpha says, 'I will not show my helm.'"]
    );
    s.entity
        .npcs
        .get_mut(&a)
        .unwrap()
        .bot
        .as_deref_mut()
        .unwrap()
        .stance = 1;
    assert_eq!(
        run(&mut s, id, "^bottogglehelm 1 spawned").await.1,
        vec![
            "Alpha says, 'I am currently set to stance Passive [#1]. I cannot do commands and my settings cannot be modified.'",
            "0 of your bots will now show their helm."
        ]
    );
}

/// bot_bot.cpp:1511 `bot_command_toggle_ranged`: the value check, `current`, and a bot without a bow and arrows
/// refusing.
#[tokio::test]
async fn toggleranged_checks_and_refuses_without_weapons() {
    let (mut s, id) = server();
    let _a = spawned(&mut s, id, 1, "Alpha", 1);
    assert_eq!(
        run(&mut s, id, "^bottoggleranged 2 spawned").await.1,
        vec!["You must enter either 0 for disabled or 1 for enabled."]
    );
    assert_eq!(
        run(&mut s, id, "^bottoggleranged current spawned").await.1,
        vec!["Alpha says, 'I am no longer currently ranged.'"]
    );
    assert_eq!(
        run(&mut s, id, "^bottoggleranged 1 spawned").await.1,
        vec![
            "Alpha does not have proper weapons or ammo to be at range.",
            "0 of your bots are now ranged."
        ]
    );
}

/// bot_bot.cpp:455 `bot_command_follow_distance`: the range check, the squared distance on the bot, `current`
/// (the square root) and `reset` to `Bots:DefaultFollowDistance` (20).
#[tokio::test]
async fn followdistance_sets_resets_and_reports() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    assert_eq!(
        run(&mut s, id, "^botfollowdistance set 301 spawned")
            .await
            .1,
        vec!["You must enter a value between 1 and 300."]
    );
    assert_eq!(
        run(&mut s, id, "^botfollowdistance set 25 spawned").await.1,
        vec!["Alpha says, 'Following you at a distance of 25.'"]
    );
    assert_eq!(s.entity.npcs[&a].follow_distance, 625);
    assert_eq!(
        run(&mut s, id, "^botfollowdistance current spawned")
            .await
            .1,
        vec!["Alpha says, 'I am currently following no one at a distance of 25.'"]
    );
    let _b = spawned(&mut s, id, 2, "Beta", 2);
    assert_eq!(
        run(&mut s, id, "^botfollowdistance reset spawned").await.1,
        vec!["2 of your bots are now following at a distance of 20."]
    );
    assert_eq!(s.entity.npcs[&a].follow_distance, 400);
}

/// bot_owner_option.cpp:20: enable, disable and toggle with the "is now" line, the spawn message pair, an unknown
/// option or argument, and `^spawn` obeying the option (bot_bot.cpp:1043 reads `booSpawnMessage*`).
#[tokio::test]
async fn owneroption_sets_the_options() {
    let (mut s, id) = server();
    assert_eq!(
        run(&mut s, id, "^owneroption deathmarquee").await.1,
        vec!["Bot 'death marquee' is now enabled."]
    );
    assert_eq!(
        run(&mut s, id, "^owneroption deathmarquee").await.1,
        vec!["Bot 'death marquee' is now disabled."]
    );
    assert_eq!(
        run(&mut s, id, "^owneroption buffcounter enable").await.1,
        vec!["Bot 'buff counter' is now enabled."]
    );
    assert_eq!(
        run(&mut s, id, "^owneroption spawnmessage loud").await.1,
        vec!["Owner option 'spawnmessage' argument 'loud' is not recognized."]
    );
    assert_eq!(
        run(&mut s, id, "^owneroption spawnmessage say").await.1,
        vec!["Bot 'spawn message' is now say."]
    );
    assert!(s.owner_option(42, 2).await && !s.owner_option(42, 3).await);
    assert_eq!(
        run(&mut s, id, "^owneroption bogus").await.1,
        vec!["Owner option 'bogus' is not recognized."]
    );
    s.rules.set("Bots:AllowOwnerOptionAutoDefend", "false");
    assert_eq!(
        run(&mut s, id, "^owneroption autodefend").await.1,
        vec!["Bot owner option 'autodefend' is not allowed on this server."]
    );
    run(&mut s, id, "^owneroption current").await;
    let p = popups(&mut s, id);
    assert_eq!(p[0].0, "Current Bot Owner Options Settings");
    assert!(
        p[0].1.contains("restricted") && p[0].1.contains(">say<"),
        "{}",
        p[0].1
    );
}

/// bot_bot.cpp:618 `bot_command_inspect_message`: the argument, `clear` in memory, and `set` copying the owner's
/// inspect text into bot_inspect_messages (one row per bot; upstream's insert is missing or invalid SQL, see
/// inspect.rs).
#[tokio::test]
async fn inspect_message_is_set_and_cleared() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    assert_eq!(
        run(&mut s, id, "^botinspectmessage maybe").await.1,
        vec!["This command requires a [set | clear] argument"]
    );
    s.entity
        .npcs
        .get_mut(&a)
        .unwrap()
        .bot
        .as_deref_mut()
        .unwrap()
        .orders
        .inspect_message = b"hi".to_vec();
    assert_eq!(
        run(&mut s, id, "^botinspectmessage clear spawned").await.1,
        vec!["Cleared 1 of your spawned bot inspect messages"]
    );
    assert!(
        s.entity.npcs[&a]
            .bot
            .as_deref()
            .unwrap()
            .orders
            .inspect_message
            .is_empty()
    );

    let tables: &[(&str, &str)] = &[("character_inspect_messages", "")];
    itest::with_scratch(tables, |db| async move {
        let prefix = db.t("");
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
        for q in eq_db_repos::bot_scratch::statements(&prefix) {
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
        }
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        s.bot_commands = BotCommands::built_in();
        s.bot_commands.loaded = true;
        let id = client(&mut s, "Owner", 9_100_001, 0);
        // `inspect_message_of` reads the table only until the client's message is loaded
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.inspect_message = b"Hello it's me".to_vec();
        c.inspect_loaded = true;
        let a = spawned(&mut s, id, 5, "Alpha", 1);
        let _ = a;
        assert_eq!(
            run(&mut s, id, "^botinspectmessage set spawned").await.1,
            vec!["Set 1 of your spawned bot inspect messages"]
        );
        let r = db.raw(&format!("SELECT `bot_id`, `inspect_message` FROM `{prefix}bot_inspect_messages`")).await;
        assert_eq!(r.len(), 1);
        assert_eq!(r[0][1].as_deref(), Some(&b"Hello it's me"[..]));
        db.raw(&format!("INSERT INTO `{prefix}bot_data` (`bot_id`, `owner_id`, `name`) VALUES (5, 9100001, 'Alpha'), (6, 9100001, 'Beta')")).await;
        assert_eq!(
            run(&mut s, id, "^botinspectmessage set all").await.1,
            vec!["Set all of your bot inspect messages"]
        );
        let r = db.raw(&format!("SELECT `bot_id` FROM `{prefix}bot_inspect_messages` ORDER BY `bot_id`")).await;
        assert_eq!(r.len(), 2);
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
    })
    .await;
}

/// bot_appearance.cpp:20-551: the failure messages (gender/race, race, value), the value stored on the bot, the
/// face and woad digits (a barbarian's face is woad*10 + face), and the save failing without a database.
#[tokio::test]
async fn appearance_commands_check_race_gender_and_value() {
    let (mut s, id) = server();
    let human = spawned(&mut s, id, 1, "Humbot", 1);
    target(&mut s, id, human);
    s.entity.npcs.get_mut(&human).unwrap().gender = 1;
    assert_eq!(
        run(&mut s, id, "^botbeardcolor 1").await.1,
        vec![
            "Failed to change 'beard color' for Humbot due to invalid bot gender and/or race for this command"
        ]
    );
    assert_eq!(
        run(&mut s, id, "^botheritage 1").await.1,
        vec!["Failed to change 'heritage' for Humbot due to invalid bot race for this command"]
    );
    assert_eq!(
        run(&mut s, id, "^bothaircolor 20").await.1,
        vec!["Failed to change 'hair color' for Humbot due to invalid value for this command"]
    );
    assert_eq!(
        run(&mut s, id, "^bothaircolor x").await.1,
        vec!["A numeric [value] is required to use this command"]
    );
    // a valid value is stored; the save needs the database
    assert_eq!(
        run(&mut s, id, "^bothaircolor 7").await.1,
        vec!["Failed to save appearance change for Humbot due to unknown cause..."]
    );
    assert_eq!(s.entity.npcs[&human].npc_type.haircolor, 7);
    assert_eq!(
        run(&mut s, id, "^boteyes 4").await.1,
        vec!["This feature will update the next time your bot is spawned"]
    );
    assert_eq!(s.entity.npcs[&human].npc_type.eyecolor2, 4);

    // barbarian: woad is the tens digit of the face
    let bar = spawned(&mut s, id, 2, "Barbot", 1);
    s.entity.npcs.get_mut(&bar).unwrap().race = 2;
    target(&mut s, id, bar);
    run(&mut s, id, "^botface 3").await;
    run(&mut s, id, "^botwoad 5").await;
    assert_eq!(s.entity.npcs[&bar].npc_type.luclinface, 53);
    run(&mut s, id, "^botface 1").await;
    assert_eq!(s.entity.npcs[&bar].npc_type.luclinface, 51);
}

/// bot_bot.cpp:1304 `bot_command_stop_melee_level`: a value (0 refused), `sync` (the bot's level), `reset` (the
/// class default: a warrior 255, a caster `Bots:CasterStopMeleeLevel`), `current`.
#[tokio::test]
async fn stopmeleelevel_sets_syncs_resets_and_reports() {
    let (mut s, id) = server();
    let w = spawned(&mut s, id, 1, "Warbot", 1);
    assert_eq!(
        run(&mut s, id, "^botstopmeleelevel 0 spawned").await.1,
        vec!["You must provide a value between 0-255."]
    );
    assert_eq!(
        run(&mut s, id, "^botstopmeleelevel 30 spawned").await.1,
        vec!["Warbot says, 'My stop melee level was set to 30.'"]
    );
    assert_eq!(
        run(&mut s, id, "^botstopmeleelevel current spawned")
            .await
            .1,
        vec!["Warbot says, 'My current stop melee level is 30.'"]
    );
    run(&mut s, id, "^botstopmeleelevel sync spawned").await;
    assert_eq!(
        s.entity.npcs[&w]
            .bot
            .as_deref()
            .unwrap()
            .base_settings
            .stop_melee_level,
        10
    );
    run(&mut s, id, "^botstopmeleelevel reset spawned").await;
    assert_eq!(
        s.entity.npcs[&w]
            .bot
            .as_deref()
            .unwrap()
            .base_settings
            .stop_melee_level,
        255
    );
    let _c = spawned(&mut s, id, 2, "Clerbot", 2);
    assert_eq!(
        run(&mut s, id, "^botstopmeleelevel 12 spawned").await.1,
        vec!["2 of your bots set their stop melee level to 12.'"]
    );
}

/// bot_command.cpp:780 `SendSpellTypeWindow`: a range is required; the popup lists id or short name rows.
#[tokio::test]
async fn spelltype_windows_list_ids_and_short_names() {
    let (mut s, id) = server();
    assert_eq!(
        run(&mut s, id, "^spelltypeids").await.1,
        vec!["You must choose a valid range option"]
    );
    run(&mut s, id, "^spelltypeids 0-19").await;
    let p = popups(&mut s, id);
    assert_eq!(p[0].0, "Spell Types");
    assert!(p[0].1.starts_with("<table><tr><td>"), "{}", p[0].1);
    assert!(
        p[0].1.contains(">Nuke<") && p[0].1.contains(">1<"),
        "{}",
        p[0].1
    );
    run(&mut s, id, "^spelltypenames commanded").await;
    let p = popups(&mut s, id);
    assert!(
        p[0].1.contains("Short Name") && p[0].1.contains(">Lull<"),
        "{}",
        p[0].1
    );
    run(&mut s, id, "^spelltypeids client").await;
    let all = popups(&mut s, id).remove(0).1;
    assert!(!all.contains("Nuke"), "a nuke is no client spell type");
}

/// bot_bot.cpp:1888 `bot_command_update`: bots at another level than the owner (10) take it; those at the owner's
/// level are skipped; none spawned is its own line.
#[tokio::test]
async fn botupdate_brings_bots_to_the_owners_level() {
    let (mut s, id) = server();
    assert_eq!(
        run(&mut s, id, "^botupdate").await.1,
        vec!["You currently have no spawned bots"]
    );
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    let b = spawned(&mut s, id, 2, "Beta", 2);
    s.entity.npcs.get_mut(&a).unwrap().level = 4;
    assert_eq!(
        run(&mut s, id, "^botupdate").await.1,
        vec!["Updated 1 of your 2 spawned bots"]
    );
    assert_eq!((s.entity.npcs[&a].level, s.entity.npcs[&b].level), (10, 10));
}

/// bot_heal_rotation.cpp without a database: a cleric creates a rotation, adds its owner as a target, changes its
/// settings, lists it and starts and stops it; a warrior cannot create one.
#[tokio::test]
async fn heal_rotation_commands_create_configure_and_start() {
    let (mut s, id) = server();
    let _w = spawned(&mut s, id, 1, "Warbot", 1);
    let c = spawned(&mut s, id, 2, "Hotty", 2);
    let (_, m) = run(&mut s, id, "^healrotationcreate Warbot").await;
    assert_eq!(
        m,
        vec!["Failed to add Warbot as a current member to a new Heal Rotation"]
    );
    let (_, m) = run(&mut s, id, "^healrotationcreate Hotty 10 on on off").await;
    assert_eq!(
        m,
        vec!["Successfully added Hotty as a current member to a new Heal Rotation"]
    );
    let (_, m) = run(&mut s, id, "^healrotationcreate Hotty").await;
    assert_eq!(
        m,
        vec!["Hotty is already a current member of a Heal Rotation"]
    );
    let (_, m) = run(&mut s, id, "^healrotationaddtarget Owner Hotty").await;
    assert_eq!(
        m,
        vec!["Successfully added heal target Owner to Hotty's Heal Rotation"]
    );
    let (_, m) = run(&mut s, id, "^healrotationfastheals Hotty").await;
    assert_eq!(
        m,
        vec!["Fast heals are currently 'on' for Hotty's Heal Rotation"]
    );
    let (_, m) = run(&mut s, id, "^healrotationfastheals Hotty off").await;
    assert_eq!(
        m,
        vec!["Fast heals are now 'off' for Hotty's Heal Rotation"]
    );
    let (_, m) = run(&mut s, id, "^healrotationchangeinterval Hotty 99").await;
    assert_eq!(
        m,
        vec!["Casting interval is now '5' seconds for Hotty's Heal Rotation"]
    );
    let (_, m) = run(&mut s, id, "^healrotationadjustsafe 1 + Hotty").await;
    assert_eq!(
        m,
        vec!["Class Armor Type 1 safe value 100.0% set for Hotty's Heal Rotation"]
    );
    let (_, m) = run(&mut s, id, "^healrotationadjustcritical 1 99 Hotty").await;
    assert_eq!(
        m,
        vec!["Class Armor Type 1 critical value 99.0% set for Hotty's Heal Rotation"]
    );
    // adding a target runs valid_state, whose cycle_refresh makes the rotation active (kept)
    let (_, m) = run(&mut s, id, "^healrotationstart Hotty").await;
    assert_eq!(m, vec!["Hotty's Heal Rotation is already active"]);
    let (_, m) = run(&mut s, id, "^healrotationlist Hotty").await;
    assert_eq!(m[0], "Heal Rotation Settings:");
    assert_eq!(m[1], "Current state: active");
    assert!(
        m.contains(&"(1) Hotty".to_string()) && m.contains(&"(1) Owner".to_string()),
        "{m:?}"
    );
    let (_, m) = run(&mut s, id, "^healrotationstop Hotty").await;
    assert_eq!(m, vec!["Hotty's Heal Rotation is now inactive"]);
    let (_, m) = run(&mut s, id, "^healrotationstart Hotty").await;
    assert_eq!(m, vec!["Hotty's Heal Rotation is now active"]);
    let (_, m) = run(&mut s, id, "^healrotationremovemember Hotty").await;
    assert_eq!(m, vec!["Hotty has been removed from their Heal Rotation"]);
    assert!(s.heal_rotations.member_of(c).is_none());
}

/// Hits the database: bot_database.cpp:2006 `SaveHealRotation`, 1898 `LoadHealRotation` and 2095
/// `DeleteHealRotation` through `^healrotationsave`, `^healrotationcreate` (which loads a saved rotation) and
/// `^healrotationdelete`.
#[tokio::test]
async fn a_heal_rotation_is_saved_loaded_and_deleted() {
    itest::with_scratch(&[], |db| async move {
        let prefix = db.t("");
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
        for q in eq_db_repos::bot_scratch::statements(&prefix) {
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
        }
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        s.rules.set("Bots:Enabled", "true");
        s.bot_commands = BotCommands::built_in();
        s.bot_commands.loaded = true;
        let id = client(&mut s, "Owner", 9_100_001, 0);
        let _cleric = spawned(&mut s, id, 2, "Hotty", 2);
        run(&mut s, id, "^healrotationcreate Hotty 7 on off on").await;
        run(&mut s, id, "^healrotationaddtarget Owner Hotty").await;
        run(&mut s, id, "^healrotationadjustsafe 2 85 Hotty").await;
        let (_, m) = run(&mut s, id, "^healrotationsave Hotty").await;
        assert_eq!(m, vec!["Succeeded in saving Hotty's heal rotation"]);
        let rows = db
            .raw(&format!(
                "SELECT `bot_id`, `interval`, `fast_heals`, `adaptive_targeting`, `casting_override`, `safe_hp_leather` FROM `{prefix}bot_heal_rotations`"
            ))
            .await;
        assert_eq!(rows.len(), 1);
        let cell = |r: usize, c: usize| String::from_utf8_lossy(rows[r][c].as_deref().unwrap_or_default()).into_owned();
        assert_eq!(
            (cell(0, 0), cell(0, 1), cell(0, 2), cell(0, 3), cell(0, 4)),
            ("2".into(), "7".into(), "1".into(), "0".into(), "1".into())
        );
        assert_eq!(cell(0, 5), "85");
        let members = db.raw(&format!("SELECT `bot_id` FROM `{prefix}bot_heal_rotation_members`")).await;
        let targets = db.raw(&format!("SELECT `target_name` FROM `{prefix}bot_heal_rotation_targets`")).await;
        assert_eq!((members.len(), targets.len()), (1, 1));
        // a second save replaces the rows
        run(&mut s, id, "^healrotationsave Hotty").await;
        let again = db.raw(&format!("SELECT 1 FROM `{prefix}bot_heal_rotations`")).await;
        assert_eq!(again.len(), 1);
        // the rotation goes, and a new one with the same creator loads what was saved
        run(&mut s, id, "^healrotationremovemember Hotty").await;
        let (_, m) = run(&mut s, id, "^healrotationcreate Hotty").await;
        assert_eq!(m, vec!["Successfully loaded Hotty's Heal Rotation"]);
        let (_, m) = run(&mut s, id, "^healrotationlist Hotty").await;
        assert!(m.contains(&"Casting interval: 7 seconds".to_string()), "{m:?}");
        // upstream's FindOne reads the first six columns only (the float limits stay 0): the safe limits then fail
        // their set (below the critical ones), the critical ones become 0
        assert!(m.contains(&"Leather hp limits - critical: 0.0%, safe: 90.0%".to_string()), "{m:?}");
        assert!(m.contains(&"(1) Owner".to_string()), "{m:?}");
        // ^healrotationdelete takes the rows
        let (_, m) = run(&mut s, id, "^healrotationdelete Hotty").await;
        assert_eq!(m, vec!["Succeeded in deleting Hotty's heal rotation"]);
        for t in ["bot_heal_rotations", "bot_heal_rotation_members", "bot_heal_rotation_targets"] {
            assert!(db.raw(&format!("SELECT 1 FROM `{prefix}{t}`")).await.is_empty(), "{t}");
        }
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
    })
    .await;
}

/// bot_cast.cpp:20-644: the argument checks and refusals, in the C++ order, and the closing line when no bot casts.
#[tokio::test]
async fn cast_checks_its_arguments_and_reports_when_no_bot_can() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 2);
    let (_, m) = run(&mut s, id, "^cast bogus").await;
    assert!(m[0].starts_with("Incorrect argument, use "), "{m:?}");
    let (_, m) = run(&mut s, id, "^cast 999").await;
    assert!(
        m[0].starts_with("You must choose a valid spell type. Use "),
        "{m:?}"
    );
    assert_eq!(
        run(&mut s, id, "^cast spellid 0").await.1,
        vec!["You must enter a valid spell ID."]
    );
    assert_eq!(
        run(&mut s, id, "^cast nukes").await.1,
        vec!["You need a target for that."]
    );
    s.rules.set("Bots:AllowCommandedMez", "false");
    assert_eq!(
        run(&mut s, id, "^cast mez").await.1,
        vec!["This commanded type is currently disabled."]
    );
    assert_eq!(run(&mut s, id, "^cast movementspeed help").await.1.len(), 2);
    assert_eq!(
        run(&mut s, id, "^cast shrink help").await.1,
        vec![
            "You can also use [single], [group], [ae]. Ex: ^cast movementspeed group.",
            "There are no additional options for ^cast."
        ]
    );
    // a heal on the owner: the bot has no spell list, so nobody can cast it
    target(&mut s, id, id);
    let (_, m) = run(&mut s, id, "^cast regularheals spawned").await;
    assert_eq!(
        m,
        vec![
            "No bots are capable of casting [Regular Heal] on Owner. This could be due to this to any number of things: range, mana, immune, target type, etc.",
            "No bots are capable of casting this spell type."
        ]
    );
    let _ = a;
    // a nuke on another player (no PvP): "You cannot attack"
    let other = client(&mut s, "Other", 43, 0);
    target(&mut s, id, other);
    let (_, m) = run(&mut s, id, "^cast nukes").await;
    assert_eq!(m, vec!["You cannot attack [Other]."]);
}

/// The zone fixture of the bot spell tests with the owner "Owner" and the bot "Warbot" in one group.
async fn grouped_world(class: u8) -> (Server, u16, u16) {
    let (mut s, bot, _npc, owner) = crate::bot::spells::casting::tests::world().await;
    crate::timer::set_for_test(1_000);
    s.rules.set("Bots:Enabled", "true");
    s.bot_commands = BotCommands::built_in();
    s.bot_commands.loaded = true;
    s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
    s.entity.npcs.get_mut(&bot).unwrap().class_ = class;
    let mut g = crate::groups::Group::new(5, "Owner".into());
    g.add_member("Owner".into(), 42, false);
    s.groups.groups.insert(5, g);
    let kind = crate::group_npc::GroupNpcKind::Bot { bot_id: 7 };
    assert!(s.group_add_npc_member(5, bot, kind).await);
    assert!(s.mob_in_group_or_raid(bot, owner, false), "grouped");
    s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
    (s, bot, owner)
}

/// Gives the bot the spells (id, type) of its list.
fn give_spells(s: &mut Server, bot: u16, list: &[(u16, u32)]) {
    use crate::bot::spells::list::{BotSpell, BotSpellLists, assign_spells_to_types};
    let lists = BotSpellLists {
        spells: list
            .iter()
            .map(|&(spellid, r#type)| BotSpell {
                spellid,
                r#type,
                recast_delay: -1,
                minlevel: 1,
                maxlevel: 255,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let b = s
        .entity
        .npcs
        .get_mut(&bot)
        .unwrap()
        .bot
        .as_deref_mut()
        .unwrap();
    b.spell_ai.by_type = assign_spells_to_types(&lists.spells);
    b.spell_ai.lists = Some(lists);
    b.spell_ai.has_los = true;
}

/// bot_pet.cpp:226-330, 282-410: a grouped Magician takes the pet type its summon spells allow (the lowest level of
/// the spells named SumFire.. by `teleport_zone`), the type is the bot's `pet_chooser_id` setting, `current` reports
/// it, a level below the spells' is passed over.
#[tokio::test]
async fn petsettype_sets_the_type_a_magician_can_summon() {
    let (mut s, bot, owner) = grouped_world(13).await;
    let mut fire = crate::spell_effects::tests::spell(970, 33, 1, 0, false);
    fire.teleport_zone = "SumFire".into();
    fire.formula.classes[12] = 10;
    fire.formula.target_type = 6;
    fire.formula.good_effect = 1;
    s.spells.insert_for_test(fire);
    give_spells(&mut s, bot, &[(970, 5)]);
    // level 20 and the fire spell needs 10; no water spell: water is passed over
    assert_eq!(
        run(&mut s, owner, "^petsettype water spawned").await.1,
        vec!["No bots were selected."]
    );
    assert_eq!(
        run(&mut s, owner, "^petsettype fire spawned").await.1,
        vec!["Warbot says, 'I will now summon fire pets.'"]
    );
    assert_eq!(
        s.entity.npcs[&bot]
            .bot
            .as_deref()
            .unwrap()
            .base_settings
            .pet_chooser_id,
        2
    );
    assert_eq!(
        run(&mut s, owner, "^petsettype current spawned").await.1,
        vec!["Warbot says, 'I'm currently summoning fire pets.'"]
    );
    // a bot below the spell's level
    s.entity.npcs.get_mut(&bot).unwrap().level = 9;
    assert_eq!(
        run(&mut s, owner, "^petsettype auto spawned").await.1,
        vec!["No bots were selected."]
    );
}

/// bot_depart.cpp:20-210: a grouped bot lists the destinations of its teleport spells, and casts the one named.
#[tokio::test]
async fn depart_lists_and_casts_a_teleport_spell() {
    let (mut s, bot, owner) = grouped_world(13).await;
    s.zone.as_mut().unwrap(); // the zone of the fixture
    let mut port = crate::spell_effects::tests::spell(971, 83, 0, 0, false);
    port.teleport_zone = "nexus".into();
    port.name = "Port to Nexus".into();
    port.formula.target_type = 5;
    port.formula.good_effect = 1;
    s.spells.insert_for_test(port);
    give_spells(&mut s, bot, &[(971, 100)]);
    // a client has buff slots; the stack check of the cast has none to give without
    s.entity
        .clients
        .get_mut(&owner)
        .unwrap()
        .buffs
        .slots
        .resize(42, None);
    s.entity.npcs.get_mut(&bot).unwrap().mob.mana = 500;
    {
        // the fixture bot's stance holds every type by default
        use crate::bot::spells::settings::category as c;
        let b = s
            .entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap();
        b.spell_ai.set_type_setting(c::SPELL_HOLD, 100, 0);
    }
    run(&mut s, owner, "^depart list single spawned").await;
    let f = formatted(&mut s, owner);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].0, 1032, "GENERIC_SAY");
    assert_eq!(f[0].2[0], "Warbot");
    assert!(f[0].2[1].starts_with("I can port you to "), "{f:?}");
    run(&mut s, owner, "^depart nexus single spawned").await;
    let f = formatted(&mut s, owner);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].2[0], "Warbot");
    // upstream quirk: Teleport (100) is no `IsValidBotSpellType`, so `GetSpellTypeNameByID` says UNKNOWN SPELLTYPE
    assert_eq!(
        f[0].2[1],
        "Casting Port to Nexus [UNKNOWN SPELLTYPE] on Owner."
    );
    assert!(s.entity.npcs[&bot].mob.casting.is_casting());
}

/// bot_spell_holds.cpp:20-210, bot_spell_aggro_checks.cpp, bot_spell_delays.cpp, bot_spell_min_hp_pct.cpp,
/// bot_spell_announce_cast.cpp: the value is checked against the file's own range and message, `current` reads
/// the setting, one bot answers in its own voice, several by count (aggro_checks puts the type where the verb is).
#[tokio::test]
async fn spell_setting_commands_set_and_read_by_type() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 2);
    let with_settings = |s: &mut Server, bot: u16| {
        let class = s.entity.npcs[&bot].class_;
        let defaults = crate::bot::spells::settings::Defaults {
            class,
            rules: &s.rules,
            in_combat_buff_held: false,
        };
        let list = defaults.spell_settings(crate::bot::stance::BALANCED);
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .spell_ai
            .type_settings = list;
    };
    with_settings(&mut s, a);
    let get = |s: &Server, cat: u8, ty: u16| {
        s.entity.npcs[&a]
            .bot
            .as_deref()
            .unwrap()
            .spell_ai
            .type_setting(ty)
            .unwrap()
            .get(cat)
            .unwrap()
    };
    use crate::bot::spells::settings::category as c;
    // dot is type 8
    assert_eq!(
        run(&mut s, id, "^spellholds dots 2 spawned").await.1,
        vec!["You must enter either 0 for disabled or 1 for enabled."]
    );
    assert_eq!(
        run(&mut s, id, "^spellholds dots 1 spawned").await.1,
        vec!["Alpha says, 'My [DoT] spell hold was [enabled].'"]
    );
    assert_eq!(get(&s, c::SPELL_HOLD, 8), 1);
    assert_eq!(
        run(&mut s, id, "^spellholds 8 current spawned").await.1,
        vec!["Alpha says, 'My [DoT] spell hold is currently [enabled].'"]
    );
    assert!(
        run(&mut s, id, "^spellholds 99 1 spawned").await.1[0]
            .starts_with("You must choose a valid spell type. Spell types range from 0 to ")
    );
    // two bots: the count message
    let b = spawned(&mut s, id, 2, "Bravo", 2);
    with_settings(&mut s, b);
    assert_eq!(
        run(&mut s, id, "^spellholds dots 0 spawned").await.1,
        vec!["2 of your bots [disabled] their [DoT] spell hold."]
    );
    // upstream quirk: the aggro check names the type where the verb is
    assert_eq!(
        run(&mut s, id, "^spellaggrochecks dots 1 spawned").await.1,
        vec!["2 of your bots [DoT] their [enabled] aggro check."]
    );
    // delays: 100..60000, shown in seconds; the default actionable is the target
    assert_eq!(
        run(&mut s, id, "^spelldelays dots 50 spawned").await.1,
        vec!["You must enter a value between 100-60000 (100ms to 60s)."]
    );
    target(&mut s, id, a);
    assert_eq!(
        run(&mut s, id, "^spelldelays dots 2500").await.1,
        vec!["Alpha says, 'My [DoT] spell delay was set to [2.5] seconds.'"]
    );
    // percent commands: min HP says "of mana" upstream
    assert_eq!(
        run(&mut s, id, "^spellminhppct dots 101 spawned").await.1,
        vec!["You must enter a value between 0-100 (0% to 100% of mana)."]
    );
    assert_eq!(
        run(&mut s, id, "^spellminhppct dots 40").await.1,
        vec!["Alpha says, 'My [DoT] minimum HP was set to [40%].'"]
    );
    // announce all
    assert_eq!(
        run(&mut s, id, "^spellannouncecasts all 1").await.1,
        vec!["Alpha says, 'I will now announce [all] casts.'"]
    );
    assert_eq!(get(&s, c::SPELL_TYPE_ANNOUNCE_CAST, 20), 1);
    assert_eq!(
        run(&mut s, id, "^spellannouncecasts all current").await.1,
        vec!["You must specify a single type to check the current state of."]
    );
    // priorities: set, current
    assert_eq!(
        run(&mut s, id, "^spellengagedpriority dots 3").await.1,
        vec!["Alpha says, 'My [DoT] engaged cast priority was set to [3].'"]
    );
    assert_eq!(get(&s, c::SPELL_TYPE_ENGAGED_PRIORITY, 8), 3);
}

/// bot_spell_engaged_priority.cpp:158: `list` needs the owner's own bot targeted.
#[tokio::test]
async fn priority_list_needs_your_own_bot_targeted() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 2);
    assert_eq!(
        run(&mut s, id, "^spellengagedpriority list").await.1,
        vec!["You must target your own bot to list priorities."]
    );
    target(&mut s, id, a);
    run(&mut s, id, "^spellengagedpriority list").await;
    assert!(
        s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage),
        "the popup window"
    );
}

/// bot_spell_delays.cpp:165-188, bot_spell_min_thresholds.cpp:272-294, client_bot.cpp:233, 367-440: with the owner
/// targeted the commands read and write the client's own settings (defaults: delay 100, max threshold 100; a
/// Warrior's fast heal 2500ms and 40%), which the heals bots cast on the owner read.
#[tokio::test]
async fn the_clients_own_spell_settings() {
    let (mut s, id) = server();
    s.entity.clients.get_mut(&id).unwrap().class_ = 1;
    target(&mut s, id, id);
    assert_eq!(
        run(&mut s, id, "^spelldelays fastheals current").await.1,
        vec!["Your [Fast Heal] spell delay is currently [2.5] seconds."]
    );
    assert_eq!(
        run(&mut s, id, "^spelldelays fastheals 3000").await.1,
        vec!["Your [Fast Heal] spell delay was set to [3] seconds."]
    );
    assert_eq!(
        run(&mut s, id, "^spellmaxthresholds fastheals current")
            .await
            .1,
        vec!["Your [Fast Heal] maximum threshold is currently [40%]."]
    );
    assert_eq!(
        run(&mut s, id, "^spellminthresholds fastheals 10").await.1,
        vec!["Your [Fast Heal] minimum threshold was set to [10%]."]
    );
    // a type no client has
    let (_, m) = run(&mut s, id, "^spelldelays nukes 1000").await;
    assert_eq!(m[0], "Invalid spell type for clients.");
}

/// bot_database.cpp:2255, 2319 (client): the delays and thresholds that differ from their defaults are saved in
/// `bot_settings` by character (stance 0) and read back over the defaults.
#[tokio::test]
async fn the_clients_spell_settings_are_saved_and_loaded() {
    let tables: &[(&str, &str)] = &[];
    itest::with_scratch(tables, |db| async move {
        let prefix = db.t("");
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
        for q in eq_db_repos::bot_scratch::statements(&prefix) {
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
        }
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        s.rules.set("Bots:Enabled", "true");
        s.bot_commands = BotCommands::built_in();
        s.bot_commands.loaded = true;
        let id = client(&mut s, "Owner", 9_100_002, 0);
        s.entity.clients.get_mut(&id).unwrap().class_ = 1;
        s.client_load_bot_settings(id).await;
        target(&mut s, id, id);
        run(&mut s, id, "^spelldelays fastheals 3000").await;
        assert!(s.client_save_bot_settings(id).await);
        let r = db
            .raw(&format!(
                "SELECT `setting_id`, `setting_type`, `value` FROM `{prefix}bot_settings` WHERE `character_id` = 9100002"
            ))
            .await;
        assert_eq!(r.len(), 1, "{r:?}");
        // a new session of the character
        s.entity.clients.get_mut(&id).unwrap().bot_spell_settings.clear();
        s.client_load_bot_settings(id).await;
        assert_eq!(
            run(&mut s, id, "^spelldelays fastheals current").await.1,
            vec!["Your [Fast Heal] spell delay is currently [3] seconds."]
        );
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
    })
    .await;
}

/// bot_spell.cpp:44-583, bot.cpp:8292-8545: a spell setting is added, listed, toggled, updated and deleted
/// through `bot_spell_settings`; `^spells` says a bot with no list has no AI spells; `^enforcespellsettings`
/// toggles.
#[tokio::test]
async fn spell_settings_commands_keep_the_bots_rows() {
    let tables: &[(&str, &str)] = &[];
    itest::with_scratch(tables, |db| async move {
        let prefix = db.t("");
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
        for q in eq_db_repos::bot_scratch::statements(&prefix) {
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
        }
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        s.rules.set("Bots:Enabled", "true");
        s.bot_commands = BotCommands::built_in();
        s.bot_commands.loaded = true;
        let id = client(&mut s, "Owner", 9_100_003, 0);
        let a = spawned(&mut s, id, 31, "Alpha", 2);
        let mut sp = crate::spell_effects::tests::spell(1000, 0, 0, 0, false);
        sp.name = "Test Heal".into();
        s.spells.insert_for_test(sp);
        assert_eq!(
            run(&mut s, id, "^spellsettings").await.1,
            vec!["You must target a bot that you own to use this command."]
        );
        target(&mut s, id, a);
        assert_eq!(
            run(&mut s, id, "^spellsettingsadd 1000 5 10 90").await.1,
            vec![
                "Successfully added spell setting for Alpha.",
                "Spell Setting Added | Spell: Test Heal (1000) ",
                "Spell Setting Added | Priority: 5 Health: 10% to 90%",
            ]
        );
        let rows = db
            .raw(&format!(
                "SELECT `spell_id`, `priority`, `is_enabled` FROM `{prefix}bot_spell_settings` WHERE `bot_id` = 31"
            ))
            .await;
        assert_eq!(rows.len(), 1);
        let (_, m) = run(&mut s, id, "^spellsettingsadd 1000 5 10 90").await;
        assert!(m[0].starts_with("Alpha already has a spell setting for Test Heal (1000), trying using "), "{m:?}");
        assert_eq!(
            run(&mut s, id, "^spellsettingsadd 65000 5 10 90").await.1,
            vec!["Spell ID 65000 is invalid or could not be found."]
        );
        let (_, m) = run(&mut s, id, "^spellsettings").await;
        assert!(m[0].starts_with("Setting 1 | Spell: "), "{m:?}");
        assert_eq!(m[1], "Alpha has 1 spell setting.");
        assert_eq!(
            run(&mut s, id, "^spellsettingstoggle 1000 false").await.1,
            vec!["Successfully disabled spell for Alpha.", "Spell Disabled | Spell: Test Heal (1000)"]
        );
        let rows = db
            .raw(&format!("SELECT `is_enabled` FROM `{prefix}bot_spell_settings` WHERE `bot_id` = 31"))
            .await;
        assert_eq!(rows[0][0].as_deref(), Some(&b"0"[..]));
        assert_eq!(
            run(&mut s, id, "^spellsettingsupdate 1000 3 0 0").await.1[2],
            "Spell Setting Updated | Priority: 3 Health: Any"
        );
        assert_eq!(
            run(&mut s, id, "^spellsettingsdelete 1000").await.1,
            vec!["Successfully deleted spell setting for Alpha.", "Spell Setting Deleted | Spell: Test Heal (1000)"]
        );
        assert_eq!(
            run(&mut s, id, "^spellsettings").await.1,
            vec!["Alpha does not have any spell settings."]
        );
        assert_eq!(
            run(&mut s, id, "^spells").await.1,
            vec!["Alpha has no AI Spells."]
        );
        assert_eq!(
            run(&mut s, id, "^enforcespellsettings").await.1,
            vec!["Alpha's Spell Settings List entries are now enforced."]
        );
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
    })
    .await;
}

/// bot_behind_mob.cpp, bot_distance_ranged.cpp, bot_sit_mana_percent.cpp, bot_max_melee_range.cpp: the value is
/// checked and stored as the base setting; one bot answers in its voice, several by count; upstream's stray quote
/// at the end of the sit messages.
#[tokio::test]
async fn base_setting_commands_set_and_read() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 2);
    assert_eq!(
        run(&mut s, id, "^behindmob 2 spawned").await.1,
        vec!["You must enter either 0 for disabled or 1 for enabled."]
    );
    assert_eq!(
        run(&mut s, id, "^behindmob 1 spawned").await.1,
        vec!["Alpha says, 'I will now stay behind mobs.'"]
    );
    assert_eq!(
        run(&mut s, id, "^behindmob current spawned").await.1,
        vec!["Alpha says, 'I will stay behind mobs.'"]
    );
    assert_eq!(
        run(&mut s, id, "^distanceranged 301 spawned").await.1,
        vec!["You must enter a value within the range of 0 - 300."]
    );
    assert_eq!(
        run(&mut s, id, "^distanceranged x").await.1,
        vec!["Incorrect argument, use ^distanceranged help for a list of options."]
    );
    assert_eq!(
        run(&mut s, id, "^distanceranged 120 spawned").await.1,
        vec!["Alpha says, 'My Distance Ranged was set to 120.'"]
    );
    let b = spawned(&mut s, id, 2, "Bravo", 2);
    let _ = b;
    assert_eq!(
        run(&mut s, id, "^sitmanapercent 35 spawned").await.1,
        vec!["2 of your bots will now sit in combat whem at or below [35%] mana.'"]
    );
    assert_eq!(
        s.entity.npcs[&a]
            .bot
            .as_deref()
            .unwrap()
            .get_base_setting(crate::bot::spells::settings::base::SIT_MANA_PCT),
        35
    );
    assert_eq!(
        run(&mut s, id, "^maxmeleerange 0 spawned").await.1,
        vec!["2 of your bots will no longer stay at max melee range."]
    );
}

/// bot_find_aliases.cpp:20, bot_precombat.cpp:20, bot_set_assistee.cpp:40: the aliases of a command, the
/// attackable-target check, and assistees only from the group or raid.
#[tokio::test]
async fn findaliases_precombat_and_setassistee() {
    let (mut s, id) = server();
    assert_eq!(
        run(&mut s, id, "^findaliases nothing").await.1,
        vec!["No bot commands or aliases match 'nothing'"]
    );
    let (_, m) = run(&mut s, id, "^findaliases botfollowdistance").await;
    assert_eq!(
        m[0],
        "Available bot command aliases for 'botfollowdistance':"
    );
    assert_eq!(m.last().unwrap(), "1 bot command alias listed.");
    assert_eq!(
        run(&mut s, id, "^precombat").await.1,
        vec!["This command requires an attackable target."]
    );
    assert_eq!(
        run(&mut s, id, "^setassistee").await.1,
        vec!["You can only set your bots to assist clients that are in your group or raid."]
    );
    assert_eq!(
        run(&mut s, id, "^botsettings").await.1[0],
        "Available botsettings management subcommands:"
    );
}

/// bot_default_settings.cpp:20-332: an option restores the defaults of the bot's class and stance, for one spell
/// type or all; an unknown option names the help; one bot answers in its voice.
#[tokio::test]
async fn defaultsettings_restores_the_defaults() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 2);
    let class = s.entity.npcs[&a].class_;
    let defaults = crate::bot::spells::settings::Defaults {
        class,
        rules: &s.rules,
        in_combat_buff_held: false,
    };
    let list = defaults.spell_settings(crate::bot::stance::BALANCED);
    let default_delay = list[8].delay;
    s.entity
        .npcs
        .get_mut(&a)
        .unwrap()
        .bot
        .as_deref_mut()
        .unwrap()
        .spell_ai
        .type_settings = list;
    let delay = |s: &Server| {
        s.entity.npcs[&a]
            .bot
            .as_deref()
            .unwrap()
            .spell_ai
            .type_setting(8)
            .unwrap()
            .delay
    };
    run(&mut s, id, "^spelldelays dots 9000 spawned").await;
    assert_eq!(delay(&s), 9000);
    let (_, m) = run(&mut s, id, "^defaultsettings nonsense spawned").await;
    assert!(m[0].starts_with("Incorrect argument, use "), "{m:?}");
    assert_eq!(
        run(&mut s, id, "^defaultsettings spelldelays dots spawned")
            .await
            .1,
        vec!["Alpha says, 'My [DoT] Spell Delays were reset.'"]
    );
    assert_eq!(delay(&s), default_delay);
}

/// bot_copy_settings.cpp:20-384: one setting type is copied from a named bot to another of the owner's; the
/// checks name the bots; upstream's quirk of naming the first argument in "Could not find" for the target.
#[tokio::test]
async fn copysettings_copies_a_type_between_bots() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 2);
    let b = spawned(&mut s, id, 2, "Bravo", 2);
    for &x in &[a, b] {
        let class = s.entity.npcs[&x].class_;
        let list = crate::bot::spells::settings::Defaults {
            class,
            rules: &s.rules,
            in_combat_buff_held: false,
        }
        .spell_settings(crate::bot::stance::BALANCED);
        s.entity
            .npcs
            .get_mut(&x)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .spell_ai
            .type_settings = list;
    }
    target(&mut s, id, a);
    run(&mut s, id, "^spelldelays dots 7000").await;
    let (_, m) = run(&mut s, id, "^copysettings Alpha Bravo bogus").await;
    assert!(m[0].starts_with("Incorrect argument, use "), "{m:?}");
    assert_eq!(
        run(&mut s, id, "^copysettings Nobody Bravo spelldelays")
            .await
            .1,
        vec!["Could not find Nobody."]
    );
    assert_eq!(
        run(&mut s, id, "^copysettings Alpha Nobody spelldelays")
            .await
            .1,
        vec!["Could not find Alpha."]
    );
    assert_eq!(
        run(&mut s, id, "^copysettings Alpha Alpha spelldelays")
            .await
            .1,
        vec!["You cannot copy to the same bot that you're copying from."]
    );
    assert_eq!(
        run(&mut s, id, "^copysettings Alpha Bravo spelldelays dots")
            .await
            .1,
        vec!["Alpha's [DoT] Spell Delays were copied to Bravo."]
    );
    let delay = |s: &Server, x: u16| {
        s.entity.npcs[&x]
            .bot
            .as_deref()
            .unwrap()
            .spell_ai
            .type_setting(8)
            .unwrap()
            .delay
    };
    assert_eq!(delay(&s, b), 7000);
}

/// bot_timer.cpp:20-211, bot.cpp:8896-9350: a spell timer is set for a number of ms, read back as the time left,
/// and cleared; 'all' is for clearing only.
#[tokio::test]
async fn timer_sets_reads_and_clears() {
    let (mut s, id) = server();
    crate::timer::set_for_test(10_000);
    s.entity.clients.get_mut(&id).unwrap().admin = 255;
    let _a = spawned(&mut s, id, 1, "Alpha", 2);
    let mut sp = crate::spell_effects::tests::spell(1100, 0, 0, 0, false);
    sp.name = "Timed".into();
    s.spells.insert_for_test(sp);
    assert_eq!(
        run(&mut s, id, "^timer has spell all spawned").await.1,
        vec!["You can only use 'all' for clearing timers."]
    );
    assert_eq!(
        run(&mut s, id, "^timer set spell 1100 90000 spawned")
            .await
            .1,
        vec!["Alpha says, 'Setting Spell timer for 1100 to 90000.'"]
    );
    let (_, m) = run(&mut s, id, "^timer has spell 1100 spawned").await;
    assert!(
        m[0].starts_with("Alpha says, 'I have ") && m[0].ends_with(" remaining.'"),
        "{m:?}"
    );
    assert_eq!(
        run(&mut s, id, "^timer clear spell all spawned").await.1,
        vec!["Alpha says, 'Clearing Spell timers.'"]
    );
    assert_eq!(
        run(&mut s, id, "^timer has spell 1100 spawned").await.1,
        vec!["Alpha says, 'I do not have that timer currently.'"]
    );
}

/// `BotDatabase::SaveBotBlockedBuffs` / `LoadBotBlockedBuffs` (bot_database.cpp:2466-2571): the entries that
/// block something are saved and come back; a list with nothing in it leaves no rows.
#[tokio::test]
async fn a_bot_blocked_buff_list_is_saved_and_loaded() {
    itest::with_scratch(&[], |db| async move {
        let prefix = db.t("");
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
        for q in eq_db_repos::bot_scratch::statements(&prefix) {
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
        }
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        s.rules.set("Bots:Enabled", "true");
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(500, 0, 1, 0, false));
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(501, 0, 1, 0, false));
        let id = client(&mut s, "Owner", 9_100_003, 0);
        let bot = spawned(&mut s, id, 4, "Blocky", 2);
        s.bot_set_blocked_buff(bot, 500, true, false);
        s.bot_set_blocked_buff(bot, 501, true, true);
        assert!(s.bot_save_blocked_buffs(bot).await);
        let rows = db
            .raw(&format!(
                "SELECT `spell_id` FROM `{prefix}bot_blocked_buffs` WHERE `bot_id` = 4"
            ))
            .await;
        assert_eq!(rows.len(), 2);
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .blocked_buffs
            .clear();
        s.bot_load_blocked_buffs(bot).await;
        assert!(s.bot_is_blocked_buff(bot, 500, false) && s.bot_is_blocked_buff(bot, 501, true));
        // nothing blocked: the rows go and nothing is written
        s.bot_set_blocked_buff(bot, 500, false, false);
        s.bot_set_blocked_buff(bot, 501, false, true);
        assert!(s.bot_save_blocked_buffs(bot).await);
        let rows = db
            .raw(&format!("SELECT 1 FROM `{prefix}bot_blocked_buffs`"))
            .await;
        assert!(rows.is_empty());
    })
    .await;
}

/// bot_blocked_buffs.cpp:20-473: spells are added to and removed from a grouped bot's blocked list, the list shows
/// them with a link, wipe empties it; the pet list is separate; the rule turns the command off.
#[tokio::test]
async fn blockedbuffs_add_list_remove_and_wipe() {
    let (mut s, bot, owner) = grouped_world(1).await;
    s.rules.set("Bots:AllowBotBlockedBuffs", "false");
    assert_eq!(
        run(&mut s, owner, "^blockedbuffs list").await.1,
        vec!["This command is disabled."]
    );
    s.rules.set("Bots:AllowBotBlockedBuffs", "true");
    let mut sp = crate::spell_effects::tests::spell(202, 0, 1, 0, false);
    sp.name = "Courage".into();
    sp.formula.target_type = 5;
    sp.formula.good_effect = 1;
    s.spells.insert_for_test(sp);
    target(&mut s, owner, bot);
    assert_eq!(
        run(&mut s, owner, "^blockedbuffs add 99999").await.1,
        vec!["You must enter a valid spell ID."]
    );
    assert_eq!(
        run(&mut s, owner, "^blockedbuffs add 202").await.1,
        vec!["Warbot is now blocking Courage [#202]"]
    );
    assert!(s.bot_is_blocked_buff(bot, 202, false));
    assert!(!s.bot_is_blocked_buff(bot, 202, true));
    let (_, m) = run(&mut s, owner, "^blockedbuffs list").await;
    assert!(
        m[0].starts_with("Warbot says, 'Courage [#202] is currently blocked. ["),
        "{m:?}"
    );
    assert_eq!(
        run(&mut s, owner, "^blockedpetbuffs add 202").await.1,
        vec!["Warbot is now blocking Courage [#202] on their pet."]
    );
    assert_eq!(
        run(&mut s, owner, "^blockedbuffs wipe").await.1,
        vec!["Warbot says, I have wiped my blocked buffs list.'"]
    );
    assert_eq!(
        run(&mut s, owner, "^blockedbuffs list").await.1,
        vec!["Warbot says, 'I am not currently blocking any buffs.'"]
    );
}

/// bot_pet.cpp:33-62: `^petgetlost` makes a bot's summoned pet depop and lets the bot go of it; a charmed pet is
/// kept; the count is of the pets released.
#[tokio::test]
async fn petgetlost_releases_summoned_pets_only() {
    let (mut s, id) = server();
    let bot = spawned(&mut s, id, 1, "Magebot", 13);
    let add_pet = |s: &mut Server, owner: u16, ty: u8| {
        let mut st = crate::pets::PetState::new(owner, b"Magebot".to_vec(), ty, 5, 0);
        st.owner_bot = true;
        let mut pet =
            crate::npc::Npc::new(std::sync::Arc::new(Default::default()), 0, [0.0; 4], None);
        pet.pet = Some(st);
        s.add_npc(pet)
    };
    let charmed = add_pet(&mut s, bot, crate::pets::pet_type::CHARMED);
    assert_eq!(
        run(&mut s, id, "^petgetlost spawned").await.1,
        vec!["0 of your bots released their summoned pets"]
    );
    assert!(!s.entity.npcs[&charmed].p_depop);
    s.entity.npcs.get_mut(&charmed).unwrap().pet = None;
    let pet = add_pet(&mut s, bot, crate::pets::pet_type::NORMAL);
    assert_eq!(
        run(&mut s, id, "^petgetlost spawned").await.1,
        vec!["1 of your bots released their summoned pet"]
    );
    assert!(s.entity.npcs[&pet].p_depop);
    assert!(s.pet_of(bot).is_none());
}

/// bot_track.cpp:20-89, bot.cpp:7608: the best tracker of the owner's bots is picked (a Ranger first, a Druid or Bard
/// only without a scope), says its tracking, and the owner gets the window of the trackable mobs in range, named by
/// their con colour.
#[tokio::test]
async fn track_shows_the_spawn_window_of_the_best_tracker() {
    let (mut s, id) = server();
    assert_eq!(
        run(&mut s, id, "^track").await.1,
        vec!["No bots are capable of performing this action"]
    );
    let _ranger = spawned(&mut s, id, 1, "Rangerbot", 4);
    let t = crate::npc_types::NpcType {
        trackable: true,
        level: 10,
        name: "a_rat".into(),
        ..Default::default()
    };
    let mut npc = crate::npc::Npc::new(std::sync::Arc::new(t), 0, [12.0, 22.0, 30.0, 0.0], None);
    npc.name = b"a_rat".to_vec();
    npc.level = 10;
    s.add_npc(npc);
    run(&mut s, id, "^track local").await;
    let w = popups(&mut s, id);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(w[0].0, "Bot Tracking Window");
    assert!(
        w[0].1.contains("a rat<br>") && w[0].1.ends_with("</c>"),
        "{w:?}"
    );
}

/// bot_discipline.cpp:20-275: a grouped bot with an aggressive discipline in its list uses it on the owner's command
/// (self target), is told when the discipline is on its timer, and the answer counts the bots.
#[tokio::test]
async fn discipline_uses_the_bots_aggressive_discipline() {
    let (mut s, bot, owner) = grouped_world(1).await;
    assert!(
        run(&mut s, owner, "^discipline nonsense").await.1[0].starts_with("Incorrect argument")
    );
    assert_eq!(
        run(&mut s, owner, "^discipline aggressive spawned").await.1,
        vec![
            "No bots were capable of doing that. This could be because they don't have the ability or things like Line of Sight, range, endurance, etc."
        ]
    );
    let mut sp = crate::spell_effects::tests::spell(1200, 0, 1, 0, false);
    sp.name = "Fury".into();
    sp.formula.target_type = 6;
    sp.formula.good_effect = 1;
    s.spells.insert_for_test(sp);
    give_spells(&mut s, bot, &[(1200, 201)]);
    s.entity.npcs.get_mut(&bot).unwrap().mob.endurance = 1000;
    let (_, m) = run(&mut s, owner, "^discipline aggressive spawned").await;
    assert_eq!(m, vec!["Warbot used an aggressive discipline."], "{m:?}");
}

/// spells.cpp:2772-2776: a bot pays the endurance of what it casts (`Bot::SetEndurance`), never going under zero.
#[tokio::test]
async fn a_bot_pays_the_endurance_of_its_discipline() {
    let (mut s, bot, owner) = grouped_world(1).await;
    let mut sp = crate::spell_effects::tests::spell(1200, 0, 1, 0, false);
    sp.name = "Fury".into();
    sp.formula.target_type = 6;
    sp.formula.good_effect = 1;
    sp.formula.endurance_cost = 100;
    s.spells.insert_for_test(sp);
    give_spells(&mut s, bot, &[(1200, 201)]);
    let n = s.entity.npcs.get_mut(&bot).unwrap();
    (n.mob.endurance, n.mob.max_end) = (1000, 1000);
    let (_, m) = run(&mut s, owner, "^discipline aggressive spawned").await;
    assert_eq!(m, vec!["Warbot used an aggressive discipline."], "{m:?}");
    s.npc_finish_cast(bot).await;
    assert_eq!(s.entity.npcs[&bot].mob.endurance, 900);
}

/// bot_discipline.cpp:178 `HasDiscBuff`: a bot has no song or discipline window (`Mob::GetFirstBuffSlot` is 0), so a
/// short discipline lands in slot 0 and a second self discipline waits for it. Before, it went to the song window and
/// the bot cast over it.
#[tokio::test]
async fn a_bot_with_a_discipline_running_does_not_start_another() {
    let (mut s, bot, owner) = grouped_world(1).await;
    let mut sp = crate::spell_effects::tests::spell(1200, 0, 1, 0, false);
    sp.name = "Fury".into();
    sp.formula.target_type = 6;
    sp.formula.good_effect = 1;
    sp.formula.buff_duration_formula = 1;
    sp.extra.ints.is_discipline = 1;
    sp.short_buff = true;
    s.spells.insert_for_test(sp.clone());
    give_spells(&mut s, bot, &[(1200, 201)]);
    s.entity.npcs.get_mut(&bot).unwrap().mob.endurance = 1000;
    let row = crate::buffs::Buff {
        row: eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id: 1200,
            caster_level: 10,
            ticsremaining: 50,
            ..Default::default()
        },
        caster: bot,
    };
    assert_eq!(s.add_spell_buff(bot, &sp, row), Some(0));
    let (_, m) = run(&mut s, owner, "^discipline aggressive spawned").await;
    assert!(!m.iter().any(|l| l.starts_with("Warbot used")), "{m:?}");
}

/// bot_pick_lock.cpp:20-76, bot_command.h:982-1019: the best lock picker of the owner's Rogues and Bards (by class
/// cap at its level) opens the closed doors within reach whose lock it can pick, and says so for the others.
#[tokio::test]
async fn picklock_opens_doors_the_best_picker_can() {
    let (mut s, id) = server();
    s.entity.clients.get_mut(&id).unwrap().admin = 255;
    assert_eq!(
        run(&mut s, id, "^picklock").await.1,
        vec!["No bots are capable of performing this action"]
    );
    let _rogue = spawned(&mut s, id, 1, "Rogbot", 9);
    std::sync::Arc::make_mut(&mut s.combat_data)
        .caps
        .insert((9, 10, 35), 100);
    let mk = |lock: i16| {
        crate::doors::Door::new(eq_db_repos::tables::doors::Doors {
            lockpick: lock,
            pos_x: 10.0,
            pos_y: 20.0,
            pos_z: 30.0,
            ..Default::default()
        })
    };
    s.add_door(mk(60));
    s.add_door(mk(150));
    let (_, m) = run(&mut s, id, "^picklock").await;
    assert_eq!(m, vec!["2 doors attempted - 1 door successful"]);
    let open: Vec<bool> = s.entity.doors.values().map(|d| d.open).collect();
    assert_eq!(open.iter().filter(|&&o| o).count(), 1);
}

/// bot_pickpocket.cpp:20-215: the rule, a Rogue of 7, an attackable NPC target within reach and not far above the
/// bot's level are required, each with its own answer.
#[tokio::test]
async fn pickpocket_checks_before_it_rolls() {
    let (mut s, id) = server();
    s.rules.set("Bots:AllowPickpocketCommand", "false");
    assert_eq!(
        run(&mut s, id, "^pickpocket").await.1,
        vec!["Bot command pickpocket is not enabled on this server."]
    );
    s.rules.set("Bots:AllowPickpocketCommand", "true");
    assert_eq!(
        run(&mut s, id, "^pickpocket").await.1,
        vec!["No bots are capable of performing this action"]
    );
    s.entity.clients.get_mut(&id).unwrap().current_hp = 100;
    let _rogue = spawned(&mut s, id, 1, "Rogbot", 9);
    // the rogue bot is level 10; a Rogue of 7 is there, no target
    assert_eq!(
        run(&mut s, id, "^pickpocket").await.1,
        vec!["You must <target> an enemy to use this command"]
    );
    let mk = |s: &mut Server, pos: [f32; 4], level: u8| {
        let t = crate::npc_types::NpcType {
            level,
            ..Default::default()
        };
        let mut n = crate::npc::Npc::new(std::sync::Arc::new(t), 0, pos, None);
        n.level = level;
        n.current_hp = 50;
        n.max_hp = 50;
        s.add_npc(n)
    };
    let far = mk(&mut s, [100.0, 20.0, 30.0, 0.0], 10);
    target(&mut s, id, far);
    assert_eq!(
        run(&mut s, id, "^pickpocket").await.1,
        vec!["You must be closer to an enemy to use this command"]
    );
    let high = mk(&mut s, [10.0, 20.0, 30.0, 0.0], 40);
    target(&mut s, id, high);
    assert_eq!(
        run(&mut s, id, "^pickpocket").await.1,
        vec!["You are too inexperienced to pick pocket this target"]
    );
}

/// bot_apply_poison.cpp:20-122: the rule, an owned Rogue bot of 18 as the target, a poison on the cursor, its race
/// and level are each refused with their own line.
#[tokio::test]
async fn applypoison_checks_the_target_and_the_cursor() {
    let (mut s, id) = server();
    s.rules.set("Bots:AllowApplyPoisonCommand", "false");
    assert_eq!(
        run(&mut s, id, "^applypoison").await.1,
        vec!["Bot command applypoison is not enabled on this server."]
    );
    s.rules.set("Bots:AllowApplyPoisonCommand", "true");
    assert_eq!(
        run(&mut s, id, "^applypoison").await.1,
        vec!["You must target a rogue bot that you own to use this command!"]
    );
    let rogue = spawned(&mut s, id, 1, "Rogbot", 9);
    target(&mut s, id, rogue);
    assert_eq!(
        run(&mut s, id, "^applypoison").await.1,
        vec!["Your rogue bot must be level 18 before he can apply poison!"]
    );
    s.entity.npcs.get_mut(&rogue).unwrap().level = 20;
    assert_eq!(
        run(&mut s, id, "^applypoison").await.1,
        vec!["No item found on cursor!"]
    );
}

/// bot_inventory.cpp:338-396: the window lists the 23 equipment slots, worn items green and empty slots yellow.
#[tokio::test]
async fn inventorywindow_lists_every_equipment_slot() {
    let (mut s, id) = server();
    let a = spawned(&mut s, id, 1, "Alpha", 1);
    target(&mut s, id, a);
    run(&mut s, id, "^inventorywindow").await;
    let w = popups(&mut s, id);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(w[0].0, "Alpha's Inventory");
    assert_eq!(w[0].1.matches("<tr>").count(), 23);
    assert!(w[0].1.contains("<c \"#FFFF00\">Empty</c>"));
}

/// bot_appearance.cpp:155-318, bot.cpp:8175: bad arguments answer with their own line; a worn piece takes the colour,
/// the bot's row is saved; upstream's `*` is no number, so the usage answers it.
#[tokio::test]
async fn botdyearmor_checks_its_arguments_and_dyes_a_worn_piece() {
    let (mut s, id) = server();
    let (_, m) = run(&mut s, id, "^botdyearmor *").await;
    assert!(
        m[0].starts_with("Usage: ^botdyearmor [Material Slot]"),
        "{m:?}"
    );
    assert_eq!(
        run(&mut s, id, "^botdyearmor 9 1 2 3").await.1,
        vec![
            "Valid material slots for this command are:",
            "Material Slots: * (All), 0 (Head), 1 (Chest), 2 (Arms), 3 (Wrists), 4 (Hands), 5 (Legs), 6 (Feet)"
        ]
    );
    assert_eq!(
        run(&mut s, id, "^botdyearmor 0 x 2 3").await.1,
        vec!["Valid Red values for this command are 0 to 255."]
    );
    let tables: &[(&str, &str)] = &[];
    itest::with_scratch(tables, |db| async move {
        let prefix = db.t("");
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
        for q in eq_db_repos::bot_scratch::statements(&prefix) {
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
        }
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        s.rules.set("Bots:Enabled", "true");
        s.bot_commands = BotCommands::built_in();
        s.bot_commands.loaded = true;
        let id = client(&mut s, "Owner", 9_100_004, 0);
        let a = spawned(&mut s, id, 41, "Alpha", 1);
        target(&mut s, id, a);
        s.entity
            .npcs
            .get_mut(&a)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .worn
            .push(crate::bot::WornItem {
                slot: 2,
                item: std::sync::Arc::new(eq_rof2::pod::zeroed()),
                color: 0,
                inst: None,
                charges: 0,
            });
        // slot 0 is the head (inventory slot 2)
        run(&mut s, id, "^botdyearmor 0 255 0 16 target").await;
        let w = &s.entity.npcs[&a].bot.as_deref().unwrap().worn[0];
        assert_eq!(w.color, 0x00ff_0010);
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
    })
    .await;
}

/// bot_command.cpp:723-775: which classes can cast a type, from the commanded spell type minimum levels.
#[tokio::test]
async fn usage_required_bots_lists_the_classes_that_can_cast() {
    let (mut s, id) = server();
    s.bot_send_usage_required_bots(id, 0);
    assert_eq!(
        said(&mut s, id),
        vec!["No bots are capable of casting this spell type."]
    );
    let mut map = crate::bot::spells::min_levels::MinLevels::new();
    let e = map.entry(0).or_default();
    for class in 1..=16u8 {
        e.insert(class, crate::bot::spells::min_levels::MinLevel::default());
    }
    s.bot_min_levels = map.clone();
    s.bot_send_usage_required_bots(id, 0);
    assert_eq!(
        said(&mut s, id),
        vec!["No bots are capable of casting this spell type"]
    );
    map.get_mut(&0).unwrap().insert(
        11,
        crate::bot::spells::min_levels::MinLevel {
            min_level: 5,
            description: "Necromancer [11]: 5".into(),
        },
    );
    s.bot_min_levels = map;
    s.bot_send_usage_required_bots(id, 0);
    assert_eq!(
        said(&mut s, id),
        vec![
            "Required bots to cast: Class [Class ID]: [Level]",
            "Necromancer [11]: 5"
        ]
    );
}

/// bot_item_use.cpp:167-300: a worn item in the slot makes the line "instead of my <item>" with the remove link; a
/// lore conflict with something worn skips the bot.
#[tokio::test]
async fn itemuse_names_the_worn_item_and_skips_a_lore_conflict() {
    let (mut s, id) = server();
    let w = spawned(&mut s, id, 1, "Warbot", 1);
    let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    d.ID = 1001;
    d.Slots = 1 << 13;
    d.Races = 0xFFFF;
    d.Classes = 1;
    let mut worn: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    worn.ID = 1002;
    worn.Slots = 1 << 13;
    worn.LoreGroup = 7;
    let worn = std::sync::Arc::new(worn);
    s.entity
        .npcs
        .get_mut(&w)
        .unwrap()
        .bot
        .as_deref_mut()
        .unwrap()
        .worn
        .push(crate::bot::WornItem {
            slot: 13,
            item: worn,
            color: 0,
            inst: None,
            charges: 0,
        });
    let put = |s: &mut Server, d: crate::item_data::ItemData| {
        let inst = crate::item_instance::ItemInstance::new(
            std::sync::Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        let inv = &mut s.entity.clients.get_mut(&id).unwrap().items.inv;
        inv.cursor.clear();
        inv.push_cursor(inst);
    };
    put(&mut s, d);
    let (_, m) = run(&mut s, id, "^itemuse").await;
    assert_eq!(m.len(), 1, "{m:?}");
    assert!(m[0].contains("for my Primary instead of my "), "{m:?}");
    assert!(m[0].contains("remove my item"), "{m:?}");
    // the same lore group as the worn item: the bot is skipped
    let mut d2: crate::item_data::ItemData = eq_rof2::pod::zeroed();
    d2.ID = 1003;
    d2.Slots = 1 << 13;
    d2.Races = 0xFFFF;
    d2.Classes = 1;
    d2.LoreGroup = 7;
    put(&mut s, d2);
    assert!(run(&mut s, id, "^itemuse").await.1.is_empty());
}

/// bot.cpp:8843: the starting items of the race and class that the bot can wear go to `bot_inventories`.
#[tokio::test]
async fn a_new_bot_gets_its_starting_items() {
    let tables: &[(&str, &str)] = &[(
        "items",
        "classes = 65535 AND races = 65535 AND slots > 0 LIMIT 3",
    )];
    itest::with_scratch(tables, |db| async move {
        let prefix = db.t("");
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
        for q in eq_db_repos::bot_scratch::statements(&prefix) {
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
        }
        let item = db
            .raw(&format!(
                "SELECT `id` FROM `{prefix}items` WHERE `classes` = 65535 AND `races` = 65535 AND `slots` > 0 LIMIT 1"
            ))
            .await;
        let item: u32 = String::from_utf8_lossy(item[0][0].as_deref().unwrap())
            .parse()
            .unwrap();
        db.raw(&format!(
            "INSERT INTO `{prefix}bot_starting_items` (`races`, `classes`, `item_id`, `slot_id`, `min_expansion`, `max_expansion`) VALUES (0, 0, {item}, 13, -1, -1), (0, 0, 999999999, 14, -1, -1)"
        ))
        .await;
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        s.bot_add_starting_items(77, 1, 1).await;
        let rows = db
            .raw(&format!(
                "SELECT `slot_id`, `item_id` FROM `{prefix}bot_inventories` WHERE `bot_id` = 77"
            ))
            .await;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0][0].as_deref(), Some(&b"13"[..]));
        for t in eq_db_repos::bot_scratch::tables() {
            db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
        }
    })
    .await;
}

/// client.cpp:1233-1238 and bot_help.cpp:45-49: a command the table lacks goes to a script's EVENT_BOT_COMMAND
/// (`bot_command` without the `^`, the words after it in `args`); an answer of 1 or more keeps the "not
/// recognized" line away, and `^help` adds the answer to its count. embparser.cpp:2147 and lua_parser_events.cpp:1267.
#[tokio::test(flavor = "current_thread")]
async fn a_script_answers_an_unknown_bot_command() {
    let (mut s, id) = server();
    let dir = std::env::temp_dir().join(format!("zz_botcmd_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("testzone")).unwrap();
    std::fs::write(
        dir.join("testzone").join("player_v0.lua"),
        "function event_bot_command(e)
  e.self:Message(15, 'bc ' .. e.bot_command .. ' ' .. tostring(e.args[2]))
  return e.bot_command == 'frob' and 3 or (e.bot_command == 'help' and 2 or 0)
end",
    )
    .unwrap();
    s.quests = Some(crate::quest::Quests::start(
        vec![dir.clone()],
        vec![],
        "testzone",
        0,
        vec![],
        std::collections::HashMap::new(),
        (1, 0, "Test".into()),
        None,
    ));
    s.bot_chat_command(id, b"^frob one two").await;
    assert_eq!(said(&mut s, id), vec!["bc frob two"]);
    s.bot_chat_command(id, b"^other").await;
    assert_eq!(
        said(&mut s, id),
        vec!["bc other nil", "Bot command '^other' not recognized."]
    );
    s.bot_chat_command(id, b"^help frob").await;
    let t = said(&mut s, id);
    assert!(t.iter().any(|l| l == "2 bot commands listed."), "{t:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// command.cpp:109 and :768-795: `#bot` exists only with `Bots:Enabled`; `#bot help` runs `^help` (the characters of
/// "#bot" are skipped, the next one becomes the `^`), and what no table knows is "Bot command '..' not recognized.".
#[tokio::test]
async fn the_gm_command_bot_runs_a_bot_command() {
    let (mut s, id) = server();
    s.rules.set("Bots:Enabled", "false");
    assert_eq!(s.command_dispatch(id, b"#bot help", false).await, -2);
    s.gm_commands.loaded = false;
    s.rules.set("Bots:Enabled", "true");
    assert_eq!(s.command_dispatch(id, b"#bot help zzzqq", false).await, 0);
    let t = said(&mut s, id);
    assert!(t.iter().any(|l| l == "0 bot commands listed."), "{t:?}");
    assert_eq!(s.command_dispatch(id, b"#bot nosuch x", false).await, 0);
    assert_eq!(
        said(&mut s, id),
        vec!["Bot command '^nosuch x' not recognized."]
    );
}

/// gm_commands/find/find_bot.cpp: `#find bot <id>` names the bot or says it does not exist; a name search lists the
/// matches (a `-deleted-` name is left out) and counts them; with none, upstream prints "No bots found" and then
/// still goes on to "0 Bots found".
#[tokio::test]
async fn find_bot_looks_up_by_id_and_by_name() {
    itest::with_scratch(&[], |db| async move {
        let prefix = db.t("");
        for q in eq_db_repos::bot_scratch::statements(&prefix) {
            assert!(db.raw_ok(&q).await.is_some(), "{q}");
        }
        db.raw(&format!("INSERT INTO `{prefix}bot_data` (`bot_id`, `owner_id`, `name`) VALUES (5, 1, 'Alpha'), (6, 1, 'Alphabet'), (7, 1, 'Alpha-deleted-7'), (1234, 1, 'Beta')")).await;
        let (mut s, _) = itest::server(0, db.clone(), vec![]);
        // command_find lists `bot` only if (RuleB(Bots, Enabled))
        s.rules.set("Bots:Enabled", "true");
        let id = client(&mut s, "Gm", 1, 255);
        let mut run = async |cmd: &str| {
            s.command_dispatch(id, cmd.as_bytes(), false).await;
            said(&mut s, id)
        };
        assert_eq!(run("#find bot 5").await, ["Bot ID 5 | Alpha"]);
        assert_eq!(run("#find bot 9").await, ["Bot ID 9 does not exist or is invalid."]);
        assert_eq!(
            run("#find bot ALPHA").await,
            ["Bot ID 5 | Alpha", "Bot ID 6 | Alphabet", "2 Bots found matching 'ALPHA'."]
        );
        assert_eq!(run("#find bot beta").await, ["Bot ID 1,234 | Beta", "1 Bot found matching 'beta'."]);
        assert_eq!(
            run("#find bot zzz").await,
            ["No bots found matching 'zzz'.", "0 Bots found matching 'zzz'."]
        );
    })
    .await;
}

/// spells.cpp:2416: with `Bots:CazicTouchBotsOwner` Cazic Touch (982) and Touch of Vinitras (2859) aimed at a bot go
/// to its owner; no other spell, and not with the rule off.
#[tokio::test]
async fn cazic_touch_aimed_at_a_bot_goes_to_its_owner() {
    let (mut s, id) = server();
    let bot = spawned(&mut s, id, 1, "Bota", 1);
    s.rules.set("Bots:CazicTouchBotsOwner", "false");
    assert_eq!(s.cazic_touch_target(bot, 982), bot);
    s.rules.set("Bots:CazicTouchBotsOwner", "true");
    assert_eq!(s.cazic_touch_target(bot, 982), id);
    assert_eq!(s.cazic_touch_target(bot, 2859), id);
    assert_eq!(s.cazic_touch_target(bot, 1), bot, "another spell");
}

/// spells.cpp:3604: a bot's buff that a stronger one blocks tells its owner (Chat::SpellFailure) with
/// `Bots:BotsUseLiveBlockedMessage`, unless the bot is a bard.
#[tokio::test]
async fn a_bots_blocked_buff_is_told_to_its_owner() {
    use crate::buffs::Buff;
    use crate::spell_effects::tests::spell;
    for (value, class, expect) in [("false", 1, false), ("true", 1, true), ("true", 8, false)] {
        let (mut s, id) = server();
        let bot = spawned(&mut s, id, 1, "Bota", class);
        s.rules.set("Bots:BotsUseLiveBlockedMessage", value);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .buffs
            .slots
            .resize(42, None);
        let (strong, weak) = (
            spell(990, 1, 100, 100, false),
            spell(991, 1, 10, 100, false),
        );
        s.spells.insert_for_test(strong.clone());
        s.spells.insert_for_test(weak.clone());
        let row = |spell_id| eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        assert!(
            s.add_spell_buff(
                id,
                &strong,
                Buff {
                    row: row(990),
                    caster: bot
                }
            )
            .is_some()
        );
        said(&mut s, id);
        let got = s.add_spell_buff(
            id,
            &weak,
            Buff {
                row: row(991),
                caster: bot,
            },
        );
        assert!(got.is_none(), "the weaker buff is blocked");
        let t = said(&mut s, id);
        assert_eq!(
            t.iter().any(|l| l.contains("did not take hold on")),
            expect,
            "{value} {class}: {t:?}"
        );
    }
}

/// client_packet.cpp:4297, client_process.cpp:187, client_packet.cpp:14813 and bot.cpp:5723: /camp starts the owner's
/// bot camp timer (`Bots:CampTimer` seconds) when `Bots:Enabled`; standing up stops it; when it runs out
/// `Bot::BotOrderCampAll` camps every bot of the owner (of one class when asked).
#[tokio::test]
async fn camp_starts_the_bot_camp_timer_and_it_camps_every_bot() {
    let (mut s, id) = server();
    s.rules.set("Bots:CampTimer", "7");
    s.rules.set("Bots:Enabled", "false");
    s.handle_camp(id).await;
    assert!(!s.entity.clients[&id].bot_camp_timer.enabled());
    s.rules.set("Bots:Enabled", "true");
    s.handle_camp(id).await;
    let t = &s.entity.clients[&id].bot_camp_timer;
    assert!(t.enabled());
    assert_eq!(t.duration(), 7000);

    let warrior = spawned(&mut s, id, 1, "Bota", 1);
    let cleric = spawned(&mut s, id, 2, "Botb", 2);
    s.bot_order_camp_all(id, 2).await;
    assert!(!s.entity.npcs[&warrior].p_depop, "another class stays");
    assert!(s.entity.npcs[&cleric].p_depop);
    s.bot_order_camp_all(id, 0).await;
    assert!(s.entity.npcs[&warrior].p_depop);
}

/// spell_effects.cpp:189 and :3920: a bot (which is not `IsNPC()`) raises EVENT_SPELL_EFFECT_BOT, and a non-zero return of
/// the spell's script skips the spell's own effects (here a heal); without a script the heal lands.
#[tokio::test]
async fn a_spell_script_hears_a_spell_effect_on_a_bot() {
    use crate::spell_effects::tests::spell;
    let dir = std::env::temp_dir().join(format!("zz_bot_spell_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("global/spells")).unwrap();
    std::fs::write(
        dir.join("global/spells/4000.lua"),
        "function event_spell_effect(e) return 1 end",
    )
    .unwrap();
    for script in [false, true] {
        let (mut s, id) = server();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let bot = spawned(&mut s, id, 1, "Bota", 1);
        let heal = spell(4000, 0, 5, 0, false);
        s.spells.insert_for_test(heal.clone());
        if script {
            s.quests = Some(crate::quest::Quests::start(
                vec![dir.clone()],
                vec![],
                "qeynos2",
                0,
                s.spells.valid(),
                std::collections::HashMap::new(),
                (2, 0, "North Qeynos".into()),
                None,
            ));
        }
        {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.max_hp = 1000;
            n.current_hp = 100;
        }
        let mob = s.spell_mob(id).unwrap();
        s.land_spell(id, bot, &mob, &heal).await;
        s.quest_flush().await;
        let hp = s.entity.npcs[&bot].current_hp;
        assert_eq!(hp > 100, !script, "script {script}: hp {hp}");
        if script {
            let raised = crate::quest::RAISED_SPELL_EVENTS.with(|v| v.borrow().clone());
            assert_eq!(raised, [crate::quest::Event::SpellEffectBot]);
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// `Client:CampAllBots([class])` (Lua) is `Bot::BotOrderCampAll`: every bot of the owner (of one class when given) camps
/// at once.
#[tokio::test]
async fn the_lua_camp_all_bots_camps_the_owners_bots_at_once() {
    let (mut s, id) = server();
    let warrior = spawned(&mut s, id, 1, "Bota", 1);
    let cleric = spawned(&mut s, id, 2, "Botb", 2);
    let camp = |class_id| eq_quest_lua::HostAction::MobOp {
        id: u32::from(id),
        op: eq_quest_lua::MobOp::BotCampAll { class_id },
    };
    s.quest_do(camp(2)).await;
    assert!(!s.entity.npcs[&warrior].p_depop, "another class stays");
    assert!(s.entity.npcs[&cleric].p_depop);
    s.quest_do(camp(0)).await;
    assert!(s.entity.npcs[&warrior].p_depop);
}

/// spell_effects.cpp:3920: a bot's buff tic raises EVENT_SPELL_EFFECT_BUFF_TIC_BOT (not the NPC event), and a non-zero answer of the spell's script skips the tic's effects.
#[tokio::test]
async fn a_buff_tic_on_a_bot_raises_the_bot_event_and_can_skip_the_tic() {
    use crate::spell_effects::tests::spell;
    for (script, hp) in [(false, 93), (true, 100)] {
        crate::timer::set_for_test(0);
        let (mut s, id) = server();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let bot = spawned(&mut s, id, 1, "Bota", 1);
        // a player's detrimental spell reaches their own bot only as a GM's (spells.cpp:3915-3924, aggro.cpp:766)
        s.entity.clients.get_mut(&id).unwrap().pp.gm = 1;
        let dot = spell(100, 0, -7, 5, true);
        s.spells.insert_for_test(dot.clone());
        let dir = if script {
            Some(crate::quest_events_raised::scripts(
                &mut s,
                &[(
                    "global/spells/100.lua",
                    "function event_spell_buff_tic(e) return 1 end",
                )],
            ))
        } else {
            None
        };
        {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.max_hp = 100;
            n.current_hp = 100;
        }
        let mob = s.spell_mob(id).unwrap();
        s.land_spell(id, bot, &mob, &dot).await;
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        s.quest_flush().await;
        assert_eq!(s.entity.npcs[&bot].current_hp, hp, "script {script}");
        if let Some(dir) = dir {
            let raised = crate::quest::RAISED_SPELL_EVENTS.with(|v| v.borrow().clone());
            assert!(
                raised.contains(&crate::quest::Event::SpellEffectBuffTicBot)
                    && !raised.contains(&crate::quest::Event::SpellEffectBuffTicNpc),
                "{raised:?}"
            );
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// `Mob:DamageHateListBots` and `Mob:DamageAreaBots` (lua_mob.cpp:2941, 2921) hurt only bots; the NPC filters leave
/// bots out (`Bot::IsNPC` is false, bot.h:326) and the client filter leaves them too.
#[tokio::test]
async fn the_bot_damage_filters_take_only_bots() {
    let (mut s, id) = server();
    let target = spawned(&mut s, id, 1, "Bota", 1);
    let source = spawned(&mut s, id, 2, "Botb", 2);
    {
        let h = &mut s.entity.npcs.get_mut(&source).unwrap().combat.hate;
        h.add(id, 10, 0);
        h.add(target, 10, 0);
    }
    let hp = |s: &Server, m: u16| s.mob_hp(m).unwrap().0;
    let (bot_hp, client_hp) = (hp(&s, target), hp(&s, id));
    let list = |filter| eq_quest_lua::ActOp::DamageHateList {
        damage: 5,
        distance: 0,
        filter,
        percent: false,
    };
    s.quest_act(source, list(2)).await;
    assert_eq!(hp(&s, target), bot_hp, "the NPC filter leaves bots out");
    s.quest_act(source, list(3)).await;
    assert_eq!(hp(&s, target), bot_hp - 5, "the bot filter hits the bot");
    assert_eq!(hp(&s, id), client_hp, "and not the client");
    let area = |filter| eq_quest_lua::HostAction::MobOp {
        id: u32::from(source),
        op: eq_quest_lua::MobOp::DamageArea {
            damage: 5,
            distance: 0,
            filter,
            percent: false,
        },
    };
    s.quest_do(area(2)).await;
    assert_eq!(
        hp(&s, target),
        bot_hp - 5,
        "the NPC area filter leaves bots out"
    );
    s.quest_do(area(3)).await;
    assert_eq!(
        hp(&s, target),
        bot_hp - 10,
        "the bot area filter hits the bot"
    );
    assert_eq!(hp(&s, id), client_hp, "and not the client");
}

/// `Mob::SpellOnTarget` (spells.cpp): a client's beneficial single target spell lands on its bot, as on any mob it is
/// aimed at; a bot is on its owner's side, so the target list keeps it.
#[tokio::test]
async fn a_clients_single_target_buff_lands_on_its_bot() {
    use crate::spell_effects::tests::spell;
    let (mut s, id) = server();
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let bot = spawned(&mut s, id, 1, "Bota", 1);
    let mut buff = spell(4000, 1, 5, 10, false);
    buff.formula.target_type = 5;
    buff.range = 100.0;
    s.spells.insert_for_test(buff.clone());
    assert_eq!(s.spell_target_list(id, bot, &buff), [bot]);
    // and never a target of the owner's detrimental spells (IsAttackAllowed): a single target one, or an area one
    let mut bolt = spell(4001, 0, -5, 0, true);
    bolt.formula.target_type = 5;
    bolt.range = 100.0;
    s.spells.insert_for_test(bolt.clone());
    assert!(s.spell_target_list(id, bot, &bolt).is_empty());
    let mut blast = spell(4002, 0, -5, 0, true);
    blast.formula.target_type = 8;
    blast.range = 100.0;
    blast.aoe_range = 50.0;
    s.spells.insert_for_test(blast.clone());
    assert!(!s.spell_target_list(id, bot, &blast).contains(&bot));
}

/// entity.cpp:3135 `EntityList::Depop` and gm_commands/list.cpp:169: a bot is no NPC of `npc_list`, so a zone depop
/// leaves it (and its pet) where it is, and `#list npcs` does not show it.
#[tokio::test]
async fn a_bot_is_no_npc_of_the_zone_depop_and_the_npc_list() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, gm, npc) = zone_fixture();
    s.entity.clients.get_mut(&gm).unwrap().admin = 255;
    let bot = spawned(&mut s, gm, 1, "Bota", 1);
    s.command_dispatch(gm, b"#list npcs", false).await;
    let listed = said(&mut s, gm).join("|");
    assert!(
        listed.contains(&format!("({npc})")) || listed.contains(&npc.to_string()),
        "{listed}"
    );
    assert!(!listed.contains("Bota"), "{listed}");
    s.zone_depop(false).await;
    assert!(
        s.entity.npcs.get(&npc).is_none_or(|n| n.p_depop),
        "the plain NPC depops"
    );
    assert!(
        s.entity.npcs.get(&bot).is_some_and(|n| !n.p_depop),
        "the bot stays"
    );
}

/// attack.cpp:2752 and :2790, `NPC::Death` of a bot with an owner: the client that killed it gets no experience, and no
/// corpse is left (`!HasOwner()`); the bot is gone (`Bot::Death`).
#[tokio::test]
async fn a_bot_killed_by_a_client_gives_no_experience_and_leaves_no_corpse() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, killer, _npc) = zone_fixture();
    let owner = client(&mut s, "BotOwner", 77, 0);
    let bot = spawned(&mut s, owner, 1, "Bota", 1);
    {
        let n = s.entity.npcs.get_mut(&bot).unwrap();
        n.current_hp = 1;
        n.combat.hate.add(killer, 1, 1);
    }
    let exp0 = { s.entity.clients[&killer].pp.exp };
    let hit = eq_formulas::combat::DamageHitInfo {
        damage_done: 1,
        ..Default::default()
    };
    s.apply_melee_damage(killer, bot, &hit).await;
    assert!(
        s.entity.corpses.is_empty(),
        "{:?}",
        s.entity.corpses.keys().collect::<Vec<_>>()
    );
    assert!(!s.entity.npcs.contains_key(&bot));
    let exp1 = { s.entity.clients[&killer].pp.exp };
    assert_eq!(exp0, exp1);
}

/// gm_commands/depop.cpp:23, npcsay.cpp:22, attack.cpp:22 and the other NPC-only commands: `!target->IsNPC()` rejects a bot
/// as a target, so `#depop` leaves it standing and `#npcsay` says nothing for it; `gm_npc_target` is their one check.
#[tokio::test]
async fn the_npc_only_gm_commands_refuse_a_bot_target() {
    use crate::spell_effects::tests::zone_fixture;
    let (mut s, gm, npc) = zone_fixture();
    s.entity.clients.get_mut(&gm).unwrap().admin = 255;
    let bot = spawned(&mut s, gm, 1, "Bota", 1);
    s.entity.clients.get_mut(&gm).unwrap().combat.target = Some(bot);
    assert!(s.gm_npc_target(gm).is_none());
    s.command_dispatch(gm, b"#depop", false).await;
    s.command_dispatch(gm, b"#npcsay hello", false).await;
    assert!(
        s.entity.npcs.get(&bot).is_some_and(|n| !n.p_depop),
        "the bot stays"
    );
    s.entity.clients.get_mut(&gm).unwrap().combat.target = Some(npc);
    assert!(s.gm_npc_target(gm).is_some());
    s.command_dispatch(gm, b"#depop", false).await;
    assert!(
        s.entity.npcs.get(&npc).is_none_or(|n| n.p_depop),
        "a plain NPC depops"
    );
}

/// client_packet.cpp:5139-5185 `Handle_OP_Consider`: faction, the feigning answer and the "threatening" answer of a hate list are
/// for `t->IsNPC()`; a bot (which is not) always answers faction 1, even when the considering client is on its hate list.
#[tokio::test]
async fn considering_a_bot_answers_faction_one() {
    use crate::spell_effects::tests::zone_fixture;
    use eq_rof2::structs::emu::Consider_Struct;
    let (mut s, me, npc) = zone_fixture();
    let owner = client(&mut s, "BotOwner", 77, 0);
    let bot = spawned(&mut s, owner, 1, "Bota", 1);
    for t in [npc, bot] {
        s.entity.npcs.get_mut(&t).unwrap().combat.hate.add(me, 1, 1);
    }
    let faction_of = |s: &mut Server, target: u16| {
        s.entity.clients.get_mut(&me).unwrap().outbox.clear();
        let mut req: Consider_Struct = eq_rof2::pod::zeroed();
        req.playerid = u32::from(me);
        req.targetid = u32::from(target);
        s.handle_consider(me, eq_rof2::pod::bytes(&req));
        let c = &s.entity.clients[&me];
        let (_, p) = c
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_Consider)
            .expect("an answer");
        u32::from_le_bytes(p[8..12].try_into().unwrap())
    };
    assert_eq!(faction_of(&mut s, bot), 1);
    assert_ne!(
        faction_of(&mut s, npc),
        1,
        "an NPC that hates the client is threatening"
    );
}
