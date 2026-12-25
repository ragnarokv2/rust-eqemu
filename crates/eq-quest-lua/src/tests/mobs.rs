//! Tests: mob and NPC methods.

use super::*;

#[test]
fn mob_state_reads_come_from_the_snapshot_bits() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local m = e.self
  e.other:Message(1, table.concat({tostring(m:IsRooted()), tostring(m:IsStunned()),
    tostring(m:IsFeared()), tostring(m:IsMezzed()), tostring(m:IsSilenced()),
    tostring(m:IsAmnesiad()), tostring(m:DivineAura()), tostring(m:IsEnraged())}, " "))
  e.other:Message(2, table.concat({e.other:GetWeight(), tostring(e.other:Hungry()), tostring(e.other:Thirsty())}, " "))
end"#,
    );
    host.rules
        .borrow_mut()
        .insert("Character:EnableFoodRequirement".into(), "true".into());
    {
        let mut mobs = host.mobs.borrow_mut();
        let c = mobs.get_mut(&3).unwrap();
        (c.weight, c.hunger, c.thirst) = (123, 3000, 3001);
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    host.mobs.borrow_mut().get_mut(&7).unwrap().state =
        crate::STATE_ROOTED | crate::STATE_MEZZED | crate::STATE_ENRAGED;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    let calls = host.calls();
    assert!(
        calls[0].ends_with("false false false false false false false false"),
        "{calls:?}"
    );
    assert!(
        calls[1].ends_with("123 true false"),
        "weight, hungry at 3000, thirst above it: {calls:?}"
    );
    assert!(
        calls[2].ends_with("true false false true false false false true"),
        "{calls:?}"
    );
}

