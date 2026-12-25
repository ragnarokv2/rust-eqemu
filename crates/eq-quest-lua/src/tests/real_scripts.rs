//! Tests: the quest examples run as they are.

use super::*;

/// The server's own quest scripts (EQEMU_SERVER_DIR/quests) run through the engine: what they do
/// for an event is what upstream's Lua API would make them do. Skipped without a server tree.
fn real_setup(script: &str) -> Option<(QuestEngine, Rc<Fake>, Dir)> {
    let root = std::path::PathBuf::from(std::env::var("EQEMU_SERVER_DIR").ok()?).join("quests");
    let src = fs::read_to_string(root.join(script)).ok()?;
    let d = Dir::new();
    // findi and the other string helpers live in the tree's global/script_init.lua
    if let Ok(init) = fs::read_to_string(root.join("global/script_init.lua")) {
        d.put("global/script_init.lua", &init);
    }
    d.put("testzone/Guard-Bob.lua", &src);
    let host = Rc::new(Fake::default());
    let q = QuestEngine::new(
        host.clone(),
        QuestPaths {
            quest_dirs: vec![d.0.clone()],
            lua_module_dirs: vec![root.parent()?.join("lua_modules")],
        },
    );
    host.add_mob(7, EntKind::Npc, "Guard_Bob00", [10.0, 20.0, 30.0, 128.0]);
    host.add_mob(3, EntKind::Client, "Tester", [12.0, 22.0, 32.0, 64.0]);
    Some((q, host, d))
}

/// The errors of the script itself (the tree's extension modules have their own, see the sweep).
fn script_errors(q: &QuestEngine) -> Vec<String> {
    q.errors()
        .into_iter()
        .filter(|e| e.contains("Guard-Bob.lua"))
        .collect()
}

#[test]
fn real_script_captain_rohand_answers_keywords_case_insensitively() {
    let Some((q, host, _d)) = real_setup("qeynos/Captain_Rohand.lua") else {
        return;
    };
    for m in ["hail", "FAYDWER", "tell me a story"] {
        q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), m, 0, &[]);
    }
    // "tax collection" needs the quest global: without it nothing is said
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "tax collection",
        0,
        &[],
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert_eq!(c.len(), 3, "{c:?}");
    assert!(c[0].starts_with("say 7 Greetings, friend, and welcome to the Mermaid's Lure."));
    assert!(c[1].starts_with("say 7 I call Faydwer the home of the little people."));
    assert!(c[2].starts_with("say 7 Stories? Stories?"));
    assert!(host.actions().is_empty());
}

#[test]
fn real_script_captain_rohand_tax_collection_gives_the_item_and_faction() {
    let Some((q, host, _d)) = real_setup("qeynos/Captain_Rohand.lua") else {
        return;
    };
    // a quest global of the zone, as the script reads it through eq.get_qglobals(e.other)
    host.qglobals
        .borrow_mut()
        .push(("tax_collection".into(), "1".into(), 0, 0, 0));
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "tax collection",
        0,
        &[],
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].starts_with("say 7 Argh! You curvy sea goblin!"));
    assert_eq!(host.calls()[1], "summon 3 13177 -1 [0, 0, 0, 0, 0]");
    let a = host.actions();
    assert_eq!(
        a[0],
        HostAction::Faction {
            client: 3,
            faction: 291,
            value: -10,
            temp: 0
        }
    );
}

#[test]
fn real_script_warehnn_awlne_checks_the_level_links_phrases_and_sets_a_global_once() {
    let Some((q, host, _d)) = real_setup("qeynos/Warehnn_Awlne.lua") else {
        return;
    };
    // level 50 (the fake's default): say links around the keywords
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "hail",
        0,
        &[],
    );
    assert!(
        host.calls()[0].ends_with("with some [<information|false|information>]. None"),
        "{:?}",
        host.calls()
    );
    // the last topic: the message and the global once, the global's options 5 = this client's
    for _ in 0..2 {
        q.event_npc(
            Event::Say,
            NPC,
            Some(EntRef::client(CLIENT)),
            "interesting ore",
            0,
            &[],
        );
    }
    let c = host.calls();
    let msgs: Vec<_> = c
        .iter()
        .filter(|l| l.starts_with("message 3 15 You have completed"))
        .collect();
    assert_eq!(msgs.len(), 1, "{c:?}");
    assert!(
        host.data_log
            .borrow()
            .iter()
            .any(|l| l.contains("GlobalSet")
                && l.contains("name: \"Wayfarer\"")
                && l.contains("value: \"1\"")
                && l.contains("duration: \"F\""))
    );
    // a low level gets the "not yet ready" line whatever is said
    let Some((q, host, _d2)) = real_setup("qeynos/Warehnn_Awlne.lua") else {
        return;
    };
    host.mobs.borrow_mut().get_mut(&3).unwrap().level = 10;
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "hail",
        0,
        &[],
    );
    assert!(
        host.calls()[0].starts_with("say 7 You show a great deal of courage"),
        "{:?}",
        host.calls()
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
}

