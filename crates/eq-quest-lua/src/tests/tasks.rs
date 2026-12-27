//! Tests: tasks, expeditions and instances.

use super::*;

#[test]
fn task_lua_bindings() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"
function event_say(e)
    if e.message == "tasks" then
        eq.task_selector({101, 102}, true)
    elseif e.message == "assign" then
        eq.assign_task(101)
    elseif e.message == "client_assign" then
        e.other:AssignTask(103, 7, false)
    elseif e.message == "client_selector" then
        e.other:TaskSelector({201, "x", 202})
        e.other:TaskSelector("not a table")
    end
end
"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "tasks", 0, &[]);
    assert_eq!(h.calls(), vec!["task_selector 3 7 [101, 102] true"]);
    h.calls.borrow_mut().clear();

    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "assign", 0, &[]);
    assert_eq!(h.calls(), vec!["assign_task 3 7 101 false"]);
    h.calls.borrow_mut().clear();

    q.event_npc(
        Event::Say,
        7,
        Some(EntRef::client(3)),
        "client_assign",
        0,
        &[],
    );
    assert_eq!(h.calls(), vec!["assign_task 3 7 103 false"]);
    h.calls.borrow_mut().clear();

    // Client:TaskSelector: the client is its own mob; only the numbers of a table count
    q.event_npc(
        Event::Say,
        7,
        Some(EntRef::client(3)),
        "client_selector",
        0,
        &[],
    );
    assert_eq!(h.calls(), vec!["task_selector 3 3 [201, 202] false"]);
}

#[test]
fn instance_functions_reach_the_host_with_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local id = eq.create_instance("testzone", 1, 3600)
  eq.assign_to_instance(id)
  eq.assign_to_instance_by_char_id(id, 99)
  e.self:Say(tostring(id) .. " " .. tostring(eq.get_instance_id("testzone", 1)) .. " " ..
    tostring(eq.check_instance_by_char_id(id, 99)))
  eq.update_instance_timer(id, 60)
  eq.remove_all_from_instance(id)
  eq.destroy_instance(id)
end"#,
    );
    host.mobs
        .borrow_mut()
        .get_mut(&CLIENT)
        .unwrap()
        .character_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.instance_log.borrow().clone(),
        vec![
            "Create { zone: \"testzone\", version: 1, duration: 3600 }",
            "Assign { instance: 41, character: 555 }",
            "Assign { instance: 41, character: 99 }",
            "IdOf { zone: \"testzone\", character: 555, version: 1 }",
            "CheckByChar { instance: 41, character: 99 }",
            "SetDuration { instance: 41, duration: 60 }",
            "RemoveAll(41)",
            "Destroy(41)",
        ]
    );
    // the id and flags come back as the host answered
    assert_eq!(host.calls(), vec!["say 7 41 41 true None"]);
}

#[test]
fn expedition_objects_read_the_host_and_queue_changes() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local exp = eq.create_expedition("testzone", 0, 3600, "Test Exp", 1, 6)
  e.self:Say(exp:GetName() .. " " .. exp:GetLeaderName() .. " " .. exp:GetMemberCount() .. " " ..
    exp:GetInstanceID() .. " " .. tostring(exp:HasLockout("Boss")) .. " " .. tostring(exp:HasLockout("x")) ..
    " " .. exp:GetSecondsRemaining() .. " " .. tostring(exp:GetMembers().Other) ..
    " " .. tostring(exp:HasMember("other")))
  exp:AddLockout("Boss2", 60)
  exp:SetCompass("testzone", 1, 2, 3)
  exp:SetLocked(true, 2)
  exp:RemoveAllMembers()
  local again = eq.get_expedition_by_char_id(555)
  e.self:Say(tostring(again:GetID()) .. " " .. tostring(not eq.get_expedition_by_char_id(1).valid))
  e.other:MovePCDynamicZone("testzone")
