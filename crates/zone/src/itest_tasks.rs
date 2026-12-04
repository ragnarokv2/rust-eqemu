//! Fake-client integration test for the task system.
//! A fake RoF2 client zones in, a task is assigned via a Lua script, the client kills
//! the required NPC, receives the activity update packet and completion reward,
//! and verifies state saved to zz_<pid>_ scratch tables.

use eq_formulas::mob::skill;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;
use tokio::net::{TcpListener, UdpSocket};

use crate::db::Db;
use crate::itest::{BOOT_TABLES, FakeWorld, Scratch, db_pool, server, with_scratch_at};
use crate::itest_client::FakeClient;
use crate::pod;
use crate::serve;
use crate::servertalk::*;
use crate::structs::emu::{ServerConnectInfo, ServerZoneIncomingClient_Struct};

const ZONE_ID: u32 = 2; // qeynos2
const TASK_ID: u32 = 9999;
const NPC_TYPE_ID: u32 = 2001;

#[tokio::test]
async fn task_assigned_via_lua_kill_activity_and_completion_reward() {
    let Some(pool) = db_pool().await else { return };
    let character: Option<(u32, String, u32)> = pool
        .get_conn()
        .await
        .unwrap()
        .query_first(
            "SELECT c.id, c.name, c.account_id FROM character_data c \
             JOIN account a ON a.id = c.account_id \
             WHERE c.deleted_at IS NULL AND c.name <> '' AND a.status < 80 ORDER BY c.id LIMIT 1",
        )
        .await
        .unwrap();
    pool.disconnect().await.ok();
    let Some((id, name, account)) = character else {
        eprintln!("test database has no usable character, skipping task integration");
        return;
    };

    let id_filter = format!("id = {id}");
    let char_filter = format!("char_id = {id}");
    let acct_filter = format!("id = {account}");
    let mut tables = BOOT_TABLES.to_vec();
    tables.extend([
        ("character_data", id_filter.as_str()),
        ("account", acct_filter.as_str()),
        ("guild_members", char_filter.as_str()),
        ("character_bind", id_filter.as_str()),
        ("character_currency", id_filter.as_str()),
        ("character_skills", ""),
        ("character_spells", ""),
        ("character_memmed_spells", ""),
        ("character_languages", id_filter.as_str()),
        ("character_material", id_filter.as_str()),
        ("character_bandolier", ""),
        ("character_potionbelt", ""),
        ("character_leadership_abilities", id_filter.as_str()),
        ("zone_flags", ""),
        ("data_buckets", ""),
        ("trader", ""),
        ("spells_new", ""),
        ("inventory", ""),
        ("sharedbank", ""),
        ("items", ""),
        ("character_item_recast", ""),
        ("character_evolving_items", ""),
        ("inventory_snapshots", ""),
        ("base_data", "level = 1 AND class = 1"),
        ("npc_faction", ""),
        ("faction_list", ""),
        ("faction_list_mod", ""),
        ("faction_values", ""),
        ("skill_caps", ""),
        ("tasks", ""),
        ("task_activities", ""),
        ("character_tasks", ""),
        ("character_activities", ""),
        ("completed_tasks", ""),
        ("character_task_timers", ""),
        ("spawn2", ""),
        ("spawngroup", ""),
        ("spawnentry", ""),
        ("npc_types", ""),
        ("npc_types_tint", ""),
        ("spawn2_disabled", ""),
        ("spawn_conditions", ""),
        ("spawn_condition_values", ""),
        ("spawn_events", ""),
        ("respawn_times", ""),
        ("grid", ""),
        ("grid_entries", ""),
    ]);

    with_scratch_at(Scratch("zz_"), &tables, move |db| async move {
        seed(&db, id).await;
        run(db, id, name, account).await;
    })
    .await;
}

