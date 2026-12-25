//! Tests: script loading, discovery, errors, reloads, registration and the constant tables.

use super::*;

#[test]
fn say_matches_with_findi_from_script_init() {
    let d = Dir::new();
    // like the real quests tree, findi lives in global/script_init.lua, run before any quest
    d.put(
        "global/script_init.lua",
        "function string.findi(s, pat) return string.find(string.lower(s), string.lower(pat), 1, true) end",
    );
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  if e.message:findi("hail") then
    e.self:Say("Greetings, " .. e.other:GetName() .. "! lang=" .. e.language)
    return 5
  end
end"#,
    );
    let (q, host) = engine(&d);
    let r = q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "Hail, Guard",
        2,
        &[],
    );
    assert_eq!(r, 5);
    assert_eq!(host.calls(), vec!["say 7 Greetings, mob3! lang=2 None"]);
    host.calls.borrow_mut().clear();
    assert_eq!(
        q.event_npc(
            Event::Say,
            NPC,
            Some(EntRef::client(CLIENT)),
            "nothing",
            0,
            &[]
        ),
        0
    );
    assert!(host.calls().is_empty());
    assert!(q.errors().is_empty());
}

#[test]
fn discovery_order_matches_get_qi_by_npc_quest() {
    let d = Dir::new();
    let script = |tag: &str| format!("function event_spawn(e) e.self:Emote('{tag}') end");
    // lowest-precedence first; each step must be beaten by the next file we add
    d.put("global/default.lua", &script("global default"));
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(h.calls(), vec!["emote 7 global default"]);

    for (file, tag) in [
        ("testzone/default.lua", "zone default"),
        ("global/Guard-Bob_100.lua", "global id_name"),
        ("global/Guard-Bob.lua", "global name"),
        ("global/100.lua", "global id"),
        ("testzone/Guard-Bob_100.lua", "zone id_name"),
        ("testzone/Guard-Bob.lua", "zone name"),
        ("testzone/100.lua", "zone id"),
        ("testzone/v0/Guard-Bob_100.lua", "v0 id_name"),
        ("testzone/v0/Guard-Bob.lua", "v0 name"),
        ("testzone/v0/100.lua", "v0 id"),
    ] {
        d.put(file, &script(tag));
        let (q, h) = engine(&d);
        q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
        assert_eq!(
            h.calls().first().map(String::as_str),
            Some(format!("emote 7 {tag}").as_str()),
            "after adding {file}"
        );
    }
}

#[test]
fn global_npc_runs_after_local_and_first_nonzero_return_wins() {
    let d = Dir::new();
    d.put(
        "testzone/Bystander.lua",
        "function event_say(e) e.self:Say('local') return 0 end",
    );
    d.put(
        "global/global_npc.lua",
        "function event_say(e) e.self:Say('global') return 9 end",
    );
    let (q, h) = engine(&d);
    assert_eq!(
        q.event_npc(Event::Say, 8, Some(EntRef::client(1)), "x", 0, &[]),
        9
    );
    assert_eq!(h.calls(), vec!["say 8 local None", "say 8 global None"]);
    // an NPC with no file of its own still gets the global script
    h.calls.borrow_mut().clear();
    assert_eq!(
        q.event_npc(Event::Say, NPC, Some(EntRef::client(1)), "x", 0, &[]),
        9
    );
    assert_eq!(h.calls(), vec!["say 7 global None"]);
}

#[test]
fn reload_forgets_scripts_and_state() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "counter = (counter or 0) + 1 function event_spawn(e) e.self:Emote('v1 ' .. counter) end",
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) e.self:Emote('v2 ' .. tostring(counter)) end",
    );
    // not reloaded yet: still the loaded script
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.reload_quests(false);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(
        h.calls(),
        vec!["emote 7 v1 1", "emote 7 v1 1", "emote 7 v2 nil"]
    );
    // an NPC that had no script gets one after a reload (failed-to-load is cached until then)
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 0);
    d.put(
        "testzone/Bystander.lua",
        "function event_say(e) return 4 end",
    );
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 0);
    q.reload_quests(true);
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 4);
}