end"#,
    );
    host.mobs
        .borrow_mut()
        .get_mut(&CLIENT)
        .unwrap()
        .character_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec![
            "say 7 Test Exp Tester 2 3 true false 120 556 true None",
            "say 7 9 true None"
        ]
    );
    use crate::DzOpKind::*;
    let acts = host.actions();
    assert!(acts.contains(&HostAction::DzOp {
        dz_id: 9,
        op: AddLockout {
            event: "Boss2".into(),
            seconds: 60
        }
    }));
    assert!(acts.contains(&HostAction::DzOp {
        dz_id: 9,
        op: SetCompass {
            zone: "testzone".into(),
            x: 1.0,
            y: 2.0,
            z: 3.0
        }
    }));
    assert!(acts.contains(&HostAction::DzOp {
        dz_id: 9,
        op: SetLocked(true, 2, 15)
    }));
    assert!(acts.contains(&HostAction::DzOp {
        dz_id: 9,
        op: RemoveAllMembers
    }));
    assert!(acts.contains(&HostAction::MovePcDynamicZone {
        client: CLIENT,
        zone: "testzone".into(),
        version: -1,
        msg_if_invalid: false,
    }));
    assert!(host.exp_log.borrow()[0].starts_with("Create { requester: 3, character_id: 555"));
}

#[test]
fn create_task_dynamic_zone_queues_the_description() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:CreateTaskDynamicZone(77, {
    instance = { zone = "testzone", version = 2 },
    compass = { zone = 4, x = 1, y = 2, z = 3 },
    safereturn = { zone = "qeynos", x = 5, y = 6, z = 7, h = 8 },
    switchid = 9,
  })
  -- no instance table (or no version): nothing happens
  e.other:CreateTaskDynamicZone(78, { switchid = 1 })
  e.other:CreateTaskDynamicZone(79, { instance = { zone = "testzone" } })
  e.other:CreateTaskDynamicZone(80, 5)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let made: Vec<_> = acts
        .iter()
        .filter(|a| matches!(a, HostAction::CreateTaskDynamicZone { .. }))
        .collect();
    assert_eq!(made.len(), 1);
    assert_eq!(
        *made[0],
        HostAction::CreateTaskDynamicZone {
            client: CLIENT,
            task_id: 77,
            zone: "testzone".into(),
            version: 2,
            compass: Some(DzLocArg {
                zone: "4".into(),
                x: 1.0,
                y: 2.0,
                z: 3.0,
                h: 0.0
            }),
            safe_return: Some(DzLocArg {
                zone: "qeynos".into(),
                x: 5.0,
                y: 6.0,
                z: 7.0,
                h: 8.0
            }),
            zone_in: None,
            switch_id: Some(9),
        }
    );
}

#[test]
fn task_state_reads_and_update_task_activity() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(tostring(c:IsTaskActive(5)) .. tostring(c:IsTaskActive(6)) ..
    tostring(c:IsTaskCompleted(9)) .. tostring(c:IsTaskCompleted(5)) ..
    tostring(c:IsTaskActivityActive(5, 1)) .. tostring(c:IsTaskActivityActive(5, 0)) .. tostring(c:IsTaskActivityActive(6, 1)))
  c:UpdateTaskActivity(5, 1, 3)
  c:UpdateTaskActivity(5, -1, 3)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            tasks_active: vec![5],
            task_activities_active: vec![(5, 1)],
            tasks_completed: vec![9],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("truefalsetruefalsetruefalsefalse"),
        "{:?}",
        host.calls()
    );
    assert_eq!(
        host.actions(),
        vec![HostAction::TaskActivity {
            client: 3,
            task_id: 5,
            activity_id: 1,
            count: 3
        }]
    );
}

