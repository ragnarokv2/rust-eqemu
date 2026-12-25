//! Tests: zones, spawns, doors and world calls.

use super::*;

#[test]
fn doors_are_found_read_and_changed() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local el = eq.get_entity_list()
  local d = el:FindDoor(15)
  e.self:Say(d:GetDoorID() .. "," .. d:GetOpenType() .. "," .. d:GetLockPick() .. "," .. d:GetX() .. "," .. d:GetHeading())
  d:SetLockPick(0)
  d:SetKeyItem(9)
  d:ForceOpen(e.self)
  el:GetDoorsByDoorID(15):ForceClose(e.self, true)
  local none = el:FindDoor(99)
  none:SetLockPick(1)
  e.self:Say(none:GetDoorID() .. "," .. none:GetLockPick())
  local ids = {}
  for door in el:GetDoorsList().entries do ids[#ids + 1] = door:GetDoorID() end
  e.self:Say(table.concat(ids, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(c[0].contains("15,58,100,1,4"), "{c:?}");
    assert!(c[1].contains("0,0"), "{c:?}");
    assert!(c[2].contains("12,15"), "{c:?}");
    use crate::DoorOp as D;
    let door = |op| HostAction::DoorOp { door_id: 15, op };
    assert_eq!(
        host.actions(),
        vec![
            door(D::SetLockPick(0)),
            door(D::SetKeyItem(9)),
            door(D::ForceOpen {
                sender: 7,
                alt: false
            }),
            door(D::ForceClose {
                sender: 7,
                alt: true
            }),
        ]
    );
}

#[test]
fn get_zone_getters_take_the_zone_slot_and_version() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({eq.get_zone_fog_red(5), eq.get_zone_fog_red(5, 2), eq.get_zone_fog_red(5, 2, 1),
    eq.get_zone_minimum_level(5), eq.get_zone_minimum_level(5, 3), eq.get_zone_note(7), eq.get_zone_sky(5)}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("500,520,521,50,53,z7,0"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn cross_zone_and_world_wide_functions_queue_one_packet_each() {
    use crate::cz_api::{CzMsg, CzWhat, CzWho};
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  eq.cross_zone_message_player_by_name(15, "Bob", "hi")
  eq.cross_zone_signal_client_by_char_id(101, 7)
  eq.cross_zone_signal_npc_by_npctype_id(55, 8)
  eq.cross_zone_update_activity_by_group_id(3, 1000, 2, 4)
  eq.cross_zone_move_player_by_guild_id(9, "bazaar", 1, 2, 3)
  eq.world_wide_signal_client(5, 10, 200)
  eq.world_wide_marquee(1, 2, 3, 4, 5, "boom")
  eq.cross_zone_nothing(1)
end"#,
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    let got: Vec<CzMsg> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::CrossZone(m) => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(got.len(), 7);
    assert_eq!(
        got[0],
        CzMsg {
            who: CzWho::Name("Bob".into()),
            what: CzWhat::Message {
                typ: 15,
                text: "hi".into()
            }
        }
    );
    assert_eq!(got[1].who, CzWho::Character(101));
    assert_eq!(got[2].who, CzWho::Npc(55));
    assert_eq!(got[3].who, CzWho::Group(3));
    assert!(matches!(
        got[3].what,
        CzWhat::Task {
            sub: 1,
            task: 1000,
            sub_id: 2,
            count: 4,
            ..
        }
    ));
    assert_eq!(got[4].who, CzWho::Guild(9));
    assert_eq!(got[5].who, CzWho::Status { min: 10, max: 200 });
    assert!(matches!(got[6].what, CzWhat::Marquee { duration: 5, .. }));
}

#[test]
fn discord_send_and_spawn_from_spawn2_queue_their_host_actions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.discord_send("ooc", "All hail")
  eq.spawn_from_spawn2(1234)
end"#,
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::DiscordSend {
                webhook: "ooc".into(),
                message: "All hail".into()
            },
            A::SpawnFromSpawn2 { spawn2_id: 1234 },
        ]
    );
}

#[test]
fn zone_graveyard_calls_ask_the_graveyard_row() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local z = eq.get_zone()
  e.self:Say(tostring(z:HasGraveyard()) .. z:GetGraveyardZoneID() .. "," .. z:GetGraveyardX() .. z:GetGraveyardHeading())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.data_log
            .borrow()
            .iter()
            .any(|l| l.contains("graveyard"))
    );
    assert!(
        host.calls().join("|").contains("false0,00"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn eq_world_calls_of_the_initiator_and_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.marquee(4, "Hi")
  eq.marquee(5, 600, 1, 2, 3, "Long")
  eq.zone("qeynos2")
  eq.zone_group("qeynos")
  eq.zone_raid("qeynos3")
  eq.whisper("psst")
  eq.rain(2)
  eq.snow(1)
  eq.set_sky(7)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let marquees: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::Marquee {
                typ,
                priority,
                fade_in,
                fade_out,
                duration,
                text,
                ..
            } => Some((
                *typ,
                *priority,
                *fade_in,
                *fade_out,
                *duration,
                text.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        marquees,
        vec![
            (4, 510, 0, 3000, 3000, "Hi".to_string()),
            (5, 600, 1, 2, 3, "Long".to_string())
        ]
    );
    let scopes: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::Act {
                id,
                op: crate::ActOp::MoveZone { zone, scope, .. },
            } => Some((*id, zone.clone(), *scope)),
            _ => None,
        })
        .collect();
    assert_eq!(
        scopes,
        vec![
            (CLIENT, "qeynos2".to_string(), 0),
            (CLIENT, "qeynos".to_string(), 1),
            (CLIENT, "qeynos3".to_string(), 2)
        ]
    );
    let zone_sets: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::ZoneSet { key, value } => Some((*key, *value)),
            _ => None,
        })
        .collect();
    assert_eq!(zone_sets, vec![("rain", 2), ("rain", 1), ("sky", 7)]);
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains(&format!("message {CLIENT} 315 Guard Bob whispers, 'psst'"))),
        "{:?}",
        host.calls()
    );
}