#[test]
fn lua_errors_are_logged_not_fatal() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_say(e) error('boom') end function event_spawn(e) e.self:Nope() end",
    );
    d.put("testzone/Bystander.lua", "this is not lua");
    d.put(
        "global/global_npc.lua",
        "function event_say(e) return 3 end",
    );
    d.put("global/script_init.lua", "error('init failed')");
    let (q, h) = engine(&d);
    // script_init error is recorded at load, the engine still works
    assert_eq!(q.errors().len(), 1);
    // runtime error: event returns 0 from the local script, the global one still answers
    assert_eq!(
        q.event_npc(Event::Say, NPC, Some(EntRef::client(1)), "x", 0, &[]),
        3
    );
    assert_eq!(q.event_npc(Event::Spawn, NPC, None, "", 0, &[]), 0);
    // syntax error: script never becomes loaded, so it has no subs
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 3);
    assert!(!q.has_npc_sub(200, Event::Say));
    let errs = q.errors();
    assert_eq!(errs.len(), 4, "{errs:?}");
    assert!(errs[1].contains("boom"));
    assert!(errs[2].contains("Nope"));
    assert_eq!(h.log.borrow().len(), 4);
    // the running-quest stack is balanced after errors: timers outside an event have no owner
    q.0.set_timer("t", 5, None);
    assert!(q.0.st.borrow().timers.is_empty());
}

#[test]
fn error_list_is_capped_at_30() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_say(e) error('x' .. e.message) end",
    );
    let (q, _) = engine(&d);
    for i in 0..40 {
        q.event_npc(
            Event::Say,
            NPC,
            Some(EntRef::client(1)),
            &i.to_string(),
            0,
            &[],
        );
    }
    let errs = q.errors();
    assert_eq!(errs.len(), 30);
    assert!(errs[0].contains("x10") && errs[29].contains("x39"));
}

/// quest_interface.h:377: the list keeps `World:MaximumQuestErrors` errors. Before, always 30.
#[test]
fn error_list_is_capped_by_the_rule() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_say(e) error('x') end",
    );
    let (q, h) = engine(&d);
    h.rules
        .borrow_mut()
        .insert("World:MaximumQuestErrors".into(), "3".into());
    for _ in 0..5 {
        q.event_npc(Event::Say, NPC, Some(EntRef::client(1)), "", 0, &[]);
    }
    assert_eq!(q.errors().len(), 3);
}

#[test]
fn player_scripts_and_client_bindings() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_enter_zone(e)
  e.self:Message(15, "Welcome, level " .. e.self:GetLevel())
  e.self:AddEXP(250)
  e.self:SummonItem(1001)
  e.self:SummonItem(1002, 5, 7)
  e.self:SummonItem(1003, -1)
  eq.set_timer("pt", 100)
  return 2
end
function event_timer(e) e.self:Message(1, e.timer) end
function event_say(e) e.self:AddEXP(1) end"#,
    );
    d.put(
        "global/global_player.lua",
        "function event_enter_zone(e) e.self:Message(2, 'global') return 8 end",
    );
    let (q, h) = engine(&d);
    assert_eq!(q.event_player(Event::EnterZone, CLIENT, "", 0), 2);
    assert_eq!(
        h.calls(),
        vec![
            "message 3 15 Welcome, level 50",
            "exp 3 250",
            "summon 3 1001 -1 [0, 0, 0, 0, 0]",
            "summon 3 1002 5 [7, 0, 0, 0, 0]",
            "summon 3 1003 -1 [0, 0, 0, 0, 0]",
            "message 3 2 global",
        ]
    );
    h.calls.borrow_mut().clear();
    h.now.set(100);
    q.process_timers();
    assert_eq!(h.calls(), vec!["message 3 1 pt"]);
    // Client-only methods on an NPC are the luabind "nil value" error, logged
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) e.self:AddEXP(5) end",
    );
    q.reload_quests(false);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().iter().any(|e| e.contains("AddEXP")));
}

#[test]
fn player_script_is_looked_up_again_until_it_exists() {
    let d = Dir::new();
    let (q, h) = engine(&d);
    assert_eq!(q.event_player(Event::EnterZone, CLIENT, "", 0), 0);
    d.put(
        "testzone/player_v0.lua",
        "function event_enter_zone(e) e.self:Message(1, 'late') end",
    );
    q.event_player(Event::EnterZone, CLIENT, "", 0);
    assert_eq!(h.calls(), vec!["message 3 1 late"]);
}

