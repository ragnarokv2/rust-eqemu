//! Tests: bots and mercenaries.

use super::*;

#[test]
fn a_client_flings_even_with_the_bot_registration_of_the_method() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:Fling(10, 1, 2, 3)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().iter().any(|a| matches!(
        a,
        HostAction::MobOp {
            id: CLIENT,
            op: crate::MobOp::Fling { value, .. },
        } if *value == 10.0
    )));
}

/// The bot twins of the hate list reads: a bot on the list is no NPC (`Bot::IsNPC` is false) and is counted, listed
/// and picked by the `Bot` calls.
#[test]
fn hate_list_bot_reads_take_only_bots() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local out = {}
  out[#out + 1] = tostring(e.self:GetHateListBotCount()) .. tostring(e.self:GetHateListNPCCount()) .. tostring(e.self:GetHateListClientCount())
  out[#out + 1] = tostring(#e.self:GetHateListBots().entries) .. tostring(#e.self:GetHateListNPCs().entries)
  out[#out + 1] = e.self:GetHateTopBot():GetID() .. "," .. e.self:GetHateRandomBot():GetID() .. "," .. e.self:GetHateClosestBot():GetID()
  out[#out + 1] = tostring(e.self:GetHateTopNPC().null)
  e.self:DamageHateListBots(5); e.self:DamageHateListBotsPercentage(5, 100); e.self:DamageAreaBots(5); e.self:DamageAreaBotsPercentage(5, 100)
  e.self:Say(table.concat(out, ";"))
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        m.get_mut(&8).unwrap().bot_id = 4;
        let n = m.get_mut(&7).unwrap();
        n.hate_list = vec![3, 8];
        n.hate_entries = vec![(3, 10, 50), (8, 5, 20)];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("101;10;8,8,8;true")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn bot_calls_answer_as_the_cpp_does_with_no_bots() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  e.self:Say(table.concat({
    eq.get_bot_class_by_id(1), eq.get_bot_gender_by_id(1), eq.get_bot_level_by_id(1), eq.get_bot_race_by_id(1),
    "[" .. eq.get_bot_name_by_id(1) .. "]", #eq.get_bot_ids_by_character_id(5), #eq.get_bot_ids_by_character_id(5, 3),
    tostring(l:GetBotByID(1).null), tostring(l:GetBotByName("x").null), #l:GetBotList().entries,
    #l:GetBotListByCharacterID(1, 2).entries, tostring(l:GetBotOwnerByBotID(1).valid), tostring(l:GetRandomBot().null),
    tostring(e.other:CastToBot().null), tostring(e.self:CastToMerc().null),
    e.other:GetBotCreationLimit(), e.other:GetBotRequiredLevel(), e.other:GetBotSpawnLimit(),
    e.other:GetBotCreationLimit(2), e.other:GetBotSpawnLimit(2),
    Event.bot_create, Event.equip_item_bot, Event.unequip_item_bot,
  }, ","))
  l:SignalBotByBotID(1, 2); l:SignalAllBotsByOwnerName("x", 2); e.other:CampAllBots(); e.other:SetBotSpawnLimit(3, 2)
end"#,
    );
    host.rules.borrow_mut().extend(
        [("Bots:CreationLimit", "150"), ("Bots:SpawnLimit", "71")]
            .map(|(k, v)| (k.into(), v.into())),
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
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().join("\n");
    assert!(said.contains(",150,0,71,150,71,113,"), "{said}");
    assert!(
        said.contains(
            "0,2,0,0,[],0,0,true,true,0,0,false,true,true,true,150,0,71,150,71,113,116,117"
        ),
        "{said}"
    );
}

#[test]
fn a_bot_in_the_zone_is_a_bot_to_a_script() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  local b = l:GetBotByID(7)
  e.self:Say(table.concat({
    tostring(b.null), tostring(b:IsBot()), tostring(b:CastToBot().null), tostring(b:IsOfClientBot()),
    tostring(e.other:IsBot()), tostring(e.other:CastToBot().null), #l:GetBotList().entries,
    #l:GetBotListByCharacterID(55).entries, #l:GetBotListByCharacterID(56).entries,
    #l:GetBotListByClientName("Pc").entries, tostring(l:GetBotByName("Botty"):GetBotID()),
    l:GetBotOwnerByBotID(7):GetID(), l:GetBotOwnerByBotEntityID(9):GetID(), b:GetOwner():GetID(), b:GetBotID(), b:GetExpansionBitmask(),
    tostring(b:HasBotSpellEntry(200)), tostring(b:HasBotSpellEntry(201)),
    tostring(pcall(function() return e.other:HasBotSpellEntry(200) end)),
  }, ","))
  b:SetExpansionBitmask(5); b:Escape(); b:Sit(); b:Stand(); b:Camp(false); b:OwnerMessage("hi"); b:RaidGroupSay("go"); b:Fling(1, 2, 3)
  l:SignalBotByBotID(7, 1); l:SignalBotByBotName("botty", 2); l:SignalAllBotsByOwnerCharacterID(55, 3)
  l:SignalAllBotsByOwnerName("Pc", 4); l:SignalBotByBotID(8, 5); l:SignalAllBotsByOwnerName("x", 6)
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
    host.mobs.borrow_mut().insert(
        9,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Botty".into(),
            bot_id: 7,
            bot_owner_character_id: 55,
            bot_expansion_bitmask: 6,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().join("\n");
    assert!(
        said.contains("false,true,false,true,false,true,1,1,0,1,7,3,3,3,7,6,true,false,false"),
        "{said}"
    );
    assert!(
        host.actions().iter().any(|a| matches!(
            a,
            HostAction::MobOp {
                id: 9,
                op: crate::MobOp::BotSetExpansionBitmask(5)
            }
        )),
        "{:?}",
        host.actions()
    );
    let signals: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::SignalNpc { npc, signal } => Some((npc, signal)),
            _ => None,
        })
        .collect();
    assert_eq!(signals, [(9, 1), (9, 2), (9, 3), (9, 4)]);
}

#[test]
fn a_bot_event_runs_bot_lua_then_global_bot_lua() {
    let d = Dir::new();
    d.put(
        "testzone/bot.lua",
        "function event_level_up(e) e.self:Say('up ' .. e.levels_gained) end\nfunction event_signal(e) e.self:Say('sig ' .. e.signal) return 0 end",
    );
    d.put(
        "global/global_bot.lua",
        "function event_signal(e) e.self:Say('global sig') return 1 end",
    );
    let (q, host) = engine(&d);
    host.add_mob(9, EntKind::Npc, "Botty", [0.0; 4]);
    assert!(q.bot_has_sub(Event::LevelUp));
    assert!(!q.bot_has_sub(Event::Say));
    q.event_bot(Event::LevelUp, 9, None, "3", 0, &[], vec![]);
    let r = q.event_bot(Event::Signal, 9, None, "5", 0, &[], vec![]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(r, 1);
    let said = host.calls().join("\n");
    assert!(
        said.contains("up 3") && said.contains("sig 5") && said.contains("global sig"),
        "{said}"
    );
}

#[test]
fn bot_trade_and_equip_events_carry_their_items() {
    let d = Dir::new();
    d.put(
        "global/global_bot.lua",
        "function event_trade(e) e.self:Say('trade ' .. tostring(e.trade.item1.null) .. ' ' .. e.trade.item2:GetID() .. ' ' .. e.trade.platinum) end\n\
function event_equip_item_bot(e) e.self:Say('equip ' .. e.item_id .. ' ' .. e.item_quantity .. ' ' .. e.slot_id .. ' ' .. e.item:GetID()) end\n\
function event_unequip_item_bot(e) e.self:Say('unequip ' .. e.slot_id) end",
    );
    d.put("testzone/x.lua", "");
    let (q, host) = engine(&d);
    host.add_mob(9, EntKind::Npc, "Botty", [0.0; 4]);
    host.add_mob(3, EntKind::Client, "Tester", [0.0; 4]);
    let who = Some(EntRef::client(3));
    q.event_bot(
        Event::Trade,
        9,
        who,
        "",
        0,
        &[],
        vec![None, Some(item(77, 1))],
    );
    q.event_bot(
        Event::EquipItemBot,
        9,
        None,
        "1 13",
        77,
        &[],
        vec![Some(item(77, 1))],
    );
    q.event_bot(
        Event::UnequipItemBot,
        9,
        None,
        "1 13",
        77,
        &[],
        vec![Some(item(77, 1))],
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().join("\n");
    assert!(
        said.contains("trade true 77 0")
            && said.contains("equip 77 1 13 77")
            && said.contains("unequip 13"),
        "{said}"
    );
}

/// `QuestParserCollection::EventMerc` (quest_parser_collection.cpp:916-960): `merc.lua`, then `global_merc.lua`.
#[test]
fn a_merc_event_runs_merc_lua_then_global_merc_lua() {
    let d = Dir::new();
    d.put(
        "testzone/merc.lua",
        "function event_spawn(e) e.self:Say('spawned') end\nfunction event_signal(e) e.self:Say('sig ' .. e.signal) return 0 end",
    );
    d.put(
        "global/global_merc.lua",
        "function event_signal(e) e.self:Say('global sig') return 1 end",
    );
    let (q, host) = engine(&d);
    host.add_mob(9, EntKind::Npc, "Soldier", [0.0; 4]);
    assert!(q.merc_has_sub(Event::Spawn));
    assert!(!q.merc_has_sub(Event::Say));
    q.event_merc(Event::Spawn, 9, None, "", 0, &[]);
    let r = q.event_merc(Event::Signal, 9, None, "5", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(r, 1);
    let said = host.calls().join("\n");
    assert!(
        said.contains("spawned") && said.contains("sig 5") && said.contains("global sig"),
        "{said}"
    );
}

/// `EventBot` and `EventMerc` are separate parsers (quest_parser_collection.cpp:1810-1880): `bot.lua` never
/// hears a merc's event and `merc.lua` never a bot's.
#[test]
fn a_merc_event_does_not_reach_bot_lua_and_a_bot_event_does_not_reach_merc_lua() {
    let d = Dir::new();
    d.put(
        "testzone/bot.lua",
        "function event_signal(e) e.self:Say('bot lua') return 0 end",
    );
    d.put(
        "testzone/merc.lua",
        "function event_signal(e) e.self:Say('merc lua') return 0 end",
    );
    let (q, host) = engine(&d);
    host.add_mob(9, EntKind::Npc, "Soldier", [0.0; 4]);
    q.event_merc(Event::Signal, 9, None, "1", 0, &[]);
    assert_eq!(host.calls().join("\n").matches("merc lua").count(), 1);
    assert!(!host.calls().join("\n").contains("bot lua"));
    q.event_bot(Event::Signal, 9, None, "1", 0, &[], vec![]);
    let said = host.calls().join("\n");
    assert_eq!(said.matches("merc lua").count(), 1, "{said}");
    assert_eq!(said.matches("bot lua").count(), 1, "{said}");
}

/// `Bot::IsNPC()` is false and a bot is in `mob_list` and `bot_list`, not `npc_list`: `GetNPCList`, `GetNPCByID`,
/// `GetNPCByNPCTypeID` and `IsNPC` leave a bot out, `GetMobList` keeps it (entity.cpp:5092, bot.h:326).
#[test]
fn the_npc_list_and_is_npc_leave_a_bot_out() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_say(e)
  local l = eq.get_entity_list()
  e.self:Say(#l:GetNPCList().entries .. ' ' .. #l:GetMobList().entries .. ' ' .. tostring(l:GetNPCByID(9).null) ..
    ' ' .. tostring(l:GetMob(9).null) .. ' ' .. tostring(l:GetMob(9):IsNPC()) .. ' ' .. tostring(l:GetMob(8):IsNPC()))
end",
    );
    let (q, host) = engine(&d);
    host.add_mob(NPC, EntKind::Npc, "Tester", [0.0; 4]);
    host.add_mob(8, EntKind::Npc, "Orc", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        9,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Botty".into(),
            bot_id: 7,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().join("\n");
    // two NPCs (the speaker and the orc), three mobs, no NPC 9, a mob 9 that is no NPC, an NPC 8
    assert!(said.contains("2 3 true false false true"), "{said}");
}

/// NPC::Death asks `HasQuestSub(EVENT_NPC_SLAY)` before the event (attack.cpp:2948): script files are asked for
/// `event_slay` (`ConvertLuaEvent`), encounter registrations for the id as raised (`NPCHasEncounterSub`). So an
/// `Event.slay` handler alone does not hear an NPC's kill, and does once an `Event.npc_slay` registration or an
/// `event_slay` script opens the event; the `Event.npc_slay` handler itself never runs. Before, the `Event.slay`
/// handler heard every NPC kill.
#[test]
fn an_npcs_kill_reaches_slay_registrations_only_when_the_event_is_asked_for() {
    let run = |npc_slay: &str, script: &str| {
        let d = Dir::new();
        d.put("testzone/Guard-Bob.lua", script);
        d.put(
            "global/encounters/boss.lua",
            &format!(
                "function event_encounter_load(e)\n\
                   eq.register_npc_event(Event.slay, 100, function(ev) ev.self:Say('enc slay') end)\n\
                   {npc_slay}\n\
                 end"
            ),
        );
        let (q, host) = engine(&d);
        host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
        q.load_encounter("boss", None);
        let has = q.has_quest_sub(100, Event::NpcSlay);
        q.event_npc(Event::NpcSlay, NPC, None, "", 0, &[]);
        assert!(q.errors().is_empty(), "{:?}", q.errors());
        (has, host.calls().join("|"))
    };
    let (has, said) = run("", "");
    assert!(!has && said.is_empty(), "{said}");
    let (has, said) = run(
        "eq.register_npc_event(Event.npc_slay, 100, function(ev) ev.self:Say('enc npc_slay') end)",
        "",
    );
    assert!(
        has && said.contains("enc slay") && !said.contains("npc_slay"),
        "{said}"
    );
    let (has, said) = run("", "function event_slay(e) e.self:Say('own slay') end");
    assert!(
        has && said.contains("own slay") && said.contains("enc slay"),
        "{said}"
    );
}

/// Bot and merc scripts go through `ConvertLuaEvent` too: an NPC kill runs `event_slay`, a hit runs nothing.
#[test]
fn bot_and_merc_events_are_converted_as_the_npc_ones() {
    let d = Dir::new();
    let script = "function event_slay(e) e.self:Say('slay') end\n\
                  function event_npc_slay(e) e.self:Say('npc_slay') end\n\
                  function event_attack(e) e.self:Say('attack') end";
    d.put("testzone/bot.lua", script);
    d.put("testzone/merc.lua", script);
    let (q, host) = engine(&d);
    host.add_mob(9, EntKind::Npc, "Botty", [0.0; 4]);
    for bot in [true, false] {
        host.calls.borrow_mut().clear();
        let has = |e| {
            if bot {
                q.bot_has_sub(e)
            } else {
                q.merc_has_sub(e)
            }
        };
        assert!(has(Event::NpcSlay) && !has(Event::Attack), "bot {bot}");
        for event in [Event::NpcSlay, Event::Attack] {
            if bot {
                q.event_bot(event, 9, None, "", 0, &[], vec![]);
            } else {
                q.event_merc(event, 9, None, "", 0, &[]);
            }
        }
        let said = host.calls().join("|");
        assert!(
            said.matches("slay").count() == 1
                && !said.contains("npc_slay")
                && !said.contains("attack"),
            "bot {bot}: {said}"
        );
    }
}