#[test]
fn mob_reads_come_from_the_snapshot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local o = e.other
  e.self:Say(string.format("%d %d %d %d %s %s %s", e.self:GetX(), e.self:GetY(), e.self:GetZ(),
    e.self:GetHeading(), e.self:GetCleanName(), tostring(o:IsClient()), tostring(e.self:IsNPC())))
  e.self:Say(tostring(e.self:GetHPRatio()) .. " " .. e.self:GetMaxHP() .. " " .. tostring(o:HasItem(1002)) ..
    " " .. tostring(o:HasItem(5)))
  e.self:Say(tostring(o:CastToNPC():GetID()) .. " " .. tostring(e.self:CastToClient():IsClient()))
  e.self:Say(string.format("%.1f", e.self:CalculateDistance(10, 20, 33)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(
        host.calls(),
        vec![
            "say 7 10 20 30 128 Guard Bob true true None",
            "say 7 50 80 true false None",
            // a client is not an NPC and an NPC is not a client: null objects, ID() 0
            "say 7 0 false None",
            "say 7 3.0 None",
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn proximity_anim_running_and_stat_calls_queue_actions() {
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  eq.set_proximity(1, 2, 3, 4)
  eq.set_proximity(1, 2, 3, 4, 5, 6, true)
  eq.set_anim(200, 1)
  e.self:SetRunning(true)
  e.self:ModifyNPCStat("ac", "50")
  eq.clear_proximity()
  eq.enable_proximity_say()
end
function event_proximity_say(e) e.self:Say("heard " .. e.message) end"#,
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(
        host.actions(),
        vec![
            HostAction::SetProximity {
                npc: 7,
                min: [1.0, 3.0, -999999.0],
                max: [2.0, 4.0, 999999.0],
                say: false
            },
            HostAction::SetProximity {
                npc: 7,
                min: [1.0, 3.0, 5.0],
                max: [2.0, 4.0, 6.0],
                say: true
            },
            HostAction::SetAnim {
                npc_type: 200,
                anim: 1
            },
            HostAction::SetRunning {
                id: 7,
                running: true
            },
            HostAction::ModifyNpcStat {
                id: 7,
                stat: "ac".into(),
                value: "50".into()
            },
            HostAction::ClearProximity { npc: 7 },
            HostAction::ProximitySay { enable: true },
        ]
    );
    q.event_npc(
        Event::ProximitySay,
        NPC,
        Some(EntRef::client(CLIENT)),
        "hail",
        0,
        &[],
    );
    assert_eq!(host.calls(), vec!["say 7 heard hail None"]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn do_anim_and_create_ground_object_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:DoAnim(29)
  e.self:DoAnim(8, 20, true, 0)
  eq.do_anim(36)
  eq.create_ground_object(84090, 1.5, 2.5, 3.5, 4.5, 60000)
  eq.create_ground_object(84091, 5, 6, 7, 8)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::DoAnim {
                id: 7,
                anim: 29,
                speed: 0
            },
            A::DoAnim {
                id: 7,
                anim: 8,
                speed: 20
            },
            A::DoAnim {
                id: 7,
                anim: 36,
                speed: 0
            },
            A::CreateGroundObject {
                item: 84090,
                pos: [1.5, 2.5, 3.5, 4.5],
                decay_ms: 60000
            },
            A::CreateGroundObject {
                item: 84091,
                pos: [5.0, 6.0, 7.0, 8.0],
                decay_ms: 300_000
            },
        ]
    );
}

#[test]
fn mob_state_changes_reach_the_host_as_mob_ops() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetSpecialAbility(5, 1)
  e.self:SetSpecialAbilityParam(5, 1, 20)
  e.self:ModSkillDmgTaken(-1, -20)
  e.self:TempName("Bob")
  e.self:TempName()
  e.self:SetBodyType(3)
  e.self:ChangeSize(8.5, true)
  e.self:SaveGuardSpot()
  e.self:SaveGuardSpot(true)
  e.self:SaveGuardSpot(1, 2, 3, 4)
  eq.get_entity_list():MessageClose(e.self, true, 100, 15, "hi")
  eq.get_entity_list():FilteredMessageClose(e.self, false, 50, 15, 4, "yo")
  e.self:CloneAppearance(e.self, true)
  e.self:Say(tostring(e.self:GetSp2()) .. e.self:GetRaceName() .. e.self:GetClassName())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let op = |op| A::MobOp { id: 7, op };
    assert_eq!(
        host.actions(),
        vec![
            op(MobOp::SetSpecialAbility {
                ability: 5,
                level: 1
            }),
            op(MobOp::SetSpecialAbilityParam {
                ability: 5,
                param: 1,
                value: 20
            }),
            op(MobOp::ModSkillDmgTaken {
                skill: -1,
                value: -20
            }),
            op(MobOp::TempName(Some("Bob".into()))),
            op(MobOp::TempName(None)),
            op(MobOp::SetBodyType {
                bodytype: 3,
                overwrite_orig: false
            }),
            op(MobOp::ChangeSize {
                size: 8.5,
                unrestricted: true
            }),
            op(MobOp::SaveGuardSpot {
                pos: None,
                clear: false
            }),
            op(MobOp::SaveGuardSpot {
                pos: None,
                clear: true
            }),
            op(MobOp::SaveGuardSpot {
                pos: Some([1.0, 2.0, 3.0, 4.0]),
                clear: false
            }),
            A::MessageClose {
                sender: 7,
                skip_sender: true,
                dist: 100.0,
                ty: 15,
                msg: "hi".into()
            },
            op(MobOp::FilteredMessageClose {
                skip_sender: false,
                dist: 50.0,
                typ: 15,
                filter: 4,
                text: "yo".into()
            }),
            op(MobOp::CloneAppearance {
                other: 7,
                clone_name: true
            }),
        ]
    );
}

#[test]
fn grant_pet_name_change_is_a_host_action() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:GrantPetNameChange()
  e.other:SendPath(e.self)
end"#,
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
    assert_eq!(
        host.actions(),
        vec![
            HostAction::GrantPetNameChange { client: 3 },
            HostAction::SendPath {
                client: 3,
                target: Some(NPC)
            }
        ]
    );
}

#[test]
fn pet_names_and_max_stats_of_an_npc() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({e.self:GetPetTypeName(), eq.get_pet_type_name(255), eq.get_pet_type_name(9),
    eq.get_pet_command_name(4), eq.get_pet_command_name(99), e.self:GetMaxSTR(), tostring(e.self:IsBlind()), tostring(e.self:IsBot()),
    tostring(e.self:IsOfClientBot()), tostring(e.other:IsOfClientBotMerc())}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("Target Lock,None,UNKNOWN PET TYPE,Follow Me,UNKNOWN PET COMMAND,0,false,false,false,true"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn zone_name_weather_race_and_clock_functions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.get_zone_short_name_by_id(5) .. " " .. eq.get_zone_long_name_by_name("x") .. " "
    .. eq.get_zone_weather() .. " [" .. eq.get_race_name(1) .. "] " .. tostring(eq.clock() > 1e9))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("UNKNOWN UNKNOWN 0 [] true"));
}