#[test]
fn encounters_load_register_and_unload() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) eq.load_encounter_with_data('boss', 'hello') end function event_say(e) eq.unload_encounter('boss') end",
    );
    d.put(
        "global/encounters/boss.lua",
        r#"function event_encounter_load(e)
  eq.register_npc_event(Event.say, 100, function(ev) ev.self:Emote("enc say " .. ev.message) return 6 end)
  eq.register_npc_event(Event.spawn, -1, function(ev) ev.self:Emote("enc spawn") end)
  eq.register_player_event(Event.enter_zone, function(ev) ev.self:Message(9, "enc zone") end)
  eq.set_timer("enc", 50)
  eq.stop_timer("never")
  e.self_data = e.name .. ":" .. e.data
  if e.data ~= "hello" then error("no data") end
end
function event_timer(e) eq.stop_timer("enc") end
function event_encounter_unload(e) eq.register_player_event(Event.say, function() end) end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // registered handlers run after the local script: npc id -1 covers every NPC, including the one
    // whose own spawn script just loaded the encounter
    q.event_npc(Event::Spawn, 8, None, "", 0, &[]);
    assert_eq!(h.calls(), vec!["emote 7 enc spawn", "emote 8 enc spawn"]);
    h.calls.borrow_mut().clear();
    // say: the script's own event_say unloads the encounter, but registered handlers were already
    // snapshotted by the dispatch order (local first, then registered) -> registrations are gone
    assert_eq!(
        q.event_npc(Event::Say, NPC, Some(EntRef::client(1)), "hi", 0, &[]),
        0
    );
    assert!(h.calls().is_empty());
    // reload: encounters and their registrations are gone; load again and check the say handler
    q.reload_quests(false);
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) eq.load_encounter_with_data('boss', 'hello') end",
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    h.calls.borrow_mut().clear();
    assert_eq!(
        q.event_npc(Event::Say, NPC, Some(EntRef::client(1)), "hi", 0, &[]),
        6
    );
    assert_eq!(h.calls(), vec!["emote 7 enc say hi"]);
    assert_eq!(q.event_player(Event::EnterZone, CLIENT, "", 0), 0);
    assert_eq!(h.calls().last().unwrap(), "message 3 9 enc zone");
    // the encounter's timer fires into the encounter and stops itself
    h.now.set(60);
    q.process_timers();
    assert!(q.0.st.borrow().timers.is_empty());
    q.unload_encounter("boss", None);
    assert_eq!(q.event_player(Event::EnterZone, CLIENT, "", 0), 0);
}

