//! Tests: event arguments.

use super::*;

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
fn aa_events_carry_their_numbers_and_the_grants_are_queued() {
    let d = Dir::new();
    d.put(
        "testzone/player_v0.lua",
        r#"function event_aa_buy(e)
  e.self:Message(1, e.aa_cost .. "," .. e.aa_id .. "," .. e.aa_previous_id .. "," .. e.aa_next_id)
end
function event_aa_gain(e) e.self:Message(2, "gain " .. e.aa_gained) end
function event_aa_loss(e) e.self:Message(3, "loss " .. e.aa_lost) end
function event_aa_exp_gain(e) e.self:Message(4, "exp " .. e.aa_exp_gained) end
function event_enter_zone(e)
  e.self:GrantAlternateAdvancementAbility(1001, 3, true)
  e.self:GrantAllAAPoints(60)
end"#,
    );
    let (q, h) = engine(&d);
    q.event_player(Event::AaBuy, CLIENT, "2 5002 5001 -1", 0);
    q.event_player(Event::AaGain, CLIENT, "3", 0);
    q.event_player(Event::AaLoss, CLIENT, "1", 0);
    q.event_player(Event::AaExpGain, CLIENT, "70", 0);
    assert_eq!(
        h.calls(),
        vec![
            "message 3 1 2,5002,5001,-1",
            "message 3 2 gain 3",
            "message 3 3 loss 1",
            "message 3 4 exp 70"
        ]
    );
    q.event_player(Event::EnterZone, CLIENT, "", 0);
    assert_eq!(
        h.actions(),
        vec![
            HostAction::GrantAa {
                id: CLIENT,
                aa_id: 1001,
                points: 3,
                ignore_cost: true
            },
            HostAction::GrantAllAa {
                id: CLIENT,
                unlock_level: 60,
                skip_grant_only: false
            },
        ]
    );
}

