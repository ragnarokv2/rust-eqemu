//! Tests with a fake zone. Expected behavior comes from upstream zone/quest_parser_collection.cpp,
//! lua_parser.cpp and lua_parser_events.cpp (1d9cb5c); the scripts below are original.

use super::*;
use std::cell::{Cell, RefCell};
use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};

static DIR_N: AtomicU32 = AtomicU32::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        let n = DIR_N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("eq-quest-lua-test-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
    fn put(&self, rel: &str, src: &str) {
        let f = self.0.join(rel);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, src).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Fake {
    now: Cell<u64>,
    calls: RefCell<Vec<String>>,
    log: RefCell<Vec<String>>,
}

impl Fake {
    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
    fn rec(&self, s: String) {
        self.calls.borrow_mut().push(s);
    }
}

impl QuestHost for Fake {
    fn zone_short_name(&self) -> String {
        "testzone".into()
    }
    fn instance_version(&self) -> u32 {
        0
    }
    fn zone_loaded(&self) -> bool {
        true
    }
    // npc type 100 = "Guard`Bob", 200 = "Bystander"; entity 7 -> type 100, entity 8 -> type 200
    fn npc_type_name(&self, id: u32) -> Option<String> {
        match id {
            100 => Some("Guard`Bob".into()),
            200 => Some("Bystander".into()),
            _ => None,
        }
    }
    fn npc_type_id(&self, e: u32) -> u32 {
        match e {
            7 => 100,
            8 => 200,
            _ => 0,
        }
    }
    fn now_ms(&self) -> u64 {
        self.now.get()
    }
    fn is_valid_spell(&self, id: u32) -> bool {
        id == 2000
    }
    fn mob_name(&self, id: u32) -> String {
        format!("mob{id}")
    }
    fn mob_hp(&self, id: u32) -> i64 {
        id as i64 * 10
    }
    fn mob_level(&self, _id: u32) -> i32 {
        50
    }
    fn mob_say(&self, id: u32, msg: &str, lang: Option<u8>) {
        self.rec(format!("say {id} {msg} {lang:?}"));
    }
    fn mob_shout(&self, id: u32, msg: &str, _l: Option<u8>) {
        self.rec(format!("shout {id} {msg}"));
    }
    fn mob_emote(&self, id: u32, msg: &str) {
        self.rec(format!("emote {id} {msg}"));
    }
    fn mob_message(&self, id: u32, ty: u32, msg: &str) {
        self.rec(format!("message {id} {ty} {msg}"));
    }
    fn client_add_exp(&self, id: u32, exp: u32) {
        self.rec(format!("exp {id} {exp}"));
    }
    fn client_summon_item(&self, id: u32, i: &SummonItem) {
        self.rec(format!(
            "summon {id} {} {} {:?}",
            i.item_id, i.charges, i.augments
        ));
    }
    fn log_quest_error(&self, msg: &str) {
        self.log.borrow_mut().push(msg.to_string());
    }
}

fn engine(dir: &Dir) -> (QuestEngine, Rc<Fake>) {
    let host = Rc::new(Fake::default());
    let e = QuestEngine::new(
        host.clone(),
        QuestPaths {
            quest_dirs: vec![dir.0.clone()],
            lua_module_dirs: vec![],
        },
    );
    (e, host)
}

const NPC: u32 = 7; // type 100 "Guard`Bob" -> file name "Guard-Bob"
const CLIENT: u32 = 3;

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
fn spawn_and_death_event_tables() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_spawn(e) e.self:Shout("spawned " .. e.self:GetNPCTypeID() .. " id " .. e.self:GetID() .. " hp " .. e.self:GetHP()) end
function event_death_complete(e) e.self:Emote("dc " .. e.killer_id) end
function event_death(e)
  local s = e.spell
  e.self:Emote(table.concat({e.other:GetName(), e.killer_id, e.damage, tostring(s.valid), s:ID(), e.skill_id,
    e.killed_entity_id, e.combat_start_time, e.combat_end_time, e.damage_received, e.healing_received,
    e.corpse:GetID(), e.killed:GetID()}, ","))
  return 1
end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(h.calls(), vec!["shout 7 spawned 100 id 7 hp 70"]);
    h.calls.borrow_mut().clear();

    // data: killer damage spell skill killed_entity start end dmg_recv heal_recv
    let r = q.event_npc(
        Event::Death,
        NPC,
        Some(EntRef::client(CLIENT)),
        "3 120 2000 7 7 11 22 500 40",
        0,
        &[EntRef::corpse(99), EntRef::npc(7)],
    );
    assert_eq!(r, 1);
    assert_eq!(
        h.calls(),
        vec!["emote 7 mob3,3,120,true,2000,7,7,11,22,500,40,99,7"]
    );
    h.calls.borrow_mut().clear();

    // no corpse/killed pointers, invalid spell, no killer: fields absent / null like upstream
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_death(e) e.self:Emote(tostring(e.corpse) .. tostring(e.killed) .. e.other:GetName() .. e.spell:ID() .. tostring(e.spell.null)) end",
    );
    q.reload_quests(false);
    q.event_npc(Event::Death, NPC, None, "0 0 5", 0, &[]);
    assert_eq!(h.calls(), vec!["emote 7 nilnil0true"]);
}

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

#[test]
fn zero_ms_timer_does_not_spin() {
    let d = Dir::new();
    d.put("testzone/Guard-Bob.lua", "function event_spawn(e) eq.set_timer('z', 0) end function event_timer(e) e.self:Emote('z') end");
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.process_timers();
    assert_eq!(h.calls().len(), 1);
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
    let ids: Vec<(i32, &str)> = Event::ALL.iter().map(|e| (e.id(), e.lua_name())).collect();
    assert_eq!(
        ids,
        vec![
            (0, "event_say"),
            (2, "event_death"),
            (3, "event_spawn"),
            (11, "event_timer"),
            (16, "event_enter_zone"),
            (62, "event_encounter_load"),
            (63, "event_encounter_unload"),
            (78, "event_death_complete"),
        ]
    );
    assert_eq!(Event::from_id(11), Some(Event::Timer));
    assert_eq!(Event::from_id(4), None);
}