#[test]
fn npc_stat_and_resist_getters_read_the_type_values() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.self:GetDEX() .. " " .. e.self:GetINT() .. " " .. e.self:GetMR() .. " " .. e.self:GetDR()
    .. " " .. e.self:GetCHA())
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            npc_stats: vec![("dex", 90.0), ("int", 70.0), ("mr", 30.0), ("dr", 12.0)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("90 70 30 12 0"));
}

#[test]
fn waypoint_getters_read_the_snapshot_and_set_current_wp_queues_an_op() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetCurrentWP(4)
  e.self:Say(e.self:GetWaypointX() .. " " .. e.self:GetWaypointY() .. " " .. e.self:GetWaypointZ()
    .. " " .. e.self:GetWaypointH() .. " " .. e.self:GetWaypointID() .. " " .. e.self:GetWaypointPause())
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            cur_wp: [1.0, 2.0, 3.0, 4.0],
            cur_wp_id: 7,
            cur_wp_pause: 30,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("1 2 3 4 7 30"));
    assert!(matches!(
        host.actions()[0],
        HostAction::MobOp {
            op: MobOp::SetCurrentWP(4),
            ..
        }
    ));
}

#[test]
fn send_illusion_packet_reads_its_table() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SendIllusionPacket({race = 128, gender = 1, texture = 5, size = 7.5, hairstyle = 2})
  e.self:SendIllusionPacket()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::Illusion {
            id: 7,
            args: crate::IllusionArgs {
                race: Some(128),
                gender: Some(1),
                texture: Some(5),
                size: Some(7.5),
                hairstyle: Some(2),
                ..Default::default()
            }
        }]
    );
}

#[test]
fn follow_and_stop_follow_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.follow(e.other:GetID())
  eq.follow(55, 20)
  eq.stop_follow()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let op = |op| A::MobOp { id: 7, op };
    assert_eq!(
        host.actions(),
        vec![
            op(MobOp::Follow {
                target: 3,
                distance: 10
            }),
            op(MobOp::Follow {
                target: 55,
                distance: 20
            }),
            op(MobOp::StopFollow),
        ]
    );
}

#[test]
fn expansion_checks_zone_time_target_global_and_attack_npc_type() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.is_dragons_of_norrath_enabled()) .. tostring(eq.is_classic_enabled()) ..
    tostring(eq.is_current_expansion_the_serpents_spine()) .. tostring(eq.is_current_expansion_classic()))
  local t = eq.get_zone_time()
  e.self:Say(t.zone_hour .. ":" .. t.zone_minute .. ":" .. t.zone_time)
  eq.target_global("g", 5, "M5", 100, 200, 2)
  eq.attack_npc_type(555)
  eq.attack_npc_type(999)
end"#,
    );
    host.add_mob(9, EntKind::Npc, "Victim", [0.0; 4]);
    host.mobs.borrow_mut().get_mut(&9).unwrap().npc_type_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    // the fake host has no Expansion rule: everything is on (EXPANSION_ALL), none is the current
    assert!(c[0].contains("truetruefalsefalse"), "{c:?}");
    assert!(c[1].contains("0:0:0"), "{c:?}");
    assert!(
        host.data_log
            .borrow()
            .iter()
            .any(|l| l.contains("GlobalSet")
                && l.contains("npc_id: 100")
                && l.contains("char_id: 200"))
    );
    assert!(
        host.actions()
            .contains(&HostAction::Attack { npc: 7, target: 9 })
    );
    assert!(
        c.iter()
            .any(|l| l.contains("I am unable to locate NPC type 999")),
        "{c:?}"
    );
}

#[test]
fn mob_wear_tint_haste_and_pet_state_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local m = e.self
  m:SetExtraHaste(5)
  m:SetExtraHaste(6, false)
  m:SendWearChange(2)
  m:SetSlotTint(1, 2, 3, 4)
  m:SetPetOrder(1)
  m:SetPetType(5)
  m:Say(m:GetRunspeed() .. "," .. m:GetWalkspeed() .. tostring(m:IsBerserk()) .. tostring(m:IsTargeted()))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args.map(|a| a as i64))),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            ("SetExtraHaste", [5, 1, 0, 0]),
            ("SetExtraHaste", [6, 0, 0, 0]),
            ("SendWearChange", [2, 0, 0, 0]),
            ("SetSlotTint", [1, 2, 3, 4]),
            ("SetPetOrder", [1, 0, 0, 0]),
            ("SetPetType", [5, 0, 0, 0]),
        ]
    );
}