#[test]
fn new_events_fill_their_arguments() {
    let (q, host, _d) = setup(
        r#"function event_combat(e) e.self:Say("combat " .. tostring(e.joined) .. " " .. e.other:GetName()) end
function event_aggro(e) e.self:Say("aggro " .. e.other:GetName()) end
function event_slay(e) e.self:Say("slay " .. e.other:GetName()) end
function event_signal(e) e.self:Say("signal " .. e.signal) end
function event_waypoint_arrive(e) e.self:Say("wp " .. e.wp) end
function event_hp(e) e.self:Say("hp " .. e.hp_event .. " " .. e.inc_hp_event) end
function event_cast_on(e) e.self:Say("cast " .. e.spell:ID() .. " " .. e.caster_id .. " " .. e.target_id) end"#,
    );
    let c = Some(EntRef::client(CLIENT));
    q.event_npc(Event::Combat, NPC, c, "1", 0, &[]);
    q.event_npc(Event::Combat, NPC, c, "0", 0, &[]);
    // ConvertLuaEvent: no Lua handler runs for EVENT_AGGRO (lua_parser.cpp:1599-1601)
    q.event_npc(Event::Aggro, NPC, c, "", 0, &[]);
    q.event_npc(Event::Slay, NPC, c, "", 0, &[]);
    q.event_npc(Event::Signal, NPC, None, "42", 0, &[]);
    q.event_npc(Event::WaypointArrive, NPC, None, "5", 0, &[]);
    q.event_npc(Event::Hp, NPC, None, "50", 0, &[]);
    q.event_npc(Event::Hp, NPC, None, "75", 1, &[]);
    q.event_npc(Event::CastOn, NPC, c, "2000 3 50 7", 0, &[]);
    assert_eq!(
        host.calls()
            .iter()
            .map(|c| c.trim_end_matches(" None").to_string())
            .collect::<Vec<_>>(),
        vec![
            "say 7 combat true mob3",
            "say 7 combat false mob3",
            "say 7 slay mob3",
            "say 7 signal 42",
            "say 7 wp 5",
            "say 7 hp 50 -1",
            "say 7 hp -1 75",
            "say 7 cast 2000 3 7",
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn player_events_carry_the_door_and_the_loot() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_click_door(e) e.self:Message(1, "door " .. e.door:GetDoorID()) end
function event_loot(e) e.self:Message(1, "loot " .. e.item:GetID() .. " " .. e.corpse:GetID()) end
function event_signal(e) e.self:Message(1, "sig " .. e.signal) end"#,
    );
    let (q, host) = engine(&d);
    q.event_player_with(
        Event::ClickDoor,
        CLIENT,
        "12",
        None,
        Some(EntRef {
            id: 12,
            kind: EntKind::Null,
        }),
    );
    let item = ItemInfo {
        id: 77,
        charges: 1,
        name: "x".into(),
        stackable: false,
        ..Default::default()
    };
    q.event_player_with(
        Event::Loot,
        CLIENT,
        "",
        Some(&item),
        Some(EntRef::corpse(9)),
    );
    q.event_player(Event::Signal, CLIENT, "6", 0);
    assert_eq!(
        host.calls(),
        vec![
            "message 3 1 door 12",
            "message 3 1 loot 77 9",
            "message 3 1 sig 6"
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn loot_added_event_gets_the_item_and_its_augments() {
    let (q, host, _d) = setup(
        r#"function event_loot_added(e)
  e.self:Say(e.item_id .. "," .. e.item_name .. "," .. e.item_charges .. "," .. e.augment_one .. e.augment_six .. "," .. e.item:Name())
end"#,
    );
    let it = ItemInfo {
        id: 1001,
        charges: 3,
        name: "Rusty Sword".into(),
        stackable: false,
        ext: None,
    };
    q.event_npc_loot_added(NPC, &it, [11, 0, 0, 0, 0, 66]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("1001,Rusty Sword,3,1166,Item1001")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn player_events_with_item_and_recipe_fields() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_combine_success(e) e.self:Message(1, "ok " .. e.recipe_id .. " " .. e.recipe_name) end
function event_combine_validate(e)
  e.self:Message(2, e.recipe_id .. " " .. e.validate_type .. " " .. e.zone_id .. " " .. e.tradeskill_id)
  return 1
end
function event_player_pickup(e) e.self:Message(3, "pick " .. e.item:GetID() .. " " .. e.item:GetName()) end
function event_fish_success(e) e.self:Message(4, "fish " .. e.item:GetID()) end
function event_zone(e) e.self:Message(5, e.from_zone_id .. " " .. e.zone_id .. " " .. e.instance_version) end
function event_level_up(e) e.self:Message(6, "up " .. e.levels_gained) end
function event_memorize_spell(e) e.self:Message(11, e.slot_id .. " " .. e.spell_id .. " " .. e.spell:ID()) end
function event_level_down(e) e.self:Message(12, "down " .. e.levels_lost) end
function event_exp_gain(e) e.self:Message(13, "exp " .. e.exp_gained) end
function event_connect(e) e.self:Message(7, e.last_login .. " " .. e.seconds_since_last_login .. " " .. tostring(e.is_first_login)) end
function event_skill_up(e) e.self:Message(8, e.skill_id .. " " .. e.skill_value .. " " .. e.skill_max .. " " .. e.is_tradeskill) end
function event_language_skill_up(e) e.self:Message(9, e.skill_id .. " " .. e.skill_value .. " " .. e.skill_max) end
function event_consider(e) e.self:Message(10, e.entity_id .. " " .. tostring(e.other:IsNPC())) return 1 end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_player_ex(Event::CombineSuccess, CLIENT, "Frying Pan", 77, None, None);
    let r = q.event_player_ex(
        Event::CombineValidate,
        CLIENT,
        "check_zone 202",
        77,
        None,
        None,
    );
    assert_eq!(r, 1);
    let it = ItemInfo {
        id: 55,
        name: "Rock".into(),
        ..Default::default()
    };
    q.event_player_ex(Event::PlayerPickup, CLIENT, "55", 9, Some(&it), None);
    q.event_player_ex(Event::FishSuccess, CLIENT, "", 55, Some(&it), None);
    q.event_player_ex(Event::Zone, CLIENT, "1 0 0 2 0 0", 0, None, None);
    q.event_player_ex(Event::LevelUp, CLIENT, "2", 0, None, None);
    q.event_player_ex(Event::Connect, CLIENT, "1000 50 1", 0, None, None);
    q.event_player_ex(Event::MemorizeSpell, CLIENT, "3 2000", 0, None, None);
    q.event_player_ex(Event::LevelDown, CLIENT, "1", 0, None, None);
    q.event_player_ex(Event::ExpGain, CLIENT, "500", 0, None, None);
    q.event_player_ex(Event::SkillUp, CLIENT, "7 12 200 0", 0, None, None);
    q.event_player_ex(Event::LanguageSkillUp, CLIENT, "3 5 100", 0, None, None);
    let r = q.event_player_ex(
        Event::Consider,
        CLIENT,
        "7",
        0,
        None,
        Some(EntRef::npc(NPC)),
    );
    assert_eq!(r, 1);
    assert_eq!(
        host.calls(),
        vec![
            format!("message {CLIENT} 1 ok 77 Frying Pan"),
            format!("message {CLIENT} 2 77 check_zone 202 -1"),
            format!("message {CLIENT} 3 pick 55 Rock"),
            format!("message {CLIENT} 4 fish 55"),
            format!("message {CLIENT} 5 1 2 0"),
            format!("message {CLIENT} 6 up 2"),
            format!("message {CLIENT} 7 1000 50 true"),
            format!("message {CLIENT} 11 3 2000 2000"),
            format!("message {CLIENT} 12 down 1"),
            format!("message {CLIENT} 13 exp 500"),
            format!("message {CLIENT} 8 7 12 200 0"),
            format!("message {CLIENT} 9 3 5 100"),
            format!("message {CLIENT} 10 7 true"),
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

/// `QuestManager::spawn2` makes the NPC at once in the C++: the entity list finds it by the id the script holds
/// (a death script that spawns a marker NPC and takes it back by `GetNPCByID(spawned:GetID())` to set its entity variables).
#[test]
fn an_npc_spawned_in_the_event_is_found_by_its_id_in_that_event() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local list = eq.get_entity_list()
  if e.message == "later" then
    -- the next event: what the first one spawned is the zone's to list now, not reserved any more
    e.self:Say(tostring(list:IsMobSpawnedByNpcTypeID(8)) .. " " .. eq.count_spawned_npcs({8}) .. " " .. tostring(list:GetNPCByNPCTypeID(8).valid))
    return
  end
  local a = eq.spawn2(8, 0, 0, 1, 2, 3, 4)
  local n = list:GetNPCByID(a:GetID())
  local m = list:GetMobID(a:GetID())
  local g = list:GetMob(a:GetID())
  e.self:Say(tostring(n.valid) .. " " .. n:GetID() .. " " .. tostring(m.valid) .. " " .. tostring(list:GetNPCByID(5555).valid)
    .. " " .. tostring(g.valid))
  e.self:Say(tostring(list:IsMobSpawnedByNpcTypeID(8)) .. " " .. eq.count_spawned_npcs({8}) .. " " .. tostring(eq.is_npc_spawned({8})))
  e.self:Say(tostring(list:GetNPCByNPCTypeID(8).valid) .. " " .. tostring(list:GetMobByNpcTypeID(8):GetID()))
  n:Say("found")
end"#,
    );
    host.next_spawn.set(900);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "later",
        0,
        &[],
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec![
            "say 7 true 900 true false true None",
            "say 7 true 1 true None",
            "say 7 true 900 None",
            "say 900 found None",
            "say 7 false 0 false None"
        ]
    );
}

#[test]
fn get_spawn_condition_and_toggle_spawn_event() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.get_spawn_condition("cauldron", 0, 1) .. "")
  eq.toggle_spawn_event(5, true)
  eq.toggle_spawn_event(6, false, true, true)
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("2"), "{:?}", host.calls());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::ToggleSpawnEvent {
                event_id: 5,
                enabled: true,
                strict: false,
                reset_base: false
            },
            HostAction::ToggleSpawnEvent {
                event_id: 6,
                enabled: false,
                strict: true,
                reset_base: true
            }
        ]
    );
}