/// `QuestManager::spawn2` / `unique_spawn` for a type `LoadNPCTypesData` does not give: nil, nothing spawned.
/// Before, the call answered nil and still queued the spawn.
#[test]
fn a_refused_spawn_is_nil_and_not_queued() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.spawn2(404, 0, 0, 1, 2, 3, 4).valid) .. tostring(eq.unique_spawn(404, 0, 0, 1, 2, 3, 4).valid))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.actions(), vec![]);
    assert_eq!(host.calls(), vec!["say 7 falsefalse None"]);
}

#[test]
fn create_door_and_ground_object_from_model_return_the_reserved_id() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local a = eq.create_door("DOOR1", 1, 2, 3, 4)
  local b = eq.create_door("DOOR2", 1, 2, 3, 4, 5, 60)
  local c = eq.create_ground_object_from_model("BOX", 5, 6, 7, 8, 2, 1000)
  e.self:Say(a .. "," .. b .. "," .. c)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let doors: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::CreateDoor {
                entity_id,
                model,
                pos,
                open_type,
                size,
            } => Some((*entity_id, model.clone(), pos[3] as i32, *open_type, *size)),
            _ => None,
        })
        .collect();
    assert_eq!(
        doors,
        vec![
            (900, "DOOR1".to_string(), 4, 58, 100),
            (900, "DOOR2".to_string(), 4, 5, 60)
        ]
    );
    assert!(acts.iter().any(|a| matches!(a, HostAction::CreateModelObject { model, kind: 2, decay_ms: 1000, .. } if model == "BOX")));
    assert!(
        host.calls().join("|").contains("say 7 900,900,900"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn stat_bonuses_object_answers_every_getter() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local i, s, a = e.other:GetItemBonuses(), e.other:GetSpellBonuses(), e.other:GetAABonuses()
  local n = e.self:GetSpellBonuses()
  e.self:Say(i:AC() .. " " .. s:AC() .. " " .. a:AC() .. " " .. i:CriticalHitChance(3) .. " " .. i:CriticalHitChance(4)
    .. " " .. i:SkillDamageAmount(-1) .. " " .. i:SkillDamageAmount(5) .. " " .. i:SkillDamageAmount(99)
    .. " " .. tostring(i:Fearless()) .. " " .. tostring(s:Fearless()) .. " " .. i:AggroRange() .. " " .. i:ExtraAttackChance()
    .. " " .. n:AC() .. " " .. tostring(n.null) .. " " .. tostring(i.null) .. " " .. i:CriticalHitChance(-1))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls()[0],
        "say 7 10 11 12 7 0 99 0 0 false true 12.5 4 0 true false 0 None"
    );
}