/// lua_general.cpp:208-291: a handler that is not a function registers nothing and the script goes on. Before,
/// "register_npc_event: no matching overload" stopped the encounter's load there.
#[test]
fn registering_a_nil_handler_does_nothing() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) eq.load_encounter('boss') end",
    );
    d.put(
        "global/encounters/boss.lua",
        r#"function event_encounter_load(e)
  eq.register_npc_event(Event.say, 100, nil)
  eq.register_npc_event('boss', Event.say, 100, nil)
  eq.register_item_event(Event.say, 100, nil)
  eq.register_spell_event(Event.say, 100, nil)
  eq.register_player_event(Event.enter_zone, nil)
  eq.register_player_event('boss', Event.enter_zone, 'not a function')
  eq.register_npc_event(Event.spawn, -1, function(ev) ev.self:Emote("still here") end)
end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.event_npc(Event::Spawn, 8, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(h.calls().contains(&"emote 8 still here".to_string()));
    // a handler left out altogether is still no overload
    for call in [
        "eq.register_npc_event('boss', Event.say, 100)",
        "eq.register_player_event('boss', Event.say)",
    ] {
        d.put(
            "global/encounters/boss.lua",
            &format!("function event_encounter_load(e) {call} end"),
        );
        q.reload_quests(false);
        q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
        assert!(
            q.errors()
                .iter()
                .any(|e| e.contains("no matching overload")),
            "{call}: {:?}",
            q.errors()
        );
    }
}

/// lua_general.cpp's register_*_event take any object as the handler and skip one that is not a
/// function; the ids are `int` and the name is `std::string`, so nil there matches no overload.
/// Before, a nil handler raised and a nil id registered for id 0.
#[test]
fn register_event_skips_a_handler_that_is_not_a_function() {
    let (q, _host, _d) = setup(
        r#"function event_say(e)
  eq.register_npc_event(Event.say, 100, nil)
  eq.register_npc_event("x", Event.say, 100, nil)
  eq.register_item_event(Event.item_click, 5, 7)
  eq.register_spell_event("x", Event.spell_effect, 5, "no")
  eq.register_player_event(Event.enter_zone, nil)
  eq.register_player_event("x", Event.enter_zone, nil)
  for _, f in ipairs({
    function() eq.register_npc_event(nil, 100, print) end,
    function() eq.register_npc_event(Event.say, nil, print) end,
    function() eq.register_npc_event(nil, Event.say, 100, print) end,
    function() eq.register_player_event(nil, print) end,
    function() eq.unregister_npc_event(Event.say, nil) end,
    function() eq.unregister_player_event(nil) end,
  }) do
    assert(not pcall(f))
  end
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

/// The `luabind::constructor`s of the lua_*.cpp classes: `Spell(id)`, `Item(id)` and
/// `ItemInst(id[, charges])` make the object, the empty forms a null one. Before, only `Client()`,
/// `NPC()`, `Mob()`, `Entity()`, `Merc()`, `Corpse()`, `Packet` and `Database` could be called.
#[test]
fn class_constructors_match_upstream() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  assert(Spell(2000).valid and Spell(2000):ID() == 2000 and Spell(2000):Name() == "Smite")
  assert(Spell(1).null and Spell(-1).null and Spell().null)
  assert(Item(1001):valid() and Item(1001):Name() == "Item1001" and Item():null())
  local i = ItemInst(1001, 3)
  assert(i.valid and i:GetID() == 1001 and i:GetCharges() == 3 and i:GetName() == "Item1001")
  assert(ItemInst(1001):GetCharges() == 0 and ItemInst().null and ItemInst(0).null)
  assert(Bot().null and Group():GroupCount() == 0 and Raid():RaidCount() == 0)
  assert(Buff().null and Object().null and Door().null and Spawn().null)
  assert(StatBonuses().null and Expedition().null and Inventory().null)
  function Door:Hi() return "hi" end
  assert(Door():Hi() == "hi")
  e.self:Say("ok")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("ok"), "{:?}", host.calls());
}

#[test]
fn zone_controller_script_name() {
    let d = Dir::new();
    d.put(
        "testzone/zone_controller.lua",
        "function event_spawn(e) end",
    );
    let (q, _) = engine(&d);
    // npc type 10 has no npc_types row in the fake host; upstream still looks for zone_controller.lua
    assert!(q.0.find_npc_script(10).is_some());
    assert!(q.0.find_npc_script(11).is_none());
}

#[test]
fn event_ids_match_upstream_enum() {
    // event_codes.h QuestEventID, counted from EVENT_SAY = 0
    let want = [
        (0, "event_say"),
        (1, "event_trade"),
        (2, "event_death"),
        (3, "event_spawn"),
        (4, "event_attack"),
        (5, "event_combat"),
        (6, "event_aggro"),
        (7, "event_slay"),
        (8, "event_npc_slay"),
        (9, "event_waypoint_arrive"),
        (10, "event_waypoint_depart"),
        (11, "event_timer"),
        (12, "event_signal"),
        (13, "event_hp"),
        (14, "event_enter"),
        (15, "event_exit"),
        (16, "event_enter_zone"),
        (17, "event_click_door"),
        (18, "event_loot"),
        (19, "event_zone"),
        (20, "event_level_up"),
        (21, "event_killed_merit"),
        (22, "event_cast_on"),
        (23, "event_task_accepted"),
        (24, "event_task_stage_complete"),
        (25, "event_task_update"),
        (26, "event_task_complete"),
        (27, "event_task_fail"),
        (60, "event_duel_win"),
        (61, "event_duel_lose"),
        (32, "event_proximity_say"),
        (62, "event_encounter_load"),
        (63, "event_encounter_unload"),
        (78, "event_death_complete"),
        (87, "event_test_buff"),
        (103, "event_task_before_update"),
        (104, "event_aa_buy"),
        (105, "event_aa_gain"),
        (106, "event_aa_exp_gain"),
        (142, "event_aa_loss"),
        (30, "event_popup_response"),
        (31, "event_environmental_damage"),
        (102, "event_inspect"),
        (129, "event_ldon_points_gain"),
        (130, "event_ldon_points_loss"),
        (80, "event_tick"),
        (39, "event_spell_effect"),
        (40, "event_spell_effect"),
        (41, "event_spell_buff_tic"),
        (42, "event_spell_buff_tic"),
        (43, "event_spell_fade"),
    ];
    let ids: Vec<(i32, &str)> = Event::ALL.iter().map(|e| (e.id(), e.lua_name())).collect();
    // the first entries are the events dispatched first; the rest of upstream's table follows
    assert_eq!(ids[..want.len()], want[..]);
    assert_eq!(ids.len(), 150);
    let mut uniq: Vec<i32> = ids.iter().map(|x| x.0).collect();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), 150);
    assert_eq!(Event::from_id(11), Some(Event::Timer));
    assert_eq!(Event::from_id(200), None);
}