#[test]
fn spawn_points_by_id_and_charmed() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local s = eq.get_entity_list():GetSpawnByID(36831)
  s:Repop(5)
  s:Repop()
  s:Depop()
  s:Reset()
  s:ForceDespawn()
  s:Enable()
  s:Disable()
  e.self:Say(s:GetID() .. tostring(e.self:Charmed()) .. tostring(s.valid) .. tostring(s.null) .. tostring(eq.get_entity_list():GetSpawnByID(9).valid))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use crate::SpawnOp as S;
    let ops: Vec<S> = host
        .actions()
        .into_iter()
        .map(|a| match a {
            HostAction::SpawnOp {
                spawn2_id: 36831,
                op,
            } => op,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            S::Repop(5),
            S::Repop(0),
            S::Depop,
            S::Reset,
            S::ForceDespawn,
            S::Enable(true),
            S::Enable(false)
        ]
    );
    assert!(
        host.calls()[0].contains("36831falsefalsetruetrue"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn a_resumed_npc_reports_it_and_spawns_nothing() {
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  local n = eq.spawn2(1001, 0, 0, 1, 2, 3, 4)
  e.self:Say(tostring(e.self:IsResumedFromZoneSuspend()) .. tostring(n.valid))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs
        .borrow_mut()
        .get_mut(&NPC)
        .unwrap()
        .resumed_from_suspend = true;
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        !host
            .actions()
            .iter()
            .any(|a| matches!(a, HostAction::Spawn { .. })),
        "{:?}",
        host.actions()
    );
    assert!(host.calls()[0].contains("truefalse"), "{:?}", host.calls());
}

#[test]
fn spawn2_hands_back_the_reserved_npc_and_walks_the_grid() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local a = eq.spawn2(8, 12, 0, 1, 2, 3, 4)
  local b = eq.unique_spawn(9, -3, 0, 5, 6, 7, 8)
  local c = eq.unique_spawn(200, 4, 0, 0, 0, 0, 0)
  e.self:Say(a:GetID() .. " " .. tostring(a:IsNPC()) .. " " .. b:GetID() .. " " .. c:GetName())
  a:Say("new")
end"#,
    );
    host.next_spawn.set(900);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::Spawn {
                npc_type: 8,
                pos: [1.0, 2.0, 3.0, 4.0],
                unique: false,
                grid: 12,
                id: Some(900)
            },
            // unique_spawn walks only a positive grid
            HostAction::Spawn {
                npc_type: 9,
                pos: [5.0, 6.0, 7.0, 8.0],
                unique: true,
                grid: 0,
                id: Some(901)
            },
        ]
    );
    // the NPC of type 200 that is there is handed back, nothing is spawned; what the script tells
    // the new NPC goes to its id
    assert_eq!(
        host.calls(),
        vec!["say 7 900 true 901 mob8 None", "say 900 new None"]
    );
}

#[test]
fn line_of_sight_asks_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.self:CheckLoS(e.other)) .. tostring(e.self:CheckLoS(nil))
    .. tostring(e.self:CheckLoSToLoc(1, 2, 3)) .. tostring(e.self:CheckLoSToLoc(1, 2, 3, 4.5)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(c.contains(&format!("los {NPC} Mob({CLIENT})")), "{c:?}");
    assert!(c.contains(&format!(
        "los {NPC} Loc {{ pos: [1.0, 2.0, 3.0], size: 6.0 }}"
    )));
    assert!(c.contains(&format!(
        "los {NPC} Loc {{ pos: [1.0, 2.0, 3.0], size: 4.5 }}"
    )));
    assert!(
        c.contains(&"say 7 truefalsetruetrue None".to_string()),
        "{c:?}"
    );
}

/// The spec `eq.create_npc` hands to the zone for a script's table
fn created_npc_spec(table: &str) -> crate::NpcSpec {
    let (q, host, _d) = setup(&format!(
        "function event_say(e)
  eq.create_npc({table}, 1, 2, 3, 4)
end"
    ));
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    host.actions()
        .into_iter()
        .find_map(|a| match a {
            HostAction::CreateNpc { spec, pos } => {
                assert_eq!(pos, [1.0, 2.0, 3.0, 4.0]);
                Some(spec)
            }
            _ => None,
        })
        .expect("create_npc")
}