#[test]
fn message_resume_respawn_and_wear_change() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.message(15, "familiar")
  eq.resume()
  eq.wear_change(7, 20)
  e.self:WearChange(8, 21, 3)
  eq.respawn(4142, 5)
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().contains(&"message 3 15 familiar".to_string()),
        "{:?}",
        host.calls()
    );
    let acts = host.actions();
    assert!(acts.contains(&HostAction::MobOp {
        id: 7,
        op: MobOp::ResumeWandering
    }));
    assert!(acts.contains(&HostAction::MobOp {
        id: 7,
        op: MobOp::Set {
            key: "wear_change",
            args: [7.0, 20.0, 0.0, 0.0]
        }
    }));
    assert!(acts.contains(&HostAction::MobOp {
        id: 7,
        op: MobOp::Set {
            key: "WearChange",
            args: [8.0, 21.0, 3.0, 0.0]
        }
    }));
    // respawn: the replacement spawns where the owner stands, then the owner leaves without a timer
    let spawn = acts.iter().position(|a| {
        matches!(
            a,
            HostAction::Spawn {
                npc_type: 4142,
                grid: 5,
                ..
            }
        )
    });
    let depop = acts.iter().position(|a| {
        *a == HostAction::Depop {
            id: 7,
            start_timer: false,
        }
    });
    assert!(spawn.is_some() && spawn < depop, "{acts:?}");
}

#[test]
fn is_door_open_reads_the_doors_state() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.is_door_open(12)) .. tostring(eq.is_door_open(15)) .. tostring(eq.is_door_open(99)))
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.starts_with("say 7 truefalsefalse ")),
        "{:?}",
        host.calls()
    );
}

/// Zone:GetZoneDescription names the process, the zone and its instance.
/// Before, the method was missing.
#[test]
fn zone_description() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.get_zone():GetZoneDescription())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let want = format!(
        "PID ({}) Test Zone (77) (Instance ID 3)",
        std::process::id()
    );
    assert!(host.calls().join("|").contains(&want), "{:?}", host.calls());
}

/// Zone:Despawn force-despawns the spawn point of that id. Before, the method was missing.
#[test]
fn zone_despawn_forces_the_spawn_point() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.get_zone():Despawn(42)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().contains(&HostAction::SpawnOp {
        spawn2_id: 42,
        op: crate::SpawnOp::ForceDespawn,
    }));
}

/// Spawn:LoadGrid asks the zone to give the point's NPC its grid. Before, the method was missing.
#[test]
fn spawn_load_grid() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:GetSpawn():LoadGrid()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().iter().any(|a| matches!(
        a,
        HostAction::SpawnOp {
            op: crate::SpawnOp::LoadGrid,
            ..
        }
    )));
}

/// eq.update_zone_header(type, value): the zone sets the header field. Before, the function did not exist.
#[test]
fn update_zone_header_asks_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.update_zone_header("fog_red", "200")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::UpdateZoneHeader {
            key: "fog_red".into(),
            value: "200".into()
        }]
    );
}

/// eq.add_spawn_point(table): the required fields, the optional ones defaulted; a table without a required
/// field does nothing. eq.remove_spawn_point(id) asks the zone. Before, neither function existed.
#[test]
fn add_and_remove_spawn_point_ask_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.add_spawn_point({spawn2_id = 9, spawngroup_id = 5, x = 1, y = 2, z = 3, heading = 4, respawn = 60,
    variance = 0, grid = 7, enabled = false})
  eq.add_spawn_point({spawn2_id = 9, spawngroup_id = 5, x = 1, y = 2, z = 3, heading = 4, respawn = 60})
  eq.remove_spawn_point(9)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::AddSpawnPoint {
                spawn2_id: 9,
                spawngroup_id: 5,
                pos: [1.0, 2.0, 3.0, 4.0],
                respawn: 60,
                variance: 0,
                timeleft: 0,
                grid: 7,
                path_when_zone_idle: false,
                condition_id: 0,
                condition_min_value: 0,
                enabled: false,
                animation: 0,
            },
            HostAction::ZoneSet {
                key: "remove_spawn_point",
                value: 9
            }
        ]
    );
}

/// Client:ShowZoneShardMenu asks the zone for the shard menu. Before, the method was missing.
#[test]
fn show_zone_shard_menu_asks_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:ShowZoneShardMenu()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().contains(&HostAction::MobOp {
        id: CLIENT,
        op: MobOp::ShowZoneShardMenu,
    }));
}