#[test]
fn class_tables_are_global_and_extend_the_objects() {
    // upstream exposes Client / Mob / NPC ... as globals that modules extend (client_ext.lua)
    let (q, host, _d) = setup(
        r#"function Mob:Twice() return self:GetID() * 2 end
function Client:Hello() return "hi " .. self:GetName() end
function NPC:Tag() return "npc" .. self:Twice() end
function event_say(e)
  e.self:Say(e.other:Hello() .. " " .. e.other:Twice() .. " " .. e.self:Tag())
  e.self:Say(tostring(e.self.Hello) .. " " .. tostring(Spell ~= nil and ItemInst ~= nil and EntityList ~= nil))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(
        host.calls(),
        vec!["say 7 hi mob3 6 npc14 None", "say 7 nil true None"]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn the_constant_tables_exist_like_upstream() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(MT.Yellow .. " " .. MT.NPCQuestSay .. " " .. MT.SayEcho .. " " .. Class.ROGUE .. " " ..
    Slot.Primary .. " " .. Slot.Cursor .. " " .. Faction.Apprehensive .. " " .. Appearance.Dead .. " " ..
    Zone.qeynos .. " " .. Skill.Brewing .. " " .. Language.Elvish .. " " .. BT.Undead)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // MT 15/10/307, Class 9, Slot 13/33, Faction 6, Appearance 3, Zone 1, Skill 65, Language 3, BT 3
    assert_eq!(
        host.calls(),
        vec!["say 7 15 10 307 9 13 33 6 3 1 65 3 3 None"]
    );
}

#[test]
fn constant_table_helpers_of_the_eq_table() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({eq.get_class_bitmask(3), eq.get_class_bitmask(17), eq.get_race_bitmask(128),
    eq.get_race_bitmask(330), eq.get_race_bitmask(77), eq.get_deity_bitmask(211), eq.get_deity_bitmask(5),
    eq.get_deity_name(207), eq.get_gender_name(1), eq.get_gender_name(9), eq.get_consider_level_name(5),
    eq.get_consider_level_name(0), eq.get_environmental_damage_name(252)}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains(
            "4,0,4096,16384,0,2048,4294967295,Karana,Female,Unknown,Indifferently,,Falling"
        ),
        "{:?}",
        host.calls()
    );
}

#[test]
fn constant_tables_of_exp_source_inventory_where_and_lock_messages() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local d = eq.get_entity_list():FindDoor(12)
  e.self:Say(tostring(eq.get_entity_list().valid) .. tostring(eq.get_entity_list().null) .. tostring(d.valid) ..
    tostring(eq.get_entity_list():FindDoor(999).null))
  e.self:Say(table.concat({ExpSource.Quest, ExpSource.Sacrifice, ExpSource.Task, InventoryWhere.Personal,
    InventoryWhere.Cursor, ExpeditionLockMessage.None, ExpeditionLockMessage.Begin, Event.aa_gained,
    Event.aa_exp_gained, Event.read, Event.aa_gain}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let want = format!(
        "0,7,6,2,32,0,2,{},{},{},{}",
        Event::AaGain.id(),
        Event::AaExpGain.id(),
        Event::ReadItem.id(),
        Event::AaGain.id()
    );
    assert!(host.calls().join("|").contains(&want), "{:?}", host.calls());
    assert!(
        host.calls().join("|").contains("truefalsetruetrue"),
        "{:?}",
        host.calls()
    );
}

/// Lua mods (`LuaMod`): the mods of `mods/load_order.txt` load in order; each one that defines a hook runs,
/// seeing the hit table the one before it left; the ignore flags add up and the last return value wins. The
/// newer hooks read `ignore_default` / `return_value`. Reloading the quests loads them again.
#[test]
fn lua_mods_run_their_hooks_in_load_order() {
    let (q, host, d) = setup("");
    d.put("mods/load_order.txt", "first.lua\r\nsecond.lua extra\n");
    d.put(
        "mods/first.lua",
        r#"function MeleeMitigation(e)
  e.hit.damage_done = e.hit.damage_done * 2
  e.self:Say("mitigating " .. e.other:GetName())
  return { IgnoreDefault = true, hit = e.hit }
end
function SetEXP(e) return { return_value = e.set_exp + 1, ignore_default = false } end"#,
    );
    d.put(
        "mods/second.lua",
        r#"function MeleeMitigation(e)
  e.hit.damage_done = e.hit.damage_done + 1
  return { IgnoreDefault = false, hit = e.hit }
end
function IsImmuneToSpell(e) return { ignore_default = true, return_value = e.spell_id == 13 } end"#,
    );
    q.set_mods_dir(Some(d.0.join("mods")));
    assert_eq!(
        q.mod_hooks(),
        vec!["MeleeMitigation", "IsImmuneToSpell", "SetEXP"]
    );
    let out = q.mod_hook(
        "MeleeMitigation",
        &[
            ("self", ModVal::Mob(EntRef::npc(7))),
            ("other", ModVal::Mob(EntRef::client(3))),
            (
                "hit",
                ModVal::Table(vec![("damage_done".into(), 10.0), ("skill".into(), 1.0)]),
            ),
        ],
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(out.ignore_default);
    assert_eq!(out.field("hit", "damage_done"), Some(21.0));
    assert_eq!(out.field("hit", "skill"), Some(1.0));
    assert!(
        host.calls().iter().any(|c| c.contains("say 7 mitigating ")),
        "{:?}",
        host.calls()
    );
    let out = q.mod_hook("SetEXP", &[("set_exp", ModVal::Num(41.0))]);
    assert_eq!((out.ignore_default, out.num()), (false, Some(42.0)));
    let out = q.mod_hook("IsImmuneToSpell", &[("spell_id", ModVal::Num(13.0))]);
    assert_eq!((out.ignore_default, out.flag()), (true, Some(true)));
    // a hook no mod defines changes nothing
    assert_eq!(q.mod_hook("HealDamage", &[]), ModOut::default());
    q.reload_quests(false);
    assert_eq!(q.mod_hooks().len(), 3);
}

#[test]
fn spell_scripts_discovery_fields_returns_and_encounters() {
    let d = Dir::new();
    // the zone's spells dir wins over global; default.lua answers for any other spell
    d.put(
        "testzone/spells/2000.lua",
        r#"function event_spell_effect(e)
  e.target:Message(1, table.concat({tostring(e.self.valid), e.self:ID(), e.spell_id, e.caster_id,
    e.tics_remaining, e.caster_level, e.buff_slot, e.spell:ID(), tostring(e.target:IsClient())}, " "))
  return 1
end
function event_spell_fade(e) e.target:Message(2, "fade " .. e.buff_slot) end"#,
    );
    d.put(
        "global/spells/2000.lua",
        "function event_spell_effect(e) e.target:Message(9, 'global') end",
    );
    d.put(
        "global/spells/default.lua",
        "function event_spell_buff_tic(e) e.target:Message(3, 'tic ' .. e.spell_id .. ' ' .. tostring(e.self.valid)) end",
    );
    d.put(
        "global/encounters/watch.lua",
        r#"function event_encounter_load(e)
  eq.register_spell_event(Event.spell_effect, -1, function(ev) ev.target:Message(4, "enc " .. ev.spell_id) return 6 end)
end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    assert_eq!(
        (
            Event::SpellEffectNpc.lua_event(),
            Event::SpellEffectClient.lua_event()
        ),
        (Event::SpellEffectClient, Event::SpellEffectClient)
    );
    assert!(q.spell_has_sub(2000, Event::SpellEffectClient));
    assert!(q.spell_has_sub(2000, Event::SpellEffectNpc));
    assert!(!q.spell_has_sub(2000, Event::SpellEffectBuffTicClient));
    assert!(
        q.spell_has_sub(77, Event::SpellEffectBuffTicNpc),
        "default.lua"
    );
    assert!(!q.spell_has_sub(77, Event::SpellFade));
    let r = q.event_spell(
        Event::SpellEffectClient,
        Some(EntRef::client(CLIENT)),
        2000,
        "9 12 45 3",
    );
    assert_eq!(r, 1);
    assert_eq!(
        host.calls(),
        vec!["message 3 1 true 2000 2000 9 12 45 3 2000 true"]
    );
    host.calls.borrow_mut().clear();
    // an NPC target, a non-buff landing (slot -2), a missing caster
    q.event_spell(
        Event::SpellEffectNpc,
        Some(EntRef::npc(NPC)),
        2000,
        "0 0 0 -2",
    );
    q.event_spell(Event::SpellFade, Some(EntRef::npc(NPC)), 2000, "9 0 45 4");
    q.event_spell(
        Event::SpellEffectBuffTicClient,
        Some(EntRef::client(CLIENT)),
        77,
        "9 3 45 1",
    );
    assert_eq!(
        host.calls(),
        vec![
            "message 7 1 true 2000 2000 0 0 0 -2 2000 false",
            "message 7 2 fade 4",
            "message 3 3 tic 77 false",
        ]
    );
    host.calls.borrow_mut().clear();
    // an encounter handler for spell -1 runs first; the script's non-zero return still wins
    q.load_encounter("watch", None);
    assert!(q.spell_has_sub(55, Event::SpellEffectClient));
    assert!(
        !q.spell_has_sub(55, Event::SpellEffectNpc),
        "HasEncounterSub compares the raw event id"
    );
    assert_eq!(
        q.event_spell(
            Event::SpellEffectClient,
            Some(EntRef::client(CLIENT)),
            55,
            ""
        ),
        6
    );
    assert_eq!(
        q.event_spell(
            Event::SpellEffectClient,
            Some(EntRef::client(CLIENT)),
            2000,
            ""
        ),
        1
    );
    assert_eq!(
        host.calls(),
        vec![
            "message 3 4 enc 55",
            "message 3 4 enc 2000",
            "message 3 1 true 2000 2000 0 0 0 0 2000 true",
        ]
    );
}

// ---- the downstream Lua extension -----------------------------------------------------------------

#[test]
fn lua_extension_adds_eq_functions_and_class_methods() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  eq.ext_double(21)
  e.other:ExtMark("a", "b")
  e.self:Say(tostring(eq.ext_sum(2, 3)))
end"#,
    );
    let host = Rc::new(Fake::default());
    host.add_mob(7, EntKind::Npc, "Guard_Bob00", [0.0; 4]);
    host.add_mob(3, EntKind::Client, "Tester", [0.0; 4]);
    let ext: LuaExtension = std::sync::Arc::new(|lua, host| {
        let eq: Table = lua.globals().get("eq").unwrap();
        let h = host.clone();
        eq.set(
            "ext_double",
            lua.create_function(move |_, n: i64| {
                h.act(HostAction::Custom {
                    name: "double".into(),
                    id: 0,
                    args: vec![(n * 2).to_string()],
                });
                Ok(())
            })
            .unwrap(),
        )
        .unwrap();
        eq.set(
            "ext_sum",
            lua.create_function(|_, (a, b): (i64, i64)| Ok(a + b))
                .unwrap(),
        )
        .unwrap();
        let client: Table = lua.globals().get("Client").unwrap();
        let h = host.clone();
        client
            .set(
                "ExtMark",
                lua.create_function(move |_, (me, a, b): (mlua::AnyUserData, String, String)| {
                    let id = entity_ref(&me).map_or(0, |r| r.id);
                    h.act(HostAction::Custom {
                        name: "mark".into(),
                        id,
                        args: vec![a, b],
                    });
                    Ok(())
                })
                .unwrap(),
            )
            .unwrap();
    });
    let q = QuestEngine::with_extension(
        host.clone(),
        QuestPaths {
            quest_dirs: vec![d.0.clone()],
            lua_module_dirs: vec![],
        },
        Some(ext),
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::Custom {
                name: "double".into(),
                id: 0,
                args: vec!["42".into()]
            },
            HostAction::Custom {
                name: "mark".into(),
                id: CLIENT,
                args: vec!["a".into(), "b".into()]
            },
        ]
    );
    assert_eq!(host.calls(), vec!["say 7 5 None"]);
    // a reloaded state gets the extension again
    q.reload_quests(false);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn class_constructors_make_null_objects_and_set_ooc_regen_exists() {
    let (q, host, _d) = setup(
        r#"local c = Client()
function event_say(e)
  e.self:SetOOCRegen(5)
  e.self:Say(tostring(c:IsClient()) .. tostring(NPC().valid))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let set = host.actions().iter().any(|a| {
        matches!(a, HostAction::MobOp { op: crate::MobOp::Set { key: "SetOOCRegen", args }, .. } if args[0] == 5.0)
    });
    assert!(set, "{:?}", host.actions());
    assert!(host.calls()[0].contains("false"), "{:?}", host.calls());
}

#[test]
fn reload_file_swaps_one_script_and_keeps_the_rest() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "n = (n or 0) + 1 function event_spawn(e) e.self:Emote('v1 ' .. n) end function event_timer(e) e.self:Emote('t ' .. n) end",
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) e.self:Emote('v2') end",
    );
    assert!(
        q.reload_file(&d.0.join("testzone/Guard-Bob.lua"))
            .is_empty()
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(h.calls(), vec!["emote 7 v1 1", "emote 7 v2"]);
    // a broken edit keeps the running version and reports the error
    d.put("testzone/Guard-Bob.lua", "this is not lua");
    let errs = q.reload_file(&d.0.join("testzone/Guard-Bob.lua"));
    assert_eq!(errs.len(), 1);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(h.calls().last().unwrap(), "emote 7 v2");
    // an NPC that had no script picks up a new file
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 0);
    d.put(
        "testzone/Bystander.lua",
        "function event_say(e) return 4 end",
    );
    q.reload_file(&d.0.join("testzone/Bystander.lua"));
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 4);
}