#[test]
fn create_npc_missing_fields_put_their_defaults_into_size() {
    let num =
        |s: &crate::NpcSpec, k: &str| s.numbers.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    // only a few fields: they are set, the rest stays out (0 in the type), size is raid_target's default 0
    let s = created_npc_spec(r#"{name = "Bob", level = 5, max_hp = 100, size = 9}"#);
    assert_eq!(num(&s, "level"), Some(5.0));
    assert_eq!(num(&s, "max_hp"), Some(100.0));
    assert_eq!(
        num(&s, "current_hp"),
        None,
        "30 is not applied to the field"
    );
    assert_eq!(num(&s, "runspeed"), None);
    assert_eq!(
        num(&s, "size"),
        Some(0.0),
        "the table's size 9 is overwritten by the later missing fields"
    );
    assert!(s.strings.contains(&("name", "Bob".to_string())));
    assert!(s.strings.contains(&("lastname", String::new())));
    // every field after attack_delay given: the last missing one is attack_delay, whose default is 30
    let rest = "accuracy_rating = 1, avoidance_rating = 1, findable = true, trackable = true, slow_mitigation = 1,         maxlevel = 1, scalerate = 1, private_corpse = true, unique_spawn_by_name = true, underwater = true,         emoteid = 1, spellscale = 1, healscale = 1, no_target_hotkey = true, raid_target = true";
    let s = created_npc_spec(&format!("{{name = \"Z\", {rest}}}"));
    assert_eq!(num(&s, "size"), Some(30.0));
    // wrong types count as missing; a string field takes only a string
    let s = created_npc_spec(&format!(
        "{{name = 5, level = \"high\", findable = 1, special_abilities = \"1,1\", {rest}}}"
    ));
    assert_eq!(num(&s, "level"), None);
    assert!(
        s.strings.contains(&("name", "_".to_string())),
        "the default text of a non-string name"
    );
    assert!(
        s.strings
            .contains(&("special_abilities", "1,1".to_string()))
    );
    // a number is cast to the field's width: 300 in a uint8
    let s = created_npc_spec(r#"{gender = 300}"#);
    assert_eq!(num(&s, "gender"), Some(44.0));
}

#[test]
fn types_temporary_pets_queues_a_swarm_pet_of_the_npc_type() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:TypesTemporaryPets(1234, e.other, "Wisp", 30, false, true)
  e.self:TypesTemporaryPets(55)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::TypesTemporaryPets {
                owner: NPC,
                npc_type: 1234,
                target: CLIENT,
                name: "Wisp".into(),
                duration: 30,
                follow: false,
                stick: true
            },
            HostAction::TypesTemporaryPets {
                owner: NPC,
                npc_type: 55,
                target: 0,
                name: String::new(),
                duration: 0,
                follow: true,
                stick: false
            },
        ]
    );
}

#[test]
fn mob_damage_heal_area_melee_and_nimbus_send_their_ops() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local o, me = e.other, e.self
  me:Damage(o, 50, 0, 1)
  me:Damage(o, 7, 5, 2, false, 3, true)
  me:HealDamage(9)
  me:HealDamage(7, o)
  me:DamageArea(5)
  me:DamageAreaClients(6, 30)
  me:DamageAreaNPCsPercentage(10, 20)
  me:SetDisableMelee(true)
  me:AddNimbusEffect(11)
  me:RemoveNimbusEffect(11)
  me:RemoveAllNimbusEffects()
  me:Say(tostring(me:IsMeleeDisabled()) .. me:GetNimbusEffect2())
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().get_mut(&NPC).unwrap().state = crate::STATE_MELEE_DISABLED;
    host.mobs.borrow_mut().get_mut(&NPC).unwrap().nimbus = [1, 2, 3];
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let op = |op| A::MobOp { id: NPC, op };
    assert_eq!(
        host.actions(),
        vec![
            op(MobOp::Damage {
                from: CLIENT,
                damage: 50,
                spell_id: 0,
                skill: 1,
                avoidable: true,
                buffslot: -1,
                buff_tic: false
            }),
            op(MobOp::Damage {
                from: CLIENT,
                damage: 7,
                spell_id: 5,
                skill: 2,
                avoidable: false,
                buffslot: 3,
                buff_tic: true
            }),
            op(MobOp::HealDamage {
                amount: 9,
                caster: 0
            }),
            op(MobOp::HealDamage {
                amount: 7,
                caster: CLIENT
            }),
            op(MobOp::DamageArea {
                damage: 5,
                distance: 0,
                filter: 0,
                percent: false
            }),
            op(MobOp::DamageArea {
                damage: 6,
                distance: 30,
                filter: 1,
                percent: false
            }),
            op(MobOp::DamageArea {
                damage: 10,
                distance: 20,
                filter: 2,
                percent: true
            }),
            op(MobOp::SetDisableMelee(true)),
            op(MobOp::Nimbus {
                effect: 11,
                add: true
            }),
            op(MobOp::Nimbus {
                effect: 11,
                add: false
            }),
            op(MobOp::RemoveAllNimbus),
        ]
    );
    assert_eq!(host.calls()[0], "say 7 true2 None");
}