#[test]
fn event_tick_and_corpse_delete() {
    let (q, host, _d) = setup(
        r#"function event_tick(e)
  eq.get_entity_list():GetCorpseByID(20):Delete()
  e.self:Delete()
end"#,
    );
    host.add_mob(20, EntKind::Corpse, "a rat's corpse", [0.0; 4]);
    assert_eq!(Event::from_id(80), Some(Event::Tick));
    q.event_npc(Event::Tick, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // Delete on a mob that is not a corpse does nothing
    assert_eq!(
        host.actions(),
        vec![HostAction::CorpseDelete { corpse: 20 }]
    );
}

#[test]
fn damage_click_object_drop_target_and_skill_events_fill_their_tables() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_damage_taken(e)
  e.self:Message(1, e.entity_id .. " " .. e.damage .. " " .. e.spell_id .. " " .. e.skill_id .. " " .. tostring(e.is_damage_shield)
    .. " " .. tostring(e.is_avoidable) .. " " .. e.buff_slot .. " " .. tostring(e.is_buff_tic) .. " " .. e.special_attack
    .. " " .. e.other:GetID())
  return 4
end
function event_click_object(e) e.self:Message(2, "obj " .. e.object:GetItemID() .. " " .. e.object:GetModelName()) end
function event_drop_item_client(e)
  e.self:Message(3, e.slot_id .. " " .. e.item_id .. " " .. e.item_name .. " " .. e.quantity .. " " .. e.spell_id .. " " .. e.item:AC())
  return 1
end
function event_destroy_item_client(e) e.self:Message(4, e.item_id .. " " .. e.item_name .. " " .. e.quantity .. " " .. e.item:GetID()) end
function event_target_change(e) e.self:Message(5, "t " .. tostring(e.other.valid)) end
function event_use_skill(e) e.self:Message(6, e.skill_id .. " " .. e.skill_level) end"#,
    );
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_damage_given(e) e.self:Say("gave " .. e.damage .. " to " .. e.entity_id .. " " .. e.other:GetID()) end
function event_slay(e) e.self:Say("slew " .. e.other:GetID()) end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    let r = q.event_player_ex(
        Event::DamageTaken,
        CLIENT,
        "7 30 65535 8 0 1 -1 0 0",
        0,
        None,
        Some(EntRef::npc(NPC)),
    );
    assert_eq!(r, 4);
    q.event_player_ex(Event::ClickObject, CLIENT, "20", 3, None, None);
    let it = ItemInfo {
        id: 100,
        name: "Rock".into(),
        charges: 5,
        stackable: true,
        ..Default::default()
    };
    let r = q.event_player_ex(Event::DropItemClient, CLIENT, "13", 13, Some(&it), None);
    assert_eq!(r, 1);
    q.event_player_ex(Event::DestroyItemClient, CLIENT, "", 0, Some(&it), None);
    q.event_player_ex(Event::TargetChange, CLIENT, "", 0, None, None);
    q.event_player_ex(Event::UseSkill, CLIENT, "7 150", 0, None, None);
    q.event_npc(
        Event::DamageGiven,
        NPC,
        Some(EntRef::client(CLIENT)),
        "3 30 0 1 0 1 -1 0 0",
        0,
        &[],
    );
    q.event_npc(
        Event::NpcSlay,
        NPC,
        Some(EntRef::client(CLIENT)),
        "",
        0,
        &[],
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec![
            format!("message {CLIENT} 1 7 30 65535 8 false true -1 false 0 {NPC}"),
            format!("message {CLIENT} 2 obj 1234 IT63_ACTORDEF"),
            format!("message {CLIENT} 3 13 100 Rock 5 0 40"),
            format!("message {CLIENT} 4 100 Rock 5 100"),
            format!("message {CLIENT} 5 t false"),
            format!("message {CLIENT} 6 7 150"),
            format!("say {NPC} gave 30 to 3 {CLIENT} None"),
            format!("say {NPC} slew {CLIENT} None"),
        ]
    );
}

