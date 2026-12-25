use super::*;
use std::time::Duration;

/// A scratch directory with one Lua mod (`mods/<name>.lua`, listed in `load_order.txt`) and an empty
/// quest directory next to it; returns the directory.
pub(crate) fn mods_dir(name: &str, src: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "zz_luamods_{name}_{}_{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("mods")).unwrap();
    std::fs::create_dir_all(dir.join("quests")).unwrap();
    std::fs::write(dir.join("mods/load_order.txt"), format!("{name}.lua\n")).unwrap();
    std::fs::write(dir.join(format!("mods/{name}.lua")), src).unwrap();
    dir
}

/// The zone's quests with the mods of `mods_dir`, loaded before this returns.
pub(crate) fn start_with_mods(s: &mut Server, dir: &std::path::Path) {
    let q = Quests::start(
        vec![dir.join("quests")],
        vec![],
        "qeynos2",
        0,
        s.spells.valid(),
        HashMap::new(),
        (2, 0, "North Qeynos".into()),
        None,
    );
    q.set_mods_dir(Some(dir.join("mods")));
    // a request with a reply: the mods are loaded once it comes back
    assert!(q.check_scripts(vec![]).is_empty());
    std::sync::Arc::make_mut(&mut s.rules.formula).mods =
        eq_formulas::mods::Mods(Some(q.mod_bridge()));
    s.quests = Some(q);
}

fn npc(id: u32, name: &str, type_id: u32) -> (u32, EntInfo) {
    (
        id,
        EntInfo {
            kind: Some(EntKind::Npc),
            name: name.into(),
            hp: 50,
            level: 7,
            npc_type_id: type_id,
            type_name: name.into(),
            ..Default::default()
        },
    )
}

fn client(id: u32) -> (u32, EntInfo) {
    (
        id,
        EntInfo {
            kind: Some(EntKind::Client),
            name: "Tester".into(),
            level: 12,
            ..Default::default()
        },
    )
}

fn quests(files: &[(&str, &str)]) -> (Quests, PathBuf) {
    quests_with(files, None)
}

fn quests_with(
    files: &[(&str, &str)],
    metrics: Option<Arc<crate::metrics::ZoneMetrics>>,
) -> (Quests, PathBuf) {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "zz_zonequests_{}_{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for (f, body) in files {
        let p = dir.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    (
        Quests::start(
            vec![dir.clone()],
            vec![],
            "testzone",
            0,
            vec![false, false, true],
            HashMap::new(),
            (0, 0, String::new()),
            metrics,
        ),
        dir,
    )
}

/// Events nobody handles are skipped; a handler that appears later (a definition while running, an
/// encounter's registration, a reload) is heard.
#[test]
fn a_handler_that_appears_is_heard() {
    let (mut s, c, npc) = crate::spell_effects::tests::zone_fixture();
    let script = r#"
            function event_say(e)
                if e.message == "define" then
                    function event_waypoint_arrive(e) return 5 end
                    _G.event_waypoint_depart = function(e) return 6 end
                elseif e.message == "load" then
                    eq.load_encounter("enc")
                end
            end
        "#;
    let (q, dir) = quests(&[
        ("testzone/0.lua", script),
        (
            "testzone/player.lua",
            r#"function event_say(e)
                    function event_level_up(e) return 4 end
                end"#,
        ),
        (
            "testzone/encounters/enc.lua",
            r#"function event_encounter_load(e)
                    eq.register_npc_event("enc", Event.spawn, 0, function(e) return 8 end)
                end"#,
        ),
    ]);
    s.quests = Some(q);
    let ev = |s: &mut crate::Server, e| s.quest_event_npc(e, npc, None, "1", 0, &[]);
    let skipped =
        |s: &crate::Server, e| s.quests.as_ref().unwrap().cached_npc_sub(0, e) == Some(false);
    for e in [Event::WaypointArrive, Event::WaypointDepart, Event::Spawn] {
        assert_eq!(ev(&mut s, e), 0);
        assert!(skipped(&s, e), "{e:?} is not asked again");
    }
    assert_eq!(s.quest_event_player(Event::LevelUp, c, ""), 0);
    let q = s.quests.as_ref().unwrap();
    assert_eq!(q.cached_player_sub(Event::LevelUp), Some(false));

    s.quest_event_npc(
        Event::Say,
        npc,
        Some(EntRef::client(c.into())),
        "define",
        0,
        &[],
    );
    assert_eq!(ev(&mut s, Event::WaypointArrive), 5);
    assert_eq!(ev(&mut s, Event::WaypointDepart), 6);
    s.quest_event_player(Event::Say, c, "0 define");
    assert_eq!(s.quest_event_player(Event::LevelUp, c, ""), 4);

    assert_eq!(ev(&mut s, Event::Spawn), 0);
    assert!(skipped(&s, Event::Spawn));
    s.quest_event_npc(
        Event::Say,
        npc,
        Some(EntRef::client(c.into())),
        "load",
        0,
        &[],
    );
    assert_eq!(ev(&mut s, Event::Spawn), 8);

    assert_eq!(ev(&mut s, Event::Death), 0);
    assert!(skipped(&s, Event::Death));
    std::fs::write(
        dir.join("testzone/0.lua"),
        "function event_death(e) return 7 end",
    )
    .unwrap();
    assert!(s.quests.as_ref().unwrap().reload(false).is_empty());
    assert_eq!(ev(&mut s, Event::Death), 7);

    // a skipped event still refreshes what a Lua mod hook reads
    assert_eq!(ev(&mut s, Event::WaypointArrive), 0);
    assert!(skipped(&s, Event::WaypointArrive));
    let q = s.quests.as_ref().unwrap();
    q.mod_hooks.lock().unwrap().insert("MeleeMitigation".into());
    q.doors.lock().unwrap().insert(99, Default::default());
    assert_eq!(ev(&mut s, Event::WaypointArrive), 0);
    assert!(s.quests.as_ref().unwrap().doors.lock().unwrap().is_empty());
}