#[test]
fn initiator_task_checks_and_add_level_based_exp() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.is_task_active(5)) .. tostring(eq.is_task_active(6)) ..
    tostring(eq.is_task_activity_active(5, 1)) .. tostring(eq.is_task_activity_active(5, 2)))
  e.other:AddLevelBasedExp(50, 10, true)
  e.other:AddLevelBasedExp()
  e.self:Say(tostring(e.other:GetPVP()))
  e.other:SetPVP(true)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            tasks_active: vec![5],
            task_activities_active: vec![(5, 1)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("truefalsetruefalse"),
        "{:?}",
        host.calls()
    );
    assert_eq!(
        host.actions(),
        vec![
            HostAction::AddLevelBasedExp {
                client: 3,
                percent: 50,
                max_level: 10,
                ignore_mods: true
            },
            HostAction::AddLevelBasedExp {
                client: 3,
                percent: 100,
                max_level: 0,
                ignore_mods: false
            },
            HostAction::SetPvp {
                client: 3,
                on: true
            }
        ]
    );
}

/// `CompleteTask` answers true for a task that exists, held or not. Before, `eq.complete_task` answered
/// whether the client held it and `client:CompleteTask` answered nil.
#[test]
fn eq_task_calls_act_on_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.fail_task(7)
  eq.reset_task_activity(7, 2)
  eq.enable_task({11, 12})
  eq.disable_task({13})
  eq.enable_task(1, {14})
  e.self:Say(tostring(eq.complete_task(8)) .. eq.is_task_completed(8) .. tostring(eq.is_task_enabled(1)) .. eq.get_task_name(3))
  e.self:Say(tostring(e.other:CompleteTask(8)) .. tostring(e.other:CompleteTask(99)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                id,
                op: crate::MobOp::Set { key, args },
            } => Some((id, key, args[0] as i64, args[1] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            (CLIENT, "FailTask", 7, 0),
            (CLIENT, "ResetTaskActivity", 7, 2),
            (CLIENT, "EnableTask", 11, 0),
            (CLIENT, "EnableTask", 12, 0),
            (CLIENT, "DisableTask", 13, 0),
            (CLIENT, "EnableTask", 14, 0),
            (CLIENT, "CompleteTask", 8, 0),
            (CLIENT, "CompleteTask", 8, 0),
            (CLIENT, "CompleteTask", 99, 0),
        ]
    );
    // task 8 exists and 99 does not; none completed, the fake host answers no enabled flag
    let calls = host.calls().join("|");
    assert!(
        calls.contains("true0false") && calls.contains("truefalse"),
        "{:?}",
        host.calls()
    );
}

/// Task 8 is a completed shared task: `IsTaskCompleted` counts it, `AreTasksCompleted` and
/// `UncompleteTask` do not. Before, both did.
#[test]
fn eq_task_set_calls_and_uncomplete() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.task_set_selector(4, true)
  e.self:Say(eq.first_task_in_set(3) .. "|" .. eq.enabled_task_count(3) .. "|" .. tostring(eq.uncomplete_task(9)) ..
    tostring(eq.uncomplete_task(8)) .. "|" .. eq.are_tasks_completed({9}) .. eq.are_tasks_completed({9, 8}) ..
    eq.are_tasks_completed({}) .. tostring(e.other:AreTasksCompleted({9})) .. "|" .. tostring(e.other:UncompleteTask(9)))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            tasks_completed: vec![9, 8],
            tasks_completed_solo: vec![9],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                id,
                op: crate::MobOp::Set { key, args },
            } => Some((id, key, args[0] as i64, args[1] as i64, args[2] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            (CLIENT, "TaskSetSelector", 4, i64::from(NPC), 1),
            (CLIENT, "UncompleteTask", 9, 0, 0),
            (CLIENT, "UncompleteTask", 8, 0, 0),
            (CLIENT, "UncompleteTask", 9, 0, 0),
        ]
    );
    // the fake host answers none of the set reads: -1 as without the task system
    assert!(
        host.calls()
            .join("|")
            .contains("-1|-1|truefalse|100true|true"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn texture_follow_id_and_expedition_lockout_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:ChangeTexture(3)
  e.self:Say(e.self:GetTexture() .. " " .. e.self:GetHelmTexture() .. " " .. e.self:GetFollowID()
    .. " " .. tostring(e.other:HasExpeditionLockout("Exp", "Boss")))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            texture: 2,
            helmtexture: 5,
            follow_id: 77,
            ..Default::default()
        },
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("2 5 77 false"));
    assert!(matches!(
        host.actions()[0],
        HostAction::MobOp {
            op: MobOp::ChangeTexture(3),
            ..
        }
    ));
}