#[test]
fn table_getters_and_setters_are_bound_for_npcs_and_error_on_other_kinds() {
    let getters = [
        "GetAccuracyRating",
        "GetAvoidanceRating",
        "GetRawAC",
        "GetAttackDelay",
        "GetAttackSpeed",
        "GetSlowMitigation",
        "GetFollowDistance",
        "GetFollowCanRun",
        "GetKeepsSoldItems",
        "GetNPCAggro",
        "GetNPCSpellsID",
        "GetNPCSpellsEffectsID",
        "GetNPCTintIndex",
        "GetPrimSkill",
        "GetSecSkill",
        "IsAnimal",
        "IsGuarding",
        "IsRaidTarget",
        "IsRareSpawn",
        "IsUnderwaterOnly",
        "GetMaxWp",
        "GetWaypointMax",
        "GetMaxDamage",
        "GetNPCHate",
        "IsLDoNTrapped",
        "GetLDoNTrapType",
        "GetLDoNTrapSpellID",
        "IsLDoNLocked",
        "GetLDoNLockedSkill",
        "IsLDoNTrapDetected",
    ];
    let setters = [
        "SetFollowDistance",
        "SetFollowCanRun",
        "SetKeepsSoldItems",
        "SetPrimSkill",
        "SetSecSkill",
        "SetNPCTintIndex",
        "SetSaveWaypoint",
        "SetCopper",
        "SetSilver",
        "SetGold",
        "SetPlatinum",
        "SetLDoNTrapped",
        "SetLDoNTrapType",
        "SetLDoNTrapSpellID",
        "SetLDoNLocked",
        "SetLDoNLockedSkill",
        "SetLDoNTrapDetected",
    ];
    let mut script = String::from("function event_say(e)\n");
    for g in getters {
        script += &format!("  e.self:{g}(3)\n");
    }
    for s in setters {
        script += &format!("  e.self:{s}(5)\n");
    }
    script += "  e.self:AddCash(1, 2, 3, 4)\n  local m = e.self:GetSwarmOwner() + e.self:GetSwarmTarget()\n  e.self:Say(tostring(m))\nend";
    let (q, host, _d) = setup(&script);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<(&str, [f64; 4])> = host
        .actions()
        .into_iter()
        .filter_map(|x| match x {
            HostAction::MobOp {
                op: MobOp::Set { key, args },
                ..
            } => Some((key, args)),
            _ => None,
        })
        .collect();
    assert_eq!(sets.len(), setters.len() + 1);
    assert_eq!(sets[0], ("SetFollowDistance", [5.0, 0.0, 0.0, 0.0]));
    assert_eq!(*sets.last().unwrap(), ("AddCash", [1.0, 2.0, 3.0, 4.0]));
    // the same calls on a client are the nil-method error, and a client getter on an NPC too
    let (q, _host, _d) = setup(
        "function event_say(e) e.other:GetRawAC() e.other:GetHunger() e.self:GetHunger() e.self:GetFace() end",
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert_eq!(q.errors().len(), 1, "{:?}", q.errors());
}

/// The Mob reads of the live zone state (`GetActSpellDamage`, `ResistSpell`, `IsImmuneToSpell`, the aggro,
/// cost, focus, finishing blow and weapon damage ones) reach the host's query with their arguments. Before,
/// all twelve were nil.
#[test]
fn live_state_mob_reads_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local out = {}
  out[#out + 1] = e.self:GetActSpellDamage(5, -100) .. "/" .. e.self:GetActSpellDamage(5, -100, e.other)
  out[#out + 1] = tostring(e.self:ResistSpell(1, 5, e.other)) .. tostring(e.self:IsImmuneToSpell(5, e.other))
  out[#out + 1] = e.self:GetActDoTDamage(5, 1, e.other) .. e.self:GetActSpellHealing(5, 1)
    .. e.self:GetActReflectedSpellDamage(5, 1, 50) .. e.self:GetActSpellCost(5, 10)
    .. e.self:CheckAggroAmount(5) .. e.self:CheckHealAggroAmount(5, 100)
    .. e.self:GetFcDamageAmtIncoming(e.other, 5) .. e.self:GetWeaponDamage(e.other, nil)
    .. tostring(e.self:TryFinishingBlow(e.other, 100))
  e.self:Say(table.concat(out, ";"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let want = format!("-200/{};50true;77777777true", CLIENT as i64 - 200);
    assert!(
        host.calls().iter().any(|c| c.contains(&want)),
        "{want} {:?}",
        host.calls()
    );
}

#[test]
fn npc_spawn_and_spawn_kill_count_read_the_spawn_point() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local s = e.self:GetSpawn()
  e.self:Say(tostring(s:GetID()) .. " " .. tostring(e.self:GetSpawnKillCount()))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls().len(), 1, "{:?}", host.calls());
}

#[test]
fn eq_general_calls_act_on_the_initiator_and_the_owner() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.fail_task(216)
  eq.scribe_spells(20, 11)
  eq.scribe_spells(10)
  eq.set_proximity_range(40, 40, 10)
  eq.set_proximity_range(5, 6)
  e.self:Say("fv " .. eq.faction_value() .. " exp " .. eq.get_data_expires("nokey"))
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let sets: Vec<(&str, [f64; 4])> = acts
        .iter()
        .filter_map(|x| match x {
            HostAction::MobOp {
                id: 3,
                op: MobOp::Set { key, args },
            } => Some((*key, *args)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            ("FailTask", [216.0, 0.0, 0.0, 0.0]),
            ("ScribeSpells", [11.0, 20.0, 0.0, 0.0]),
            ("ScribeSpells", [1.0, 10.0, 0.0, 0.0]),
        ]
    );
    assert!(acts.contains(&HostAction::SetProximity {
        npc: 7,
        min: [-30.0, -20.0, 20.0],
        max: [50.0, 60.0, 40.0],
        say: false
    }));
    assert!(acts.contains(&HostAction::SetProximity {
        npc: 7,
        min: [5.0, 14.0, -999999.0],
        max: [15.0, 26.0, 999999.0],
        say: false
    }));
    assert!(
        host.calls().iter().any(|c| c.contains("fv 7 exp ")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn fly_mode_goes_to_the_initiator_else_the_owner() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.fly_mode(1)
end
function event_spawn(e)
  eq.fly_mode(2)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    let acts = host.actions();
    assert!(
        matches!(
            acts[..],
            [
                HostAction::MobOp {
                    id: CLIENT,
                    op: MobOp::FlyMode(1)
                },
                HostAction::MobOp {
                    id: NPC,
                    op: MobOp::FlyMode(2)
                },
            ]
        ),
        "{acts:?}"
    );
}

#[test]
fn has_npc_special_atk_needs_every_letter() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local s = e.self
  e.self:Say(table.concat({tostring(s:HasNPCSpecialAtk("SE")), tostring(s:HasNPCSpecialAtk("SER")),
    tostring(s:HasNPCSpecialAtk("S?")), tostring(s:HasNPCSpecialAtk(""))}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("true,false,false,true"), "{calls}");
}

/// `Mob:GetCloseMobList` / `EntityList:GetCloseMobList`: the mobs within the scan distance (the mob itself
/// too), narrowed by a distance and without the mob when asked. Before, both were nil (a Lua error).
#[test]
fn close_mob_lists_are_the_mobs_within_the_scan_distance() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local el = eq.get_entity_list()
  local ids = function(l) local s = "" for m in l.entries do s = s .. m:GetID() .. ";" end return s end
  e.self:Say(ids(e.self:GetCloseMobList()) .. "," .. ids(e.self:GetCloseMobList(2.0, true)) .. "," ..
    ids(el:GetCloseMobList(e.self, 2.0)) .. "," .. ids(el:GetCloseMobList(e.other)))
end"#,
    );
    host.add_mob(9, EntKind::Npc, "Faraway", [5000.0, 0.0, 0.0, 0.0]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("3;7;8;,8;,7;8;,3;7;8;")),
        "{:?}",
        host.calls()
    );
}

/// eq.process_mobs_while_zone_empty(on): the zone keeps processing NPCs with no client in it;
/// eq.reloadzonestaticdata(): the zone reloads its static data.
/// Before, the function did not exist.
#[test]
fn process_mobs_while_zone_empty_sets_the_zone_override() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.process_mobs_while_zone_empty(true)
  eq.process_mobs_while_zone_empty(false)
  eq.reloadzonestaticdata()
  eq.clear_npctype_cache(-1)
  eq.clear_opcode(12)
  eq.map_opcodes()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::ZoneSet {
                key: "process_mobs_while_zone_empty",
                value: 1
            },
            HostAction::ZoneSet {
                key: "process_mobs_while_zone_empty",
                value: 0
            },
            HostAction::ZoneSet {
                key: "reload_static_data",
                value: 0
            },
            HostAction::ZoneSet {
                key: "clear_npctype_cache",
                value: -1
            },
            HostAction::ZoneSet {
                key: "clear_opcode",
                value: 12
            },
            HostAction::ZoneSet {
                key: "map_opcodes",
                value: 0
            }
        ]
    );
}