/// Upstream looks for a missing player script again at every check, so one added without a
/// reload is heard.
#[test]
fn a_player_script_added_later_is_heard() {
    let (mut s, c, _) = crate::spell_effects::tests::zone_fixture();
    let (q, dir) = quests(&[("testzone/0.lua", "")]);
    s.quests = Some(q);
    for _ in 0..2 {
        assert_eq!(s.quest_event_player(Event::LevelUp, c, ""), 0);
    }
    let q = s.quests.as_ref().unwrap();
    assert_eq!(q.cached_player_sub(Event::LevelUp), Some(false));
    std::fs::write(
        dir.join("testzone/player.lua"),
        "function event_level_up(e) return 4 end",
    )
    .unwrap();
    for _ in 0..2 {
        assert_eq!(s.quest_event_player(Event::LevelUp, c, ""), 4);
    }
}

fn npc_event(q: &Quests, event: Event, snap: Vec<(u32, EntInfo)>, data: &str) -> Reply {
    q.call(|reply| Req::Npc {
        event,
        npc: 10,
        init: Some(EntRef::client(20)),
        data: data.into(),
        extra_data: 0,
        extra: vec![],
        trade: None,
        snap: snap.into_iter().collect(),
        reply,
    })
}

#[test]
fn clean_names_like_clean_mob_name() {
    assert_eq!(clean_mob_name("Guard_Tistan000"), "Guard Tistan");
    assert_eq!(clean_mob_name("#a_rat`s!"), "a rat`s");
}

#[test]
fn say_event_reads_the_snapshot_and_queues_actions() {
    let (q, dir) = quests(&[(
        "testzone/Orc_Pawn.lua",
        r#"function event_say(e)
  e.self:Say("hi " .. e.other:GetName() .. " " .. e.other:GetLevel() .. " " .. e.self:GetHP())
  e.self:Shout("loud"); e.self:Emote("waves")
  e.other:Message(15, "msg"); e.other:AddEXP(5); e.other:SummonItem(1001, 3)
  return 7
end"#,
    )]);
    let r = npc_event(
        &q,
        Event::Say,
        vec![npc(10, "Orc_Pawn", 42), client(20)],
        "hello",
    );
    assert_eq!(r.ret, 7);
    assert_eq!(
        r.actions,
        vec![
            Action::Say(10, "hi Tester 12 50".into()),
            Action::Shout(10, "loud".into()),
            Action::Emote(10, "waves".into()),
            Action::Message(20, 15, "msg".into()),
            Action::AddExp(20, 5),
            Action::Summon(
                20,
                SummonItem {
                    item_id: 1001,
                    charges: 3,
                    augments: [0; 5],
                    attuned: false,
                    to_slot: -1
                }
            ),
        ]
    );
    // an NPC type with no script: nothing happens
    let r = npc_event(
        &q,
        Event::Say,
        vec![npc(10, "Nobody", 43), client(20)],
        "hello",
    );
    assert_eq!((r.ret, r.actions.len()), (0, 0));
    drop(q);
    let _ = std::fs::remove_dir_all(dir);
}