#[test]
fn expedition_lockout_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:AddExpeditionLockoutDuration("Exp", "Boss", 30, "uu")
  c:RemoveExpeditionLockout("Exp", "Add")
  c:RemoveAllExpeditionLockouts()
  c:RemoveAllExpeditionLockouts("Two")
  eq.add_expedition_lockout_by_char_id(9, "Exp", "Boss", 100, "u")
  eq.add_expedition_lockout_all_clients("Exp", "Boss", 50)
  eq.remove_expedition_lockout_by_char_id(9, "Exp", "Boss")
  eq.remove_all_expedition_lockouts_by_char_id(9)
  eq.remove_all_expedition_lockouts_by_char_id(9, "Two")
  local all, one = c:GetExpeditionLockouts(), c:GetExpeditionLockouts("Exp")
  local by = eq.get_expedition_lockout_by_char_id(9, "Exp", "Boss")
  local many = eq.get_expedition_lockouts_by_char_id(9)
  local ex = eq.get_expedition_lockouts_by_char_id(9, "Two")
  e.self:Say(all.Exp.Boss .. "," .. one.Add .. "," .. c:GetLockoutExpeditionUUID("Exp", "Boss") .. "," ..
    by.remaining .. by.uuid .. "," .. many.Two.X.remaining .. many.Exp.Boss.uuid .. "," .. ex.X.remaining)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let ops: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::DzLockoutOp {
                character,
                kind,
                expedition,
                event,
                seconds,
                uuid,
            } => Some((character, kind, expedition, event, seconds, uuid)),
            _ => None,
        })
        .collect();
    let s = |x: &str| x.to_string();
    assert_eq!(
        ops,
        vec![
            (3, 1, s("Exp"), s("Boss"), 30, s("uu")),
            (3, 2, s("Exp"), s("Add"), 0, s("")),
            (3, 3, s(""), s(""), 0, s("")),
            (3, 3, s("Two"), s(""), 0, s("")),
            (9, 0, s("Exp"), s("Boss"), 100, s("u")),
            (0, 4, s("Exp"), s("Boss"), 50, s("")),
            (9, 2, s("Exp"), s("Boss"), 0, s("")),
            (9, 3, s(""), s(""), 0, s("")),
            (9, 3, s("Two"), s(""), 0, s("")),
        ]
    );
    assert!(
        host.calls()
            .join("|")
            .contains("say 7 300,60,u3,300u9,5u9,5"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn zone_signal_instance_time_and_spawn_timer_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local z = eq.get_zone()
  z:Signal(7)
  z:SetInstanceTimeRemaining(300)
  z:ClearSpawnTimers()
  z:DisableRespawnTimers()
  eq.clear_spawn_timers()
  e.self:Say(z:GetInstanceTimeRemaining())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::ZoneSet { key, value } => Some((key, value)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            ("signal", 7),
            ("instance_time_remaining", 300),
            ("clear_spawn_timers", 0),
            ("disable_respawn_timers", 0),
            ("clear_spawn_timers", 0),
        ]
    );
}

