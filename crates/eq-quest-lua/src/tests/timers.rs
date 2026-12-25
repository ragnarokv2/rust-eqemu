//! Tests: timers and signals.

use super::*;

#[test]
fn timers_fire_repeat_and_stop() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"local n = 0
function event_spawn(e) eq.set_timer("tick", 1000) eq.set_timer("once", 2500) end
function event_timer(e)
  if e.timer == "once" then eq.stop_timer("once") end
  if e.timer == "tick" then n = n + 1 if n == 3 then eq.stop_timer("tick") end end
  e.self:Emote(e.timer .. n)
end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(q.mob_timers(NPC), vec!["tick", "once"]);
    for t in [500, 1000, 2500, 3000, 4000, 9000] {
        h.now.set(t);
        q.process_timers();
    }
    assert_eq!(
        h.calls(),
        vec![
            "emote 7 tick1",
            "emote 7 tick2",
            "emote 7 once2",
            "emote 7 tick3"
        ]
    );
    assert!(q.mob_timers(NPC).is_empty());
    // setting the same name again restarts it instead of adding a second one
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(q.mob_timers(NPC), vec!["tick", "once"]);
    q.stop_mob_timers(NPC);
    assert!(q.mob_timers(NPC).is_empty());
}

/// `eq.set_timer` of a timer that exists starts a new run of `ms` and leaves the period after it alone
/// (`Timer::Start(ms, false)`, questmgr.cpp:593): found by the quest differential (DIFF_QUEST.md), where the C++ timer
/// set to 60 s and then to 700 ms fired once at 700 ms and then every 60 s.
#[test]
fn setting_a_running_timer_again_keeps_the_period_it_had() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_spawn(e) eq.set_timer("t", 60000) eq.set_timer("t", 700) e.self:Emote("d" .. eq.get_timer_duration("t")) end
function event_timer(e) e.self:Emote("fire " .. eq.get_remaining_time("t") .. " " .. eq.get_timer_duration("t")) end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    for t in [500, 700, 1500, 2300, 59_000, 60_800] {
        h.now.set(t);
        q.process_timers();
    }
    assert_eq!(
        h.calls(),
        vec![
            "emote 7 d700",
            "emote 7 fire 60000 60000",
            "emote 7 fire 60000 60000"
        ]
    );
}

#[test]
fn zero_ms_timer_does_not_spin() {
    let d = Dir::new();
    d.put("testzone/Guard-Bob.lua", "function event_spawn(e) eq.set_timer('z', 0) end function event_timer(e) e.self:Emote('z') end");
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.process_timers();
    assert_eq!(h.calls().len(), 1);
}

/// A client's death gives it a new entity id (the corpse keeps the old one). Its timers, the running one
/// and the paused one, go with it: they fire for the new id and none is left on the old one.
#[test]
fn a_clients_timers_follow_it_to_its_new_entity_id() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_enter_zone(e)
  eq.set_timer("run", 100)
  eq.set_timer("held", 100)
  eq.pause_timer("held")
end
function event_say(e) eq.resume_timer("held") end
function event_timer(e) e.self:Message(1, e.timer) end"#,
    );
    let (q, h) = engine(&d);
    q.event_player(Event::EnterZone, CLIENT, "", 0);
    assert_eq!(q.mob_timers(CLIENT), vec!["run"]);
    // an NPC timer on another id is not touched
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) eq.set_timer('npc', 5000) end",
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);

    const NEW: u32 = 9;
    q.rekey_client(CLIENT, NEW);
    assert!(q.mob_timers(CLIENT).is_empty());
    assert_eq!(q.mob_timers(NEW), vec!["run"]);
    assert_eq!(q.mob_timers(NPC), vec!["npc"]);

    h.calls.borrow_mut().clear();
    h.now.set(100);
    q.process_timers();
    assert_eq!(h.calls(), vec!["message 9 1 run"]);

    // the paused one is the new id's too: resumed there, it runs again
    q.event_player(Event::Say, NEW, "go", 0);
    assert_eq!(q.mob_timers(NEW), vec!["run", "held"]);
}

#[test]
fn paused_timers_keep_their_remaining_time() {
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  eq.set_timer("t", 1000)
end
function event_say(e)
  if e.message == "pause" then eq.pause_timer("t") end
  if e.message == "resume" then eq.resume_timer("t") end
  e.self:Say(tostring(eq.is_paused_timer("t")))
end
function event_timer(e) e.self:Say("tick " .. e.timer) end"#,
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    host.now.set(400);
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "pause",
        0,
        &[],
    );
    host.now.set(5000);
    q.process_timers();
    assert_eq!(host.calls(), vec!["say 7 true None"]);
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "resume",
        0,
        &[],
    );
    host.now.set(5500);
    q.process_timers();
    assert_eq!(host.calls().len(), 2, "600 ms were left, not due yet");
    host.now.set(5600);
    q.process_timers();
    assert_eq!(host.calls().last().unwrap(), "say 7 tick t None");
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn zone_object_depop_repop_hotzone_and_instance_timer_are_actions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local z = eq.get_zone()
  z:Depop(true)
  z:Repop()
  z:SetIsHotzone(true)
  z:SetInstanceTimer(90)
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert_eq!(a[0], HostAction::DepopZone { start_timer: true });
    assert_eq!(a[1], HostAction::RepopZone { forced: false });
    assert_eq!(
        a[2],
        HostAction::ZoneSet {
            key: "hotzone",
            value: 1
        }
    );
    assert_eq!(
        a[3],
        HostAction::ZoneSet {
            key: "instance_timer",
            value: 90
        }
    );
}