/// In `rust-server` the zone thread has a log scope of its own, and its quest thread logs as the same zone: a script's
/// error goes to that zone's GMs, not through the process's (world's) handler to the GMs of every zone.
#[test]
fn a_hosted_zones_script_error_goes_to_that_zones_gms() {
    let heard = std::thread::spawn(|| {
        let ls = eq_log::instance();
        ls.enter_thread_scope(eq_log::Platform::Zone);
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let h = heard.clone();
        ls.set_gmsay_handler(Arc::new(move |_, _, m| h.lock().unwrap().push(m.into())));
        let (q, dir) = quests(&[(
            "testzone/Orc_Pawn.lua",
            "function event_say(e) error('only here') end",
        )]);
        npc_event(
            &q,
            Event::Say,
            vec![npc(10, "Orc_Pawn", 42), client(20)],
            "x",
        );
        drop(q);
        let _ = std::fs::remove_dir_all(dir);
        heard.lock().unwrap().clone()
    })
    .join()
    .unwrap();
    assert!(heard.iter().any(|m| m.contains("only here")), "{heard:?}");
}

#[test]
fn lua_errors_do_not_stop_later_events() {
    let (q, dir) = quests(&[
        (
            "testzone/Orc_Pawn.lua",
            "function event_say(e) e.self:Say('before'); error('nope') end\nfunction event_spawn(e) e.self:Say('spawned') end",
        ),
        ("testzone/Broken.lua", "this is not lua"),
    ]);
    let r = npc_event(
        &q,
        Event::Say,
        vec![npc(10, "Orc_Pawn", 42), client(20)],
        "x",
    );
    assert_eq!(r.ret, 0);
    let r = npc_event(&q, Event::Spawn, vec![npc(10, "Orc_Pawn", 42)], "");
    assert_eq!(r.actions, vec![Action::Say(10, "spawned".into())]);
    let r = npc_event(&q, Event::Spawn, vec![npc(10, "Broken", 44)], "");
    assert_eq!(r.ret, 0);
    let r = npc_event(&q, Event::Spawn, vec![npc(10, "Orc_Pawn", 42)], "");
    assert_eq!(r.actions.len(), 1, "still alive");
    // the error is on the console with the default log settings (QuestInterface::AddError, quest_interface.h:373). The capture
    // is the process's: a fuzz test that sets its own meanwhile costs a try
    let shown = (0..5).any(|_| {
        let sink = Arc::new(Mutex::new(Vec::<String>::new()));
        let before = eq_log::instance().capture_console(Some(sink.clone()));
        npc_event(
            &q,
            Event::Say,
            vec![npc(10, "Orc_Pawn", 42), client(20)],
            "x",
        );
        eq_log::instance().capture_console(before);
        let lines = sink.lock().unwrap();
        lines
            .iter()
            .any(|l| l.contains("QuestError") && l.contains("nope"))
    });
    assert!(shown, "the script's error is on the console");
    drop(q);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn timers_fire_from_the_tick_and_stop_with_the_mob() {
    let (q, dir) = quests(&[(
        "testzone/Orc_Pawn.lua",
        "function event_spawn(e) eq.set_timer('t', 100) end\nfunction event_timer(e) e.self:Say('tick ' .. e.timer) end",
    )]);
    assert!(!q.has_timers.load(Ordering::Relaxed));
    npc_event(&q, Event::Spawn, vec![npc(10, "Orc_Pawn", 42)], "");
    assert!(q.has_timers.load(Ordering::Relaxed));
    let tick = |q: &Quests| {
        q.call(|reply| Req::Timers {
            snap: [npc(10, "Orc_Pawn", 42)].into_iter().collect(),
            reply,
        })
    };
    assert!(tick(&q).actions.is_empty(), "not due yet");
    eq_clock::real::thread_sleep(Duration::from_millis(150));
    assert_eq!(tick(&q).actions, vec![Action::Say(10, "tick t".into())]);
    // the mob leaves: its timers go
    q.tx.lock().unwrap().send(Req::StopTimers(10)).unwrap();
    eq_clock::real::thread_sleep(Duration::from_millis(150));
    assert!(tick(&q).actions.is_empty());
    assert!(!q.has_timers.load(Ordering::Relaxed));
    drop(q);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hot_reload_swaps_scripts_and_keeps_the_timers() {
    let (q, dir) = quests(&[(
        "testzone/Orc_Pawn.lua",
        "function event_spawn(e) eq.set_timer('t', 100) end
function event_say(e) e.self:Say('old') end
function event_timer(e) e.self:Say('tick ' .. e.timer) end",
    )]);
    let tick = |q: &Quests| {
        q.call(|reply| Req::Timers {
            snap: [npc(10, "Orc_Pawn", 42)].into_iter().collect(),
            reply,
        })
    };
    let say = |q: &Quests| {
        npc_event(
            q,
            Event::Say,
            vec![npc(10, "Orc_Pawn", 42), client(20)],
            "x",
        )
    };
    npc_event(&q, Event::Spawn, vec![npc(10, "Orc_Pawn", 42)], "");
    assert_eq!(say(&q).actions, vec![Action::Say(10, "old".into())]);
    let f = dir.join("testzone/Orc_Pawn.lua");
    std::fs::write(
        &f,
        "function event_say(e) e.self:Say('new') end
function event_timer(e) e.self:Say('tock ' .. e.timer) end",
    )
    .unwrap();
    assert!(q.reload_file(f.clone()).is_empty());
    assert_eq!(say(&q).actions, vec![Action::Say(10, "new".into())]);
    // the timer set by the old script fires into the new one
    eq_clock::real::thread_sleep(Duration::from_millis(150));
    assert_eq!(tick(&q).actions, vec![Action::Say(10, "tock t".into())]);
    // a whole-engine reload keeps timers too, `reset` drops them
    std::fs::write(&f, "function event_say(e) e.self:Say('again') end").unwrap();
    assert!(q.reload(false).is_empty());
    assert_eq!(say(&q).actions, vec![Action::Say(10, "again".into())]);
    assert!(q.has_timers.load(Ordering::Relaxed));
    q.reload(true);
    assert!(!q.has_timers.load(Ordering::Relaxed));
    drop(q);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_watcher_reloads_a_changed_script() {
    let (q, dir) = quests(&[(
        "testzone/Orc_Pawn.lua",
        "function event_say(e) e.self:Say('old') end",
    )]);
    let say = |q: &Quests| {
        npc_event(
            q,
            Event::Say,
            vec![npc(10, "Orc_Pawn", 42), client(20)],
            "x",
        )
    };
    assert_eq!(say(&q).actions, vec![Action::Say(10, "old".into())]);
    q.set_watch(true);
    eq_clock::real::thread_sleep(Duration::from_millis(1200)); // first poll records the mtime
    let f = dir.join("testzone/Orc_Pawn.lua");
    std::fs::write(&f, "function event_say(e) e.self:Say('new') end").unwrap();
    let t = std::fs::File::options().write(true).open(&f).unwrap();
    t.set_modified(eq_clock::real::system_now() + Duration::from_secs(5))
        .unwrap();
    eq_clock::real::thread_sleep(Duration::from_millis(1200));
    assert_eq!(say(&q).actions, vec![Action::Say(10, "new".into())]);
    drop(q);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn handlers_are_timed_into_the_metrics_and_errors_counted() {
    let m = crate::metrics::ZoneMetrics::new();
    let (q, dir) = quests_with(
        &[(
            "testzone/Orc_Pawn.lua",
            "function event_say(e) end
function event_trade(e) error('boom') end",
        )],
        Some(m.clone()),
    );
    let snap = || vec![npc(10, "Orc_Pawn", 42), client(20)];
    npc_event(&q, Event::Say, snap(), "hail");
    npc_event(&q, Event::Trade, snap(), "");
    let t = m.registry.render();
    assert!(
        t.contains(
            "zone_lua_event_seconds_count{event=\"event_say\"} 1
"
        ),
        "{t}"
    );
    assert!(
        t.contains(
            "zone_lua_event_seconds_count{event=\"event_trade\"} 1
"
        ),
        "{t}"
    );
    assert!(t.contains("zone_lua_errors_total{script=\"npc_"), "{t}");
    drop(q);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn death_event_fields_and_player_scripts() {
    let (q, dir) = quests(&[
        (
            "testzone/Orc_Pawn.lua",
            "function event_death_complete(e) e.self:Say(e.killer_id .. ' ' .. e.damage .. ' ' .. e.skill_id .. ' ' .. e.killed_entity_id .. ' ' .. e.corpse:GetID()) end",
        ),
        (
            "testzone/player.lua",
            "function event_enter_zone(e) e.self:Message(1, 'hello ' .. e.self:GetName()) end",
        ),
    ]);
    let r = q.call(|reply| Req::Npc {
        event: Event::DeathComplete,
        npc: 10,
        init: Some(EntRef::client(20)),
        data: "20 33 0 28 10 0 0 0 0".into(),
        extra_data: 0,
        extra: vec![EntRef::corpse(10), EntRef::npc(10)],
        trade: None,
        snap: [npc(10, "Orc_Pawn", 42), client(20)].into_iter().collect(),
        reply,
    });
    assert_eq!(r.actions, vec![Action::Say(10, "20 33 28 10 10".into())]);
    let r = q.call(|reply| Req::Player {
        event: Event::EnterZone,
        client: 20,
        data: String::new(),
        extra_data: 0,
        item: None,
        other: None,
        extra_items: vec![],
        snap: [client(20)].into_iter().collect(),
        reply,
    });
    assert_eq!(
        r.actions,
        vec![Action::Message(20, 1, "hello Tester".into())]
    );
    drop(q);
    let _ = std::fs::remove_dir_all(dir);
}

/// A `HostAction::Custom` a script's Lua extension queued reaches `ZoneHooks::quest_custom_action`,
/// and `ZoneHooks::lua_extension` is what `quests_start` hands the engine.
#[tokio::test]
async fn custom_actions_reach_the_hook() {
    use crate::hooks::{Fut, ZoneHooks};
    #[derive(Default)]
    struct H(Mutex<Vec<String>>);
    impl ZoneHooks for H {
        fn quest_custom_action<'a>(
            &'a self,
            _z: &'a mut Server,
            name: &'a str,
            id: u32,
            args: &'a [String],
        ) -> Fut<'a, ()> {
            self.0.lock().unwrap().push(format!("{name} {id} {args:?}"));
            Box::pin(async {})
        }
    }
    let h = Arc::new(H::default());
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    s.hooks = h.clone();
    s.quest_pending.push(Action::Do(HostAction::Custom {
        name: "mark".into(),
        id: 9,
        args: vec!["a".into()],
    }));
    s.quest_flush().await;
    assert_eq!(*h.0.lock().unwrap(), vec!["mark 9 [\"a\"]".to_string()]);
    assert!(crate::hooks::Vanilla.lua_extension().is_none());
}

/// `rust-server`: a zone thread's script thread sends its lines to that zone's websocket subscribers.
#[test]
fn a_script_error_reaches_its_zones_websocket_subscribers() {
    use eq_log::Category::Quests;
    let ls = eq_log::instance();
    let before = ls.settings_of(Quests);
    let mut shown = before;
    (shown.log_to_console, shown.is_category_enabled) = (1, 1);
    ls.set_settings_of(Quests, shown);
    let (s, _rx) = crate::itest::server(0, crate::db::Db::none(), vec![]);
    s.follow_log();
    let mut lines = crate::api_service::zone_log_events().unwrap().subscribe();
    let (q, dir) = quests(&[(
        "testzone/Orc_Pawn.lua",
        "function event_say(e) error('only here') end",
    )]);
    npc_event(
        &q,
        Event::Say,
        vec![npc(10, "Orc_Pawn", 42), client(20)],
        "x",
    );
    drop(q);
    let _ = std::fs::remove_dir_all(dir);
    eq_log::instance().set_settings_of(Quests, before);
    let heard: Vec<String> = std::iter::from_fn(|| lines.try_recv().ok())
        .map(|(_, frame)| frame)
        .collect();
    assert!(heard.iter().any(|l| l.contains("only here")), "{heard:?}");
}