#[test]
fn log_calls_instance_ids_and_spawned_npc_counts() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.log(1, "a") eq.log_combat("b") eq.log_spells("c") eq.debug("d") eq.debug("e", 2)
  local mine, other = eq.get_instance_ids("qeynos2"), eq.get_instance_ids_by_char_id("qeynos2", 5)
  e.self:Say(#mine .. "," .. #other .. "," .. eq.count_spawned_npcs({100, 101}) .. "," .. eq.count_spawned_npcs({}) .. "," ..
    eq.count_spawned_npcs(5))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let d = host.data_log.borrow().join("|");
    assert!(d.contains("instance_ids") && d.contains("qeynos2"), "{d}");
    assert!(host.calls().join("|").contains("debug 1 d|debug 2 e"));
    assert!(
        host.calls().join("|").contains("say 7 0,0,1,0,0"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn objects_spawns_doors_expeditions_and_lockout_checks() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local out = {}
  for o in eq.get_entity_list():GetObjectList().entries do
    table.insert(out, o:GetID() .. ":" .. o:GetDBID() .. ":" .. o:GetItemID() .. ":" .. o:GetModelName() .. ":" ..
      o:GetX() .. ":" .. tostring(o:IsGroundSpawn()))
  end
  local o = eq.get_entity_list():GetObjectByID(20)
  o:SetLocation(5, 6, 7)
  o:SetX(9)
  o:SetHeading(3)
  o:SetModelName("ABC")
  o:SetItemID(55)
  o:SetType(2)
  o:SetIcon(8)
  o:StartDecay()
  o:Close()
  o:Depop()
  o:SetEntityVariable("k", "v")
  local o2 = eq.get_entity_list():GetObjectByID(21)
  o2:SetEntityVariable("k", "w")
  table.insert(out, table.concat(o2:GetEntityVariables(), ",") .. tostring(o2:ClearEntityVariables())
    .. tostring(o2:ClearEntityVariables()) .. #o2:GetEntityVariables())
  local null = eq.get_entity_list():GetObjectByID(99)
  table.insert(out, tostring(null.valid) .. null:GetItemID() .. tostring(eq.get_entity_list():GetObjectByDBID(121).valid))
  local sp = eq.get_entity_list():GetSpawnList().entries
  for s in sp do
    table.insert(out, s:GetID() .. "/" .. s:RespawnTimer() .. "/" .. s:GetVariance() .. "/" .. s:SpawnGroupID()
      .. "/" .. s:CurrentNPCID() .. "/" .. s:GetSpawnCondition() .. "/" .. s:GetKillCount() .. "/" .. tostring(s:Enabled()))
  end
  local s9 = eq.get_entity_list():GetSpawnByID(9)
  s9:SetVariance(11)
  s9:SetRespawnTimer(12)
  s9:SetCurrentNPCID(13)
  s9:SetNPCPointer(e.self)
  local d = eq.get_entity_list():FindDoor(12)
  d:SetLocation(1, 2, 3)
  d:SetX(4)
  d:SetHeading(90)
  d:SetSize(100)
  d:SetIncline(5)
  d:SetDoorName("DOORX")
  d:SetInvertState(1)
  d:SetNoKeyring(1)
  d:SetDisableTimer(true)
  table.insert(out, d:GetDzSwitchID() .. tostring(d:HasDestinationZone()) .. d:GetDestinationZoneName()
    .. tostring(d:IsLDoNDoor()) .. d:GetGuildID() .. d:GetDestinationX())
  local exp = eq.create_expedition("testzone", 0, 3600, "Test Exp", 1, 6)
  exp:RemoveLockout("Boss")
  exp:UpdateLockoutDuration("Boss", 30, true)
  exp:AddLockoutDuration("Boss", -5)
  exp:SetSwitchID(4)
  exp:RemoveCompass()
  local lk = exp:GetLockouts()
  table.insert(out, exp:GetUUID() .. lk.Boss .. "[" .. exp:GetZoneName() .. "]")
  local g = e.other:GetGroup()
  table.insert(out, tostring(g:DoesAnyMemberHaveExpeditionLockout("Exp", "Boss")))
  e.self:Say(table.concat(out, " "))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 55,
            group_id: 4,
            group_members: vec![CLIENT],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().last().cloned().unwrap();
    assert_eq!(
        said,
        concat!(
            "say 7 20:120:1234:IT63_ACTORDEF:1:false 21:121:0:IT63_ACTORDEF:1:true ktruefalse0 false0true ",
            "9/640/30/77/5/2/4/true 10/0/0/0/0/0/0/false 0falsefalse00 u-190[] false None"
        )
    );
    use crate::{DoorOp, HostAction as A, ObjectOp, SpawnOp};
    let acts = host.actions();
    let pos = |x, y, z, h| A::ObjectOp {
        id: 20,
        op: ObjectOp::Pos { x, y, z, h },
    };
    assert_eq!(
        acts.iter()
            .filter(|a| matches!(a, A::ObjectOp { .. }))
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            pos(Some(5.0), Some(6.0), Some(7.0), None),
            pos(Some(9.0), None, None, None),
            pos(None, None, None, Some(3.0)),
            A::ObjectOp {
                id: 20,
                op: ObjectOp::SetModel("ABC".into())
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::SetItemId(55)
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::SetType(2)
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::SetIcon(8)
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::StartDecay
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::Close
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::Depop
            },
        ]
    );
    let sp = |op| A::SpawnOp { spawn2_id: 9, op };
    assert!(acts.contains(&sp(SpawnOp::SetVariance(11))));
    assert!(acts.contains(&sp(SpawnOp::SetRespawnTimer(12))));
    assert!(acts.contains(&sp(SpawnOp::SetCurrentNpcId(13))));
    assert!(acts.contains(&sp(SpawnOp::SetNpcPointer(NPC))));
    let door = |op| A::DoorOp { door_id: 12, op };
    assert!(acts.contains(&door(DoorOp::SetHeading(90.0))));
    assert!(acts.contains(&door(DoorOp::SetPos {
        x: Some(1.0),
        y: Some(2.0),
        z: Some(3.0)
    })));
    assert!(acts.contains(&door(DoorOp::SetSize(100))));
    assert!(acts.contains(&door(DoorOp::SetName("DOORX".into()))));
    assert!(acts.contains(&door(DoorOp::SetDisableTimer(true))));
    use crate::DzOpKind as K;
    let dz = |op| A::DzOp { dz_id: 9, op };
    assert!(acts.contains(&dz(K::RemoveLockout("Boss".into()))));
    assert!(acts.contains(&dz(K::UpdateLockoutDuration {
        event: "Boss".into(),
        seconds: 30,
        members_only: true
    })));
    assert!(acts.contains(&dz(K::AddLockoutDuration {
        event: "Boss".into(),
        seconds: -5,
        members_only: false
    })));
    assert!(acts.contains(&dz(K::SetSwitchId(4))));
    assert_eq!(
        host.evars
            .borrow()
            .get(&(20, "k".to_string()))
            .map(String::as_str),
        Some("v")
    );
}

/// eq.flag_instance_by_group_leader(zone, version): an initiator with no instance of the zone joins the
/// group leader's. Before, the function did not exist.
#[test]
fn flag_instance_by_group_leader_joins_the_leader_instance() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.flag_instance_by_group_leader(2, 1)
  eq.flag_instance_by_raid_leader(2, 1)
end"#,
    );
    host.mobs.borrow_mut().get_mut(&CLIENT).unwrap().group_id = 5;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the client (character 0) has none; the leader "Leader" (character 6 in the fake) has 41; no raid
    assert_eq!(
        *host.instance_log.borrow(),
        vec![
            "IdOf { zone: \"UNKNOWN\", character: 0, version: 1 }",
            "IdOf { zone: \"UNKNOWN\", character: 6, version: 1 }",
            "Assign { instance: 41, character: 0 }",
        ]
    );
}