#[test]
fn spawn_point_position_and_timer() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local s = eq.get_entity_list():GetSpawnByID(9)
  e.self:Say(s:GetX() .. "," .. s:GetY() .. "," .. s:GetZ() .. "," .. s:GetHeading())
  s:SetTimer(5000)
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("1.5,2.5,3.5,90"),
        "{:?}",
        host.calls()
    );
    assert!(host.actions().contains(&HostAction::UpdateSpawnTimer {
        spawn2_id: 9,
        ms: 5000
    }));
}

#[test]
fn mob_timer_methods_pause_resume_and_stop_the_mobs_own_timer() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetTimer("t", 5)
  e.self:PauseTimer("t")
  local a = e.self:IsPausedTimer("t")
  e.self:ResumeTimer("t")
  local b = e.self:IsPausedTimer("t")
  e.self:StopTimer("t")
  e.self:Say(tostring(a) .. " " .. tostring(b))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("true false"));
}

#[test]
fn start_stop_spawn_timers_conditions_quest_say_and_groups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.start(20)
  eq.stop()
  eq.update_spawn_timer(2623, 1000)
  eq.set_time(300, 5, false)
  eq.remove_title(77)
  eq.check_name_filter("Bobby")
  eq.spawn_condition("qeynos2", 0, 3, 1)
  e.self:QuestSay(e.other, "hello", {speak_mode = 2, message_type = 12})
  local g = e.other:GetGroup()
  local m = g:GetMember(1)
  e.self:Say(g:GetID() .. "," .. g:GroupCount() .. "," .. m:GetName() .. "," .. tostring(g:IsGroupMember(e.other)) .. "," .. tostring(g:GetMember(2):GetID()) .. "," .. #e.other:GetRaidOrGroupOrSelf() .. "," .. e.other:GetRaidOrGroupOrSelf(true)[2]:GetID() .. "," .. #e.other:GetInventorySlots() .. "," .. e.other:GetInventorySlots()[35])
  e.self:Say(tostring(e.self:GetGroup()))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            group_id: 9,
            group_members: vec![CLIENT, 4, 0],
            ..Default::default()
        },
    );
    host.add_mob(4, EntKind::Client, "Friend", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    // (GetGroup on an NPC is the luabind "nil value" error: the script stops there)
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::MobOp {
                id: 7,
                op: MobOp::AssignWaypoints(20)
            },
            A::MobOp {
                id: 7,
                op: MobOp::StopWandering
            },
            A::UpdateSpawnTimer {
                spawn2_id: 2623,
                ms: 1000
            },
            A::SetTime {
                hour: 44,
                minute: 5,
                update_world: false
            },
            A::MobOp {
                id: 3,
                op: MobOp::Set {
                    key: "RemoveTitle",
                    args: [77.0, 0.0, 0.0, 0.0]
                }
            },
            A::SpawnCondition {
                zone: "qeynos2".into(),
                instance: 0,
                condition: 3,
                value: 1
            },
            A::QuestSay {
                npc: 7,
                client: 3,
                text: "hello".into(),
                speak_mode: 2,
                journal_mode: 0,
                language: 0,
                msg_type: 12
            },
        ]
    );
    assert!(
        host.calls()[0].contains("9,3,mob4,true,0,2,4,7460,4010"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn stop_all_timers_does_not_hold_the_state_borrow() {
    // it panicked with "RefCell already borrowed" (the zone sweep found it in acrylia)
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  eq.set_timer("a", 1000)
  eq.set_timer("b", 2000)
  eq.stop_all_timers()
  e.self:Say(tostring(eq.has_timer("a")))
end"#,
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.mob_timers(NPC).is_empty());
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let _ = host;
}

#[test]
fn signal_carries_its_wait() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.signal(8, 1, 2500)
  eq.signal(8, 2, -5)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::SignalNpcType {
                npc_type: 8,
                signal: 1,
                wait_ms: 2500
            },
            HostAction::SignalNpcType {
                npc_type: 8,
                signal: 2,
                wait_ms: 0
            },
        ]
    );
}

#[test]
fn timer_start_pause_resume_and_stop_events_reach_the_owner() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_spawn(e)
  e.self:SetTimer("t1", 5)
  e.self:PauseTimer("t1")
  e.self:ResumeTimer("t1")
  e.self:StopTimer("t1")
  e.self:StopTimer("nothing")