#[test]
fn crystal_alt_currency_respawn_and_charm_events_carry_their_arguments() {
    let d = Dir::new();
    d.put(
        "testzone/player_v0.lua",
        r#"function event_crystal_gain(e)
  e.self:Message(1, "g " .. e.ebon_amount .. "," .. e.radiant_amount .. "," .. tostring(e.is_reclaim))
end
function event_crystal_loss(e)
  e.self:Message(2, "l " .. e.ebon_amount .. "," .. e.radiant_amount .. "," .. tostring(e.is_reclaim))
end
function event_alt_currency_gain(e) e.self:Message(3, "a " .. e.currency_id .. "," .. e.amount .. "," .. e.total) end
function event_alt_currency_loss(e) e.self:Message(4, "b " .. e.currency_id .. "," .. e.amount .. "," .. e.total) end
function event_respawn(e) e.self:Message(5, "r " .. e.option .. "," .. tostring(e.resurrect)) end
function event_read_item(e)
  e.self:Message(6, "book " .. e.text_file .. "|" .. e.book_text .. "|" .. e.item_id .. "," .. e.slot_id .. "," .. e.target_id .. "," .. e.type .. "," .. tostring(e.can_scribe) .. "," .. e.item:GetID())
end"#,
    );
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_charm_start(e) e.self:Say("start " .. e.other:GetName()) end
function event_charm_end(e) e.self:Say("end " .. e.other:GetName()) end
function event_payload(e) e.self:Say("pay " .. e.payload_id .. ":" .. e.payload_value) end"#,
    );
    let (q, h) = engine(&d);
    q.event_player(Event::CrystalGain, CLIENT, "5 0 1", 0);
    q.event_player(Event::CrystalLoss, CLIENT, "0 2 0", 0);
    q.event_player(Event::AltCurrencyGain, CLIENT, "7 30 130", 0);
    q.event_player(Event::AltCurrencyLoss, CLIENT, "7 10 120", 0);
    q.event_player_ex(Event::Respawn, CLIENT, "2", 1, None, None);
    let item = ItemInfo {
        id: 1001,
        ..Default::default()
    };
    q.event_player_ex(
        Event::ReadItem,
        CLIENT,
        "raw text\u{1}0 1 23 -1 1\u{1}shown text",
        1001,
        Some(&item),
        None,
    );
    q.event_npc(
        Event::CharmStart,
        NPC,
        Some(EntRef::client(CLIENT)),
        "",
        0,
        &[],
    );
    q.event_npc(
        Event::CharmEnd,
        NPC,
        Some(EntRef::client(CLIENT)),
        "",
        0,
        &[],
    );
    q.event_npc(Event::Payload, NPC, None, "42 hello there", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = h.calls();
    for want in [
        "message 3 1 g 5,0,true",
        "message 3 2 l 0,2,false",
        "message 3 3 a 7,30,130",
        "message 3 4 b 7,10,120",
        "message 3 5 r 2,true",
        "message 3 6 book raw text|shown text|1001,23,-1,1,true,1001",
    ] {
        assert!(calls.contains(&want.to_string()), "{want}: {calls:?}");
    }
    assert!(
        calls.contains(&"say 7 pay 42:hello there None".to_string()),
        "{calls:?}"
    );
    assert!(
        calls.iter().filter(|c| c.starts_with("say 7")).count() == 3,
        "{calls:?}"
    );
}