async fn seed(db: &Db, id: u32) {
    let mut conn = db.conn().await.unwrap();
    let character = db.t("character_data");
    let zone = db.t("zone");
    let spawn = db.t("spawn2");
    let group = db.t("spawngroup");
    let entry = db.t("spawnentry");
    let npc = db.t("npc_types");
    let skills = db.t("character_skills");
    let rules = db.t("rule_values");
    let tasks = db.t("tasks");
    let task_activities = db.t("task_activities");

    for statement in [
        format!(
            "UPDATE {zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber = {ZONE_ID}"
        ),
        format!(
            "UPDATE {character} SET level = 1, class = 1, race = 1, gm = 0, exp = 100, e_percent_to_aa = 0, exp_enabled = 1, cur_hp = 200, zone_id = {ZONE_ID}, x = 1, y = 2, z = 3, heading = 0 WHERE id = {id}"
        ),
        format!(
            "UPDATE {rules} SET rule_value = 'true' WHERE rule_name = 'TaskSystem:EnableTaskSystem'"
        ),
        format!(
            "UPDATE {rules} SET rule_value = '100' WHERE rule_name = 'Aggro:ClientAggroCheckIdleInterval'"
        ),
        format!(
            "INSERT INTO {skills} (id, skill_id, value) VALUES ({id}, {}, 100), ({id}, {}, 45)",
            skill::OFFENSE,
            skill::HAND_TO_HAND
        ),
        format!(
            "INSERT INTO {npc} (id, name, level, race, class, hp, mindmg, maxdmg, attack_delay, Accuracy, AGI, npc_faction_id, bodytype, spawn_limit) \
             VALUES ({NPC_TYPE_ID}, 'Task_Wolf', 1, 1, 1, 5, 1, 1, 8, 10000, 1, 0, 1, 1)"
        ),
        format!("INSERT INTO {group} (id, name) VALUES (1, 'Task target group')"),
        format!("INSERT INTO {entry} (spawngroupID, npcID, chance) VALUES (1, {NPC_TYPE_ID}, 100)"),
        format!(
            "INSERT INTO {spawn} (id, spawngroupID, zone, x, y, z, respawntime, variance) \
             VALUES (1, 1, 'qeynos2', 1.1, 4, 3, 60, 0)"
        ),
        format!(
            "INSERT INTO {tasks} (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, reward_method, min_level, max_level, repeatable, enabled, replay_timer_seconds, replay_timer_group) \
             VALUES ({TASK_ID}, 0, 0, 0, 'Slay the Wolf', 'Kill a wolf in North Qeynos', 'Wolf Slayer', '', 500, 250, 0, 0, 100, 1, 1, 3600, 7)"
        ),
        format!(
            "INSERT INTO {task_activities} (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional) \
             VALUES ({TASK_ID}, 0, -1, 0, 2, '{NPC_TYPE_ID}', 0, 1, '{NPC_TYPE_ID}', '', 0)"
        ),
    ] {
        conn.query_drop(statement).await.unwrap();
    }
}