/// eq.safe_move() and eq.track_npc(id): set on the client that started the event.
/// Before, neither function existed.
#[test]
fn safe_move_and_track_npc_act_on_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.track_npc(77)
  eq.safe_move()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let set = |key, v| HostAction::MobOp {
        id: CLIENT,
        op: MobOp::Set {
            key,
            args: [v, 0.0, 0.0, 0.0],
        },
    };
    assert_eq!(
        host.actions(),
        vec![set("SetTrackingID", 77.0), set("GoToSafeCoords", 0.0)]
    );
}

/// `Mob:AttackAnimation(hand, weapon)`: an NPC without a weapon swings 1H Blunt (animation 5), the secondary
/// hand plays the dual wield animation (6); the answer is the skill. Before, the call was nil.
#[test]
fn attack_animation_answers_the_skill_and_plays_the_swing() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local w = e.other:GetInventory():GetItem(13)
  e.self:Say(e.self:AttackAnimation(13, nil) .. "," .. e.other:AttackAnimation(14, w))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("0,28")),
        "{:?}",
        host.calls()
    );
    let a = host.actions();
    assert!(a.contains(&HostAction::DoAnim {
        id: NPC,
        anim: 5,
        speed: 0
    }));
    assert!(a.contains(&HostAction::DoAnim {
        id: CLIENT,
        anim: 6,
        speed: 0
    }));
}