#[test]
fn w4e_entity_variable_events_are_raised_before_the_change() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetEntityVariable("k", "1")
  e.self:SetEntityVariable("k", "2")
  e.self:DeleteEntityVariable("k")
  e.self:DeleteEntityVariable("k")
  e.self:SetEntityVariable("", "x")
end
function event_entity_variable_set(e)
  e.self:Emote("set " .. e.variable_name .. "=" .. e.variable_value .. " now " .. e.self:GetEntityVariable("k"))
end
function event_entity_variable_update(e)
  e.self:Emote("upd " .. e.variable_name .. " " .. e.old_value .. ">" .. e.new_value .. " now " .. e.self:GetEntityVariable("k"))
end
function event_entity_variable_delete(e)
  e.self:Emote("del " .. e.variable_name .. "=" .. e.variable_value .. " now " .. e.self:GetEntityVariable("k"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec![
            "emote 7 set k=1 now ",
            "emote 7 upd k 1>2 now 1",
            "emote 7 del k=2 now 2",
        ]
    );
}

#[test]
fn w4e_player_events_merchant_open_use_skill_and_aa_loss_get_their_arguments() {
    let d = Dir::new();
    d.put("testzone/Guard-Bob.lua", "function event_say(e) end");
    d.put(
        "testzone/player.lua",
        r#"function event_merchant_open(e) e.self:Message(1, "open " .. e.other:GetName()) end
function event_use_skill(e) e.self:Message(2, "skill " .. e.skill_id .. " " .. e.skill_level) end
function event_aa_loss(e) e.self:Message(3, "loss " .. e.aa_lost) end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(7, EntKind::Npc, "Guard_Bob00", [0.0; 4]);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_player_ex(
        Event::MerchantOpen,
        CLIENT,
        "",
        0,
        None,
        Some(EntRef::npc(NPC)),
    );
    q.event_player(Event::UseSkill, CLIENT, "8 120", 0);
    q.event_player(Event::AaLoss, CLIENT, "5", 0);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls();
    assert!(calls.iter().any(|c| c.contains("open mob7")), "{calls:?}");
    assert!(calls.iter().any(|c| c.contains("skill 8 120")), "{calls:?}");
    assert!(calls.iter().any(|c| c.contains("loss 5")), "{calls:?}");
}

/// The player events of the item clicks, the merchants and the augments hand a script the fields of the
/// C++ `handle_player_*` (`handle_player_item_click`, `_merchant`, `_merchant_presell`,
/// `_alt_currency_merchant`, `_augment_insert`, `_augment_remove`), and the item events those of
/// `handle_item_augment*` and `handle_item_proc`.
#[test]
fn item_click_merchant_and_augment_events_fill_their_tables() {
    let d = Dir::new();
    d.put(
        "global/player.lua",
        r#"function event_item_click_client(e)
  e.self:Message(1, "click " .. e.slot_id .. " " .. e.item_id .. " " .. e.item_name .. " " .. e.spell_id .. " " .. e.item:GetID())
end
function event_item_click_cast_client(e) e.self:Message(2, "cast " .. e.slot_id .. " " .. e.item_id) return 5 end
function event_merchant_buy(e)
  e.self:Message(3, "buy " .. e.npc_id .. " " .. e.merchant_id .. " " .. e.item_id .. " " .. e.item_quantity .. " " .. e.item_cost)
end
function event_merchant_sell(e)
  e.self:Message(4, "sell " .. e.npc_id .. " " .. e.merchant_id .. " " .. e.item_id .. " " .. e.item_quantity .. " " .. e.item_cost)
end
function event_merchant_presell(e)
  e.self:Message(5, "presell " .. e.slot_id .. " " .. e.item_id .. " " .. e.item_type .. " " .. e.other:GetID() .. " " .. e.item:GetID())
  return -1
end
function event_alt_currency_merchant_buy(e)
  e.self:Message(6, "abuy " .. e.currency_id .. " " .. e.npc_id .. " " .. e.merchant_id .. " " .. e.item_id .. " " .. e.item_cost)
end
function event_alt_currency_merchant_sell(e)
  e.self:Message(7, "asell " .. e.currency_id .. " " .. e.npc_id .. " " .. e.merchant_id .. " " .. e.item_id .. " " .. e.item_cost)
end
function event_augment_insert_client(e)
  e.self:Message(8, "ins " .. e.item_id .. " " .. e.item_slot .. " " .. e.augment_id .. " " .. e.augment_slot .. " " .. e.item:GetID() .. " " .. e.augment:GetID())
end
function event_augment_remove_client(e)
  e.self:Message(9, "rem " .. e.item_id .. " " .. e.item_slot .. " " .. e.augment_id .. " " .. e.augment_slot .. " " .. tostring(e.destroyed) .. " " .. e.item:GetID() .. " " .. e.augment:GetID())
end"#,
    );
    d.put(
        "global/items/5001.lua",
        r#"function event_augment_item(e) e.owner:Message(10, "augmented " .. e.self:GetID() .. " " .. e.aug:GetID() .. " " .. e.slot_id) end
function event_unaugment_item(e) e.owner:Message(11, "unaugmented " .. e.aug:GetID() .. " " .. e.slot_id) end
function event_weapon_proc(e) e.owner:Message(12, "proc " .. e.target:GetID() .. " " .. tostring(e.spell.valid) .. " " .. e.spell:ID()) return 1 end"#,
    );
    d.put(
        "global/items/5002.lua",
        r#"function event_augment_insert(e) e.owner:Message(13, "inserted " .. e.self:GetID() .. " " .. e.item:GetID() .. " " .. e.slot_id) end
function event_augment_remove(e) e.owner:Message(14, "removed " .. e.item:GetID() .. " " .. e.slot_id .. " " .. tostring(e.destroyed)) end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    let it = |id: u32, name: &str| ItemInfo {
        id,
        name: name.into(),
        ..Default::default()
    };
    let (sword, aug) = (it(5001, "Sword"), it(5002, "Gem"));
    q.event_player_ex(Event::ItemClickClient, CLIENT, "23", 0, Some(&sword), None);
    let r = q.event_player_ex(
        Event::ItemClickCastClient,
        CLIENT,
        "24",
        0,
        Some(&sword),
        None,
    );
    assert_eq!(r, 5);
    q.event_player(Event::MerchantBuy, CLIENT, "11 22 33 2 400", 0);
    q.event_player(Event::MerchantSell, CLIENT, "11 22 34 1 50", 0);
    let r = q.event_player_ex(
        Event::MerchantPresell,
        CLIENT,
        "30 5001 2",
        0,
        Some(&sword),
        Some(EntRef::npc(NPC)),
    );
    assert_eq!(r, -1);
    q.event_player(Event::AltCurrencyMerchantBuy, CLIENT, "5 11 22 33 70", 0);
    q.event_player(Event::AltCurrencyMerchantSell, CLIENT, "5 11 22 33 9", 0);
    q.set_extra_items(vec![sword.clone(), aug.clone()]);
    q.event_player(Event::AugmentInsertClient, CLIENT, "5001 -1 5002 0", 0);
    q.event_player(Event::AugmentRemoveClient, CLIENT, "5001 23 5002 0 1", 0);
    q.set_extra_items(vec![aug.clone()]);
    let c = Some(EntRef::client(CLIENT));
    q.event_item(Event::AugmentItem, c, &sword, "5001", "", 0, 0, None);
    q.event_item(Event::UnaugmentItem, c, &sword, "5001", "", 2, 0, None);
    q.set_extra_items(vec![sword.clone()]);
    q.event_item(Event::AugmentInsert, c, &aug, "5002", "", 0, 0, None);
    q.event_item(Event::AugmentRemove, c, &aug, "5002", "1", 3, 0, None);
    q.set_extra_items(vec![]);
    let r = q.event_item(
        Event::WeaponProc,
        c,
        &sword,
        "5001",
        "",
        2000,
        0,
        Some(EntRef::npc(NPC)),
    );
    assert_eq!(r.0, 1);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls();
    let m = |n: u32, t: &str| format!("message {CLIENT} {n} {t}");
    for want in [
        m(1, "click 23 5001 Sword 0 5001"),
        m(2, "cast 24 5001"),
        m(3, "buy 11 22 33 2 400"),
        m(4, "sell 11 22 34 1 50"),
        m(5, &format!("presell 30 5001 2 {NPC} 5001")),
        m(6, "abuy 5 11 22 33 70"),
        m(7, "asell 5 11 22 33 9"),
        m(8, "ins 5001 -1 5002 0 5001 5002"),
        m(9, "rem 5001 23 5002 0 true 5001 5002"),
        m(10, "augmented 5001 5002 0"),
        m(11, "unaugmented 5002 2"),
        m(13, "inserted 5002 5001 0"),
        m(14, "removed 5001 3 true"),
    ] {
        assert!(calls.contains(&want), "{want} missing from {calls:?}");
    }
    // the weapon proc: the target, and the proc's spell
    assert!(
        calls
            .iter()
            .any(|c| c.as_str() == m(12, &format!("proc {NPC} true 2000"))),
        "{calls:?}"
    );
}