/// eq.get_dz_task_id() / eq.end_dz_task([send_fail]): 0 with the task system off; end asks the zone.
/// Before, neither function existed.
#[test]
fn dz_task_id_and_end_dz_task() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.get_dz_task_id()))
  eq.end_dz_task()
  eq.end_dz_task(true)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let end = |value| HostAction::ZoneSet {
        key: "end_dz_task",
        value,
    };
    assert_eq!(host.actions(), vec![end(0), end(1)]);
    assert!(
        host.calls().iter().any(|c| c.starts_with("say 7 0")),
        "{:?}",
        host.calls()
    );
}

/// eq.active_speak_task() / eq.active_speak_activity(task): 0 / 0 with the task system off (the C++ returns 0
/// from both then). Before, neither function existed.
#[test]
fn active_speak_task_and_activity_need_the_task_system() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.active_speak_task() .. " " .. eq.active_speak_activity(8))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.starts_with("say 7 0 0")),
        "{:?}",
        host.calls()
    );
}

/// `Client:CreateExpedition(table)` (the form most quests use, e.g. the Plane of Time portal) creates the expedition
/// from `{expedition, instance}` and sets the safe return and zone-in. Before, the table was read as the zone
/// ("0") and the expedition was never created.
#[test]
fn create_expedition_from_a_table() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local dz = e.other:CreateExpedition({
    expedition = { name = "The Prison of the Forsaken", min_players = 1, max_players = 72 },
    instance = { zone = "potimeb", version = 255, duration = 604800 },
    safereturn = { zone = "potimea", x = -37, y = -110, z = 6.08, h = 0.0 },
    zonein = { x = -9, y = -2466, z = -79, h = 3 },
    switchid = 4,
  })
  e.other:CreateExpedition({
    expedition = { name = "Quiet", min_players = 1, max_players = 6, disable_messages = true },
    instance = { zone = 77, version = 0, duration = 60 },
  })
  e.other:CreateExpedition("testzone", 0, 3600, "Quiet2", 1, 6, true)
  e.self:Say(tostring(dz.valid) .. " " .. dz:GetID())
  e.self:Say(tostring(e.other:CreateExpedition({}).valid))