async fn run(db: Db, id: u32, name: String, account: u32) {
    let quest_dir = std::env::temp_dir().join(format!("zz_rusttasks_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&quest_dir);
    let zone_quest_dir = quest_dir.join("qeynos2");
    std::fs::create_dir_all(&zone_quest_dir).unwrap();
    std::fs::create_dir_all(quest_dir.join("global")).unwrap();

    std::fs::write(
        quest_dir.join("global").join("script_init.lua"),
        "function string.findi(s, p) return string.find(string.lower(s), string.lower(p), 1, true) end\n",
    )
    .unwrap();

    std::fs::write(
        zone_quest_dir.join("player.lua"),
        format!(
            r#"
function event_enter_zone(e)
  e.self:AssignTask({TASK_ID})
end
"#
        ),
    )
    .unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mut zone, rx) = server(listener.local_addr().unwrap().port(), db.clone(), vec![]);
    zone.cfg.dir = std::path::PathBuf::from(std::env::var("EQEMU_SERVER_DIR").unwrap());
    zone.cfg.map_dir = "maps".into();
    zone.cfg.quest_dir = quest_dir.to_string_lossy().into_owned();
    zone.rules.set("TaskSystem:EnableTaskSystem", "true");
    zone.rules.set("Combat:UseRevampHandToHand", "false");
    zone.rules.set("Logging:PlayerEventsQSProcess", "false");
    zone.rules
        .set("Character:ExperiencePercentCapPerKill", "-1");

    assert!(zone.startup().await);

    let task_runner = tokio::spawn(serve(zone, rx, ".".into(), 0));
    let mut world = FakeWorld::accept(&listener).await;
    world.frame().await;
    world.expect_any(OP_LS_ZONE_BOOT).await;

    let port = UdpSocket::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();

    let mut connect: ServerConnectInfo = pod::zeroed();
    connect.port = port;
    world.send(OP_SET_CONNECT_INFO, pod::bytes(&connect)).await;

    let mut incoming: ServerZoneIncomingClient_Struct = pod::zeroed();
    incoming.zoneid = ZONE_ID;
    incoming.accid = account;
    incoming.charid = id;
    incoming.lsid = 1000;
    incoming.wid = 50;
    pod::strn0cpy(&mut incoming.charname, name.as_bytes());
    pod::strn0cpy(&mut incoming.lskey, b"lskey");
    world.send(OP_ZONE_INC_CLIENT, pod::bytes(&incoming)).await;

    loop {
        let (op, body) = world.msg().await;
        if op == OP_SET_ZONE && body[2] != 0 {
            break;
        }
    }

    let mut client = FakeClient::connect(port).await;
    client.zone_entry(name.as_bytes());

    let mut myself = 0u32;
    let mut target = 0u32;

    let spawn_id = |b: &[u8]| {
        let off = b.iter().position(|&c| c == 0).unwrap() + 1;
        u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
    };

    loop {
        let (_, (op, body)) = client
            .wait_for_any(&[ops::OP_ZoneEntry, ops::OP_NewZone])
            .await;
        if op == ops::OP_ZoneEntry {
            if body.starts_with(b"Task_Wolf") {
                target = spawn_id(&body);
            } else if body.starts_with(name.as_bytes()) {
                myself = spawn_id(&body);
            }
        } else if op == ops::OP_NewZone {
            break;
        }
    }

    assert_ne!(myself, 0, "myself spawn received");
    assert_ne!(target, 0, "target NPC spawn received");

    client.send(ops::OP_ReqClientSpawn, &[]);
    client.wait_for(ops::OP_WorldObjectsSent).await;
    client.send(ops::OP_WorldObjectsSent, &[]);
    client.wait_for(ops::OP_SpawnAppearance).await;
    client.send(ops::OP_ClientReady, &[]);
    client.pump(300).await;

    // On zone in and ready, event_enter_zone fires and assigns task 9999
    // Wait for OP_TaskDescription
    let mut task_assigned = false;
    let t0 = std::time::Instant::now();
    while !task_assigned && t0.elapsed() < std::time::Duration::from_secs(10) {
        let (_, (op, _body)) = client
            .wait_for_any(&[
                ops::OP_TaskDescription,
                ops::OP_TaskActivity,
                ops::OP_MobHealth,
            ])
            .await;
        if op == ops::OP_TaskDescription {
            task_assigned = true;
        }
    }
    assert!(task_assigned, "client received OP_TaskDescription");

    // Verify row in character_tasks scratch table
    {
        let mut conn = db.conn().await.unwrap();
        let ct_count: Option<i64> = conn
            .query_first(format!(
                "SELECT COUNT(*) FROM {} WHERE charid = {id} AND taskid = {TASK_ID}",
                db.t("character_tasks")
            ))
            .await
            .unwrap();
        assert_eq!(
            ct_count.unwrap_or_default(),
            1,
            "character_tasks has active task"
        );
    }

    // Target the NPC and attack it
    client.send(ops::OP_TargetMouse, &target.to_le_bytes());
    client.pump(100).await;
    client.send(ops::OP_AutoAttack, &[1, 0, 0, 0]);

    // Wait for NPC death and task activity complete
    let mut death_seen = false;
    let mut task_complete_seen = false;
    let t1 = std::time::Instant::now();
    while (!death_seen || !task_complete_seen) && t1.elapsed() < std::time::Duration::from_secs(25)
    {
        let (_, (op, _body)) = client
            .wait_for_any(&[
                ops::OP_Death,
                ops::OP_TaskActivity,
                ops::OP_TaskActivityComplete,
                ops::OP_ExpUpdate,
            ])
            .await;
        if op == ops::OP_Death {
            death_seen = true;
        }
        if op == ops::OP_TaskActivityComplete {
            task_complete_seen = true;
        }
    }

    assert!(death_seen, "NPC died in combat");
    assert!(
        task_complete_seen,
        "client received OP_TaskActivityComplete"
    );

    client.send(ops::OP_AutoAttack, &[0, 0, 0, 0]);

    // Give a brief pump for final save and packets
    client.pump(300).await;

    // Verify zz_<pid>_ scratch tables
    {
        let mut conn = db.conn().await.unwrap();

        // 1. completed_tasks table must have the completed task record
        let comp_count: Option<i64> = conn
            .query_first(format!(
                "SELECT COUNT(*) FROM {} WHERE charid = {id} AND taskid = {TASK_ID}",
                db.t("completed_tasks")
            ))
            .await
            .unwrap();
        assert_eq!(
            comp_count.unwrap_or_default(),
            1,
            "completed_tasks has record for finished task"
        );

        // 1b. the task's replay timer started at its completion (an hour, group 7, type Replay)
        let timer: Option<(i32, i32, i64)> = conn
            .query_first(format!(
                "SELECT timer_type, timer_group, UNIX_TIMESTAMP(expire_time) - UNIX_TIMESTAMP() FROM {} WHERE character_id = {id} AND task_id = {TASK_ID}",
                db.t("character_task_timers")
            ))
            .await
            .unwrap();
        let (kind, group, left) = timer.expect("replay timer row");
        assert_eq!((kind, group), (crate::task_timers::TIMER_REPLAY, 7));
        assert!((3500..=3601).contains(&left), "replay timer left {left}");

        // 2. character_tasks table must no longer have this task
        let active_count: Option<i64> = conn
            .query_first(format!(
                "SELECT COUNT(*) FROM {} WHERE charid = {id} AND taskid = {TASK_ID}",
                db.t("character_tasks")
            ))
            .await
            .unwrap();
        assert_eq!(
            active_count.unwrap_or_default(),
            0,
            "character_tasks removed completed task"
        );

        // 3. character_data exp reward received (initial was 100, kill exp + task exp with level 1 scaling reaches 227)
        let xp: Option<u32> = conn
            .query_first(format!(
                "SELECT exp FROM {} WHERE id = {id}",
                db.t("character_data")
            ))
            .await
            .unwrap();
        assert!(
            xp.unwrap_or_default() >= 220,
            "character received task completion exp reward (exp: {:?})",
            xp
        );
    }

    drop(client);
    task_runner.abort();
    let _ = std::fs::remove_dir_all(&quest_dir);
}