#[test]
fn a_hundred_reloads_do_not_grow_the_lua_state_and_a_broken_script_is_an_error_not_a_crash() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) eq.set_timer('t', 1000) end function event_timer(e) e.self:Emote('t') end",
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.reload_quests(false);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    let file = d.0.join("testzone/Guard-Bob.lua");
    let base = q.0.lua().used_memory();
    for i in 0..100 {
        if i % 2 == 0 {
            q.reload_quests(false);
        } else {
            q.reload_file(&file);
        }
        q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    }
    assert!(
        q.0.lua().used_memory() < base * 2,
        "{} -> {}",
        base,
        q.0.lua().used_memory()
    );
    // set_timer with the same name replaces it: the timer is not duplicated by reloads
    assert_eq!(q.mob_timers(NPC), vec!["t"]);
    h.now.set(1000);
    h.calls.borrow_mut().clear();
    q.process_timers();
    assert_eq!(h.calls().len(), 1);
    // a script that does not parse: the soft reload leaves the NPC without a script and reports it
    d.put("testzone/Guard-Bob.lua", "function event_spawn(e) ((");
    q.reload_quests(false);
    assert_eq!(q.event_npc(Event::Spawn, NPC, None, "", 0, &[]), 0);
    assert_eq!(q.errors().len(), 1);
}