end"#,
    );
    host.mobs
        .borrow_mut()
        .get_mut(&CLIENT)
        .unwrap()
        .character_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls(), vec!["say 7 true 9 None", "say 7 false None"]);
    let log = host.exp_log.borrow().join("\n");
    assert!(
        log.contains("zone: \"potimeb\", version: 255, duration: 604800, name: \"The Prison of the Forsaken\", min_players: 1, max_players: 72"),
        "{log}"
    );
    assert!(
        log.contains("name: \"Quiet\", min_players: 1, max_players: 6, disable_messages: true"),
        "{log}"
    );
    assert!(
        log.contains("name: \"Quiet2\", min_players: 1, max_players: 6, disable_messages: true"),
        "{log}"
    );
    assert!(log.contains("name: \"The Prison of the Forsaken\", min_players: 1, max_players: 72, disable_messages: false"), "{log}");
    use crate::DzOpKind::*;
    let acts = host.actions();
    for op in [
        SetSafeReturn {
            zone: "potimea".into(),
            x: -37.0,
            y: -110.0,
            z: 6.08,
            heading: 0.0,
        },
        SetZoneIn {
            x: -9.0,
            y: -2466.0,
            z: -79.0,
            heading: 3.0,
        },
        SetSwitchId(4),
    ] {
        assert!(
            acts.contains(&HostAction::DzOp { dz_id: 9, op }),
            "{acts:?}"
        );
    }
}

/// Client:CreateExpeditionFromTemplate asks the zone for an expedition from the template; a refusal is a
/// null expedition. Before, the method was missing.
#[test]
fn create_expedition_from_template() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.other:CreateExpeditionFromTemplate(12).null))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("true")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn update_task_activity_with_three_arguments_acts_on_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.update_task_activity(9101, 1, 2)
  eq.update_task_activity(55, 9102, 0, 1)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::TaskActivity {
                client: CLIENT,
                task_id: 9101,
                activity_id: 1,
                count: 2
            },
            A::TaskActivity {
                client: CLIENT,
                task_id: 9102,
                activity_id: 0,
                count: 1
            },
        ]
    );
}

#[test]
fn enable_task_reads_one_table_up_to_the_first_nil_and_forty_entries() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.enable_task({21, 22, nil, 24})
  local many = {}
  for i = 1, 50 do many[i] = 100 + i end
  eq.disable_task(many)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<(&str, i64)> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets.iter().filter(|s| s.0 == "EnableTask").count(),
        2,
        "{sets:?}"
    );
    let disabled: Vec<i64> = sets
        .iter()
        .filter(|s| s.0 == "DisableTask")
        .map(|s| s.1)
        .collect();
    assert_eq!(disabled.len(), 40);
    assert_eq!((disabled[0], disabled[39]), (101, 140));
}