end
function event_timer_start(e) e.self:Say("start " .. e.timer .. " " .. e.duration) end
function event_timer_pause(e) e.self:Say("pause " .. e.timer .. " " .. e.duration) end
function event_timer_resume(e) e.self:Say("resume " .. e.timer .. " " .. e.duration) end
function event_timer_stop(e) e.self:Say("stop " .. e.timer) end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls: Vec<String> = h
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("say 7"))
        .collect();
    assert_eq!(calls.len(), 4, "{calls:?}");
    assert_eq!(calls[0], "say 7 start t1 5000 None");
    assert!(calls[1].starts_with("say 7 pause t1 "), "{calls:?}");
    assert!(calls[2].starts_with("say 7 resume t1 "), "{calls:?}");
    // the stop of a timer that is not set raises nothing
    assert_eq!(calls[3], "say 7 stop t1 None");
}

#[test]
fn mob_timer_reads_and_stop_all_timers() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_spawn(e)
  e.self:SetTimer("a", 5)
  e.self:SetTimerMS("b", 750)
  e.self:SetTimer("c", 9)
  e.self:PauseTimer("c")
  local n = e.self:GetTimers()
  local p = e.self:GetPausedTimers()
  e.self:Say("eq " .. #eq.get_timers(e.self) .. eq.get_paused_timers(e.self)[1] .. #eq.get_timers(nil) .. eq.get_timer_duration("b") .. "," .. eq.get_remaining_time("zz") .. "," .. eq.get_encounter() .. "," .. eq.get_spell_resurrection_sickness_check(2000, 2049) .. eq.get_spell_resurrection_sickness_check(1, 2000) .. "," .. eq.get_item_stat(1001, "AC"))
  e.self:Say(tostring(e.self:HasTimer("a")) .. tostring(e.self:HasTimer("zzz")) .. " " .. e.self:GetTimerDurationMS("b") .. " " .. e.self:GetRemainingTimeMS("zzz") .. " " .. #n .. " " .. #p .. " " .. p[1])
  e.self:StopAllTimers()
  e.self:Say(tostring(e.self:HasTimer("a")) .. #e.self:GetTimers())
end
function event_timer_stop(e) e.self:Say("stopped " .. e.timer) end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls: Vec<String> = h
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("say 7"))
        .collect();
    assert_eq!(calls[0], "say 7 eq 2c0750,0,,22,40 None", "{calls:?}");
    assert_eq!(calls[1], "say 7 truefalse 750 0 2 1 c None", "{calls:?}");
    assert_eq!(calls[2], "say 7 stopped a None");
    assert_eq!(calls[3], "say 7 stopped b None");
    assert_eq!(calls[4], "say 7 false0 None");
}

#[test]
fn w4e_zone_timers_fire_the_zone_script_and_report_their_state() {
    let d = Dir::new();
    d.put("testzone/Guard-Bob.lua", r#"function event_say(e)
  local z = eq.get_zone()
  z:SetTimer("a", 1000)
  z:SetTimer("a", 5000)
  z:SetTimer("b", 3000)
  z:PauseTimer("b")
  z:PauseTimer("nope")
  e.self:Say(table.concat(z:GetTimers(), ",") .. "|" .. table.concat(z:GetPausedTimers(), ",") .. "|"
    .. tostring(z:HasTimer("a")) .. tostring(z:IsPausedTimer("b")) .. "|" .. z:GetTimerDuration("a"))
  if e.message == "go" then z:ResumeTimer("b") z:StopTimer("a") end
  if e.message == "all" then z:StopAllTimers() end
end"#);
    d.put("testzone/zone.lua", r#"function event_timer(e) eq.get_zone():SetVariable("t", (eq.get_zone():GetVariable("t") or "") .. e.timer) end
function event_timer_stop(e) eq.get_zone():SetVariable("s", e.timer) end
function event_timer_pause(e) eq.get_zone():SetVariable("p", e.timer) end
function event_timer_start(e) eq.get_zone():SetVariable("st", e.timer) end"#);
    let (q, h) = engine(&d);
    h.add_mob(7, EntKind::Npc, "Guard_Bob00", [0.0; 4]);
    h.add_mob(3, EntKind::Client, "Tester", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the second SetTimer("a") did nothing; b is paused
    assert!(
        h.calls()
            .contains(&"say 7 a||truefalse|1000 None".to_string())
            || h.calls().iter().any(|c| c.starts_with("say 7 a|b|")),
        "{:?}",
        h.calls()
    );
    assert_eq!(h.zvars.borrow().get("p").map(String::as_str), Some("b"));
    assert_eq!(h.zvars.borrow().get("st").map(String::as_str), Some("b"));
    h.now.set(1000);
    q.process_timers();
    assert_eq!(h.zvars.borrow().get("t").map(String::as_str), Some("a"));
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "all", 0, &[]);
    // the script's second pass set a fresh "b" beside the paused one (as upstream: a paused timer is not
    // in the running list); StopAllTimers stopped "a" then "b"
    assert_eq!(h.zvars.borrow().get("s").map(String::as_str), Some("b"));
    h.zvars.borrow_mut().remove("t");
    h.now.set(9000);
    q.process_timers();
    assert_eq!(h.zvars.borrow().get("t"), None);
}