#[test]
fn random_stays_in_the_cpp_ranges() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  local ok = true
  for _ = 1, 500 do
    local i = Random.Int(5, 3)
    local r = Random.Real(2.0, 1.0)
    local z = Random.Roll0(4)
    ok = ok and i >= 3 and i <= 5 and r >= 1.0 and r < 2.0 and z >= 0 and z <= 3
    ok = ok and Random.Roll0(1) == 0 and Random.Roll(100) and not Random.Roll(0)
    ok = ok and Random.RollReal(1.0) and not Random.RollReal(-1.0)
  end
  e.self:Say("ranges " .. tostring(ok))
end"#,
    );
    let (q, host) = engine(&d);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    let calls = host.calls();
    let said = calls.first().expect("a say");
    assert!(said.contains("ranges true"), "{said}");
}

#[test]
fn choose_random_picks_more_than_one_value() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  local seen, n = {}, 0
  for _ = 1, 200 do
    local v = eq.ChooseRandom(1, 2, 3, 4, 5, 6, 7, 8, 9, 10)
    if not seen[v] then seen[v] = true; n = n + 1 end
  end
  e.self:Say("distinct " .. n .. " " .. tostring(eq.ChooseRandom("only")))
end"#,
    );
    let (q, host) = engine(&d);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    let calls = host.calls();
    let said = calls.first().expect("a say");
    // 200 calls in the same millisecond gave one value before
    assert!(!said.contains("distinct 1 "), "{said}");
    assert!(said.contains(" only "), "{said}");
}