#[test]
fn real_script_guard_signal_and_donally_timers() {
    let Some((q, host, _d)) = real_setup("qeynos/Guard_Cyrillian.lua") else {
        return;
    };
    q.event_npc(Event::Signal, NPC, None, "1", 0, &[]);
    assert_eq!(host.calls(), vec!["say 7 Yes, sir! None"]);
    let Some((q, host, _d)) = real_setup("qeynos/#Donally_Stultz.lua") else {
        return;
    };
    // spawn: a 30 minute depop timer; the keyword restarts it at 90 s; the timer says and depops
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(q.mob_timers(NPC), vec!["depop"]);
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "Bloodsaber",
        0,
        &[],
    );
    host.now.set(89_000);
    q.process_timers();
    assert_eq!(host.calls().len(), 1, "{:?}", host.calls());
    host.now.set(91_000);
    q.process_timers();
    let c = host.calls();
    assert!(
        c[1].starts_with("say 7 You aren't bringing me in alive"),
        "{c:?}"
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
}

#[test]
fn real_script_soulbinder_novalu_casts_bind_affinity_on_the_client() {
    let Some((q, host, _d)) = real_setup("qeynos/Soulbinder_Novalu.lua") else {
        return;
    };
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "bind my soul",
        0,
        &[],
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].starts_with("say 7 Binding your soul."));
    // CastSpell(2049, client id, slot 0, cast time 1)
    assert_eq!(
        host.actions(),
        vec![HostAction::CastSpell {
            caster: 7,
            target: 3,
            spell: 2049,
            cast_time: 1
        }]
    );
}

#[test]
fn real_script_barthal_closes_and_opens_the_shop_on_signals() {
    let Some((q, host, _d)) = real_setup("qeynos/Barthal.lua") else {
        return;
    };
    q.event_npc(Event::Signal, NPC, None, "1", 0, &[]);
    q.event_npc(Event::Signal, NPC, None, "2", 0, &[]);
    q.event_npc(Event::Signal, NPC, None, "3", 0, &[]);
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert!(
        a.contains(&HostAction::MobOp {
            id: 7,
            op: MobOp::MerchantOpen(false)
        }),
        "{a:?}"
    );
    assert!(
        a.contains(&HostAction::MobOp {
            id: 7,
            op: MobOp::MerchantOpen(true)
        }),
        "{a:?}"
    );
    assert!(
        host.calls()
            .last()
            .unwrap()
            .starts_with("say 7 Heh.. Why don't you try Freeport")
    );
}

#[test]
fn real_script_sharvahl_prisoner_whispers_with_the_emote_speak_mode() {
    let Some((q, host, _d)) = real_setup("sharvahl/a_prisoner.lua") else {
        return;
    };
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "hail",
        0,
        &[],
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    // QuestSay(client, text, {speak_mode = SpeakMode.Emote}): Journal::SpeakMode::Emote is 4
    assert!(matches!(
        &host.actions()[0],
        HostAction::QuestSay {
            npc: 7,
            client: 3,
            speak_mode: 4,
            ..
        }
    ));
}

#[test]
fn real_script_wandering_spirit_pauses_and_zombie_guardian_attacks_the_signalled_mob() {
    if let Some((q, host, _d)) = real_setup("qey2hh1/a_wandering_spirit.lua") {
        q.event_npc(
            Event::Say,
            NPC,
            Some(EntRef::client(CLIENT)),
            "hail",
            0,
            &[],
        );
        assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
        // eq.pause(30): the NPC stops wandering for 30 s
        assert!(host.actions().contains(&HostAction::MobOp {
            id: 7,
            op: MobOp::PauseWandering(30)
        }));
    }
    let Some((q, host, _d)) = real_setup("erudsxing/a_zombie_guardian.lua") else {
        return;
    };
    host.add_mob(8, EntKind::Npc, "Victim", [0.0; 4]);
    q.event_npc(Event::Signal, NPC, None, "8", 0, &[]);
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert!(
        a.contains(&HostAction::MobOp {
            id: 7,
            op: MobOp::ProcessSpecialAbilities(String::new())
        }),
        "{a:?}"
    );
    assert!(
        a.contains(&HostAction::Attack { npc: 7, target: 8 }),
        "{a:?}"
    );
}