/// eq.spawn_circle / eq.spawn_grid: QuestManager::SpawnCircle's points on the circle, SpawnGrid's rows and
/// columns (5 NPCs: 3 columns, 5 / 3 = 1 row, so 3 spawn as in the C++). Each NPC is then put on the ground
/// (`FixZ`: SendToFixZ at its spot). Before, neither function existed.
#[test]
fn spawn_circle_and_grid_place_the_npcs() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.spawn_circle(8, 10, 20, 3, 4, 5, 4)
  eq.spawn_grid(8, 0, 0, 3, 4, 2, 5)
end"#,
    );
    host.next_spawn.set(100);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let pos: Vec<[i32; 2]> = host
        .actions()
        .iter()
        .filter_map(|a| match a {
            HostAction::Spawn {
                npc_type: 8, pos, ..
            } => Some([pos[0].round() as i32, pos[1].round() as i32]),
            _ => None,
        })
        .collect();
    assert_eq!(
        pos,
        vec![
            [15, 20],
            [10, 25],
            [5, 20],
            [10, 15],
            [-2, 0],
            [0, 0],
            [2, 0]
        ]
    );
    let fixed: Vec<u32> = host
        .actions()
        .iter()
        .filter_map(|a| match a {
            HostAction::Act {
                id,
                op: ActOp::SendTo { fix_z: true, .. },
            } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(fixed, (100..107).collect::<Vec<_>>());
}