/// `Mob:RandomizeFeatures`: false for a race that is not a player race, true (and the zone redraws the look)
/// for one. Before, the call was nil.
#[test]
fn randomize_features_answers_by_player_race() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.self:RandomizeFeatures()) .. tostring(e.other:RandomizeFeatures(true, false)))
end"#,
    );
    host.mobs.borrow_mut().get_mut(&3).unwrap().race = 1;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("falsetrue")),
        "{:?}",
        host.calls()
    );
    assert!(host.actions().contains(&HostAction::MobOp {
        id: CLIENT,
        op: MobOp::Set {
            key: "RandomizeFeatures",
            args: [1.0, 0.0, 0.0, 0.0],
        },
    }));
}

/// eq.register_item_event / eq.unregister_item_event: an encounter's handler for an item id runs on that
/// item's event until it is unregistered. Before, neither function existed.
#[test]
fn register_and_unregister_item_event() {
    let d = Dir::new();
    d.put(
        "global/encounters/watch.lua",
        r#"function event_encounter_load(e)
  eq.register_item_event(Event.item_click, 4001, function(ev) ev.owner:Message(4, "enc " .. ev.self:GetID()) return 3 end)
end
function event_encounter_unload(e)
  eq.unregister_item_event(Event.item_click, 4001)
end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    let c = Some(EntRef::client(CLIENT));
    let item = ItemInfo {
        id: 4001,
        ..Default::default()
    };
    q.load_encounter("watch", None);
    assert_eq!(
        q.event_item(Event::ItemClick, c, &item, "4001", "", 23, 0, None)
            .0,
        3
    );
    q.unload_encounter("watch", None);
    assert_eq!(
        q.event_item(Event::ItemClick, c, &item, "4001", "", 23, 0, None)
            .0,
        0
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls()
            .iter()
            .filter(|c| c.contains("enc 4001"))
            .count(),
        1
    );
}
