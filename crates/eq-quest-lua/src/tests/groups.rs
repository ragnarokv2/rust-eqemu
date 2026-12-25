//! Tests: groups, raids, guilds, entity and hate lists.

use super::*;

#[test]
fn group_levels_heal_and_copy_hate_list_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = e.other:GetGroup()
  e.self:Say(g:GetHighestLevel() .. " " .. g:GetAverageLevel())
  e.self:Heal()
  e.self:CopyHateList(e.self)
  e.self:CopyHateList(e.other)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.group_id = 5;
        c.group_members = vec![3, 8];
        c.level = 10;
        m.get_mut(&8).unwrap().level = 21;
        m.get_mut(&7).unwrap().max_hp = 500;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls(), vec!["say 7 21 16 None"]);
    assert_eq!(
        host.actions(),
        vec![
            HostAction::SetHp { id: 7, hp: 500 },
            HostAction::MobOp {
                id: 7,
                op: MobOp::CopyHateList(7)
            },
        ]
    );
}

// the name and the object forms the C++ binds (lua_group.cpp:37-44, 142-149, lua_raid.cpp:92-119,
// lua_iteminst.cpp:76-84)
#[test]
fn group_raid_and_item_calls_take_the_name_and_the_object_forms() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = e.other:GetGroup()
  local r = e.other:GetRaid()
  e.self:Say(table.concat({
    tostring(g:IsGroupMember("Pc")), tostring(g:IsGroupMember("pc")), tostring(g:IsGroupMember(e.other)),
    g:GetMemberRole("pc"), g:GetMemberRole("Leader"), g:GetMemberRole("Nobody"),
    tostring(r:IsLeader(e.other)), tostring(r:IsLeader(e.self)), tostring(r:IsLeader("Tester")),
    tostring(r:IsGroupLeader("Guard_Bob00")), tostring(r:IsGroupLeader(e.other)), tostring(r:IsGroupLeader(e.self)),
  }, " "))
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.group_id = 5;
        c.group_members = vec![3, 8];
        c.raid_id = 9;
        c.raid_members = vec![("Tester".into(), 3, 0), ("Other".into(), 7, 1)];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].ends_with("true false true 2 8 0 true false true true true false None"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn raid_lookups_and_teleports() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local r = e.other:GetRaid()
  e.self:Say(table.concat({tostring(r:IsRaidMember("Tester")), tostring(r:IsRaidMember("Nobody")),
    r:GetHighestLevel(), r:GetClientByIndex(0):GetID(), r:GetClientByIndex(5):GetID()}, " "))
  r:TeleportRaid(e.other, 202, 3, 1, 2, 3, 4)
  r:TeleportGroup(e.self, 202, 0, 5, 6, 7, 8, 1)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.raid_id = 9;
        c.raid_members = vec![("Tester".into(), 3, 0), ("Guard_Bob00".into(), 7, 1)];
        c.level = 12;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].starts_with("say 7 true false"),
        "{:?}",
        host.calls()
    );
    assert!(host.calls()[0].ends_with(" 3 0 None"), "{:?}", host.calls());
}

/// Raid:TeleportRaid / Raid:TeleportGroup move the sender too (Raid::TeleportRaid has no sender check).
/// Before, the sender stayed behind.
#[test]
fn raid_teleports_move_the_sender_too() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local r = e.other:GetRaid()
  r:TeleportRaid(e.other, 202, 3, 1, 2, 3, 4)
  r:TeleportGroup(e.other, 202, 0, 5, 6, 7, 8, 0)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.raid_id = 9;
        c.raid_members = vec![("Tester".into(), 3, 0), ("Guard_Bob00".into(), 7, 1)];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let moved: Vec<(u32, u32)> = host
        .actions()
        .iter()
        .filter_map(|a| match a {
            HostAction::MovePcInstance {
                client,
                instance_id,
                ..
            } => Some((*client, *instance_id)),
            _ => None,
        })
        .collect();
    assert_eq!(moved, vec![(CLIENT, 3), (CLIENT, 0)]);
}

#[test]
fn client_state_reads_and_guild_rank() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(table.concat({tostring(c:IsDead()), tostring(c:IsLD()), tostring(c:IsInAGuild()),
    tostring(c:IsDueling()), tostring(c:IsEXPEnabled()), tostring(c:IsAutoAttackEnabled()),
    tostring(c:IsStanding()), tostring(c:IsCrouching()), c:GuildRank()}, " "))
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.state = crate::STATE_DEAD | crate::STATE_IN_GUILD | crate::STATE_EXP_ENABLED;
        c.guild_rank = 2;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(
        host.calls(),
        vec!["say 7 true false true false true false true false 2 None"]
    );
}

#[test]
fn hate_list_and_targets() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local me = e.self
  me:AddToHateList(e.other, 100)
  me:AddToHateList(e.other, 5, 9, false)
  me:WipeHateList()
  e.self:Say(me:GetTarget():GetName() .. " " .. tostring(me:GetHateTop():GetID()) .. " " .. me:CountHateList() ..
    " " .. tostring(me:GetHateRandom():GetID()))
  e.other:MovePC(5, 1, 2, 3, 4)
  e.other:GiveCash(1, 0, 0, 0)
  e.other:Faction(10, 5)
  me:GMMove(9, 8, 7)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let n = m.get_mut(&7).unwrap();
        n.target = 3;
        n.hate_list = vec![3];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(host.calls(), vec!["say 7 mob3 3 1 3 None"]);
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::AddToHateList {
                npc: 7,
                target: 3,
                hate: 100,
                damage: 0,
                yell: true
            },
            A::AddToHateList {
                npc: 7,
                target: 3,
                hate: 5,
                damage: 9,
                yell: false
            },
            A::WipeHateList { npc: 7 },
            A::MovePc {
                client: 3,
                zone_id: 5,
                pos: [1.0, 2.0, 3.0, 4.0]
            },
            A::GiveCash {
                client: 3,
                copper: 1,
                silver: 0,
                gold: 0,
                platinum: 0
            },
            A::Faction {
                client: 3,
                faction: 10,
                value: 5,
                temp: 0
            },
            // Mob::GMMove(x, y, z): the heading 0.01 and the NPC's guard spot saved (mob.h:734)
            A::Teleport {
                id: 7,
                pos: [9.0, 8.0, 7.0, 0.01]
            },
            A::MobOp {
                id: 7,
                op: MobOp::SaveGuardSpot {
                    pos: Some([9.0, 8.0, 7.0, 0.01]),
                    clear: false
                }
            },
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn deity_name_can_have_skill_and_raid_group_number() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local r = e.other:GetRaid()
  e.self:Say(e.other:GetDeityName() .. " " .. tostring(e.other:CanHaveSkill(4)) .. tostring(e.other:CanHaveSkill(5))
    .. " " .. r:GetGroupNumber(0) .. " " .. r:GetGroupNumber(1) .. " " .. r:GetGroupNumber(99) .. " "
    .. e.self:GetDeityName())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            deity: 211,
            raid_id: 3,
            raid_members: vec![("Pc".into(), CLIENT, 2), ("Bob".into(), 0, u32::MAX)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("Rallos Zek truefalse 2 -1 -1 UNKNOWN DEITY"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn entity_list_message_and_marquee_reach_every_client() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  l:Message(0, 15, "hello all")
  l:Message(77, 15, "guild only")
  l:Marquee(10, "big news")
end"#,
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(
        calls.contains(&format!("message {CLIENT} 15 hello all")),
        "{calls}"
    );
    // the fake client is in no guild
    assert!(!calls.contains("guild only"), "{calls}");
    assert!(host.actions().iter().any(|a| matches!(
        a,
        HostAction::Marquee { client: CLIENT, typ: 10, priority: 510, duration: 3000, text, .. } if text == "big news"
    )));
}

#[test]
fn setters_messages_and_message_group_queue_ops() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetFollowID(12)
  e.self:StopNavigation()
  e.self:SetGender(1)
  e.other:SetEndurance(40)
  e.other:SetBaseGender(1)
  e.other:PlayMP3("a.mp3")
  e.other:SendColoredText(15, "hi")
  e.other:Disconnect()
  eq.get_entity_list():MessageGroup(e.other, false, 15, "group")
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
    let ops: Vec<MobOp> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp { op, .. } => Some(op),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            MobOp::SetFollowId(12),
            MobOp::StopNavigation,
            MobOp::SetGender(1),
            MobOp::SetEndurance(40),
            MobOp::SetBaseGender(1),
            MobOp::PlayMp3("a.mp3".into()),
            MobOp::ColoredText {
                color: 15,
                msg: "hi".into()
            },
            MobOp::Disconnect,
        ]
    );
}

#[test]
fn profile_getters_hate_list_group_and_corpse_lookups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local el = eq.get_entity_list()
  e.self:Say(c:GetEyeColor1() .. c:GetEyeColor2() .. " " .. c:GetBeard() .. " " .. c:GetDrakkinHeritage()
    .. c:GetDrakkinTattoo() .. c:GetDrakkinDetails() .. " " .. c:GetSpentAA() .. " " .. c:GetDeityBitmask()
    .. " " .. c:GetRaceBitmask() .. " " .. tostring(e.self:IsRunning()) .. " " .. c:GetLastName()
    .. " " .. tostring(e.self:IsOnHatelist(c)) .. " " .. el:GetGroupByClient(c):GroupCount()
    .. " " .. tostring(el:GetCorpseByOwner(c):IsNPC()))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 9,
            eyes: [1, 2],
            beard: 3,
            drakkin: [4, 5, 6],
            aa_spent: 70,
            deity_bitmask: 8,
            race_bit: 16,
            lastname: "Smith".into(),
            group_id: 2,
            group_members: vec![CLIENT],
            ..Default::default()
        },
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            running: true,
            hate_list: vec![CLIENT],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("12 3 456 70 8 16 true Smith true 1 false"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn kill_group_by_id_and_look_getters() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = eq.get_entity_list():GetGroupByID(5)
  local none = eq.get_entity_list():GetGroupByID(6)
  e.self:Kill()
  e.self:Say(g:GetID() .. " " .. g:GroupCount() .. " " .. none:GetID() .. " " .. e.other:GetHairColor() .. " "
    .. e.other:GetHairStyle() .. " " .. e.other:GetBeardColor() .. " " .. e.other:GetLuclinFace() .. " " .. g:GetLowestLevel() .. " " .. none:GetLowestLevel())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            group_id: 5,
            group_members: vec![CLIENT],
            look: [1, 2, 3, 4],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("5 1 0 1 2 3 4 0 255"));
    assert!(matches!(
        host.actions()[0],
        HostAction::MobOp {
            op: MobOp::Kill,
            ..
        }
    ));
}

#[test]
fn return_item_cash_reward_guild_id_and_max_skill() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:ReturnItem(1001, 3)
  e.other:CashReward(1, 2, 3, 4)
  e.self:Say(e.other:GuildID() .. " " .. e.other:MaxSkill(5))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            guild_id: 9,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("summon 3 1001 3"), "{calls}");
    assert!(calls.contains("9 0"), "{calls}");
    assert!(host.actions().contains(&HostAction::CashReward {
        client: CLIENT,
        copper: 1,
        silver: 2,
        gold: 3,
        platinum: 4
    }));
}

#[test]
fn inventory_binds_popup_marquee_zone_store_and_null_group() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local g = c:GetGroup()
  e.self:Say(table.concat({tostring(g.valid), tostring(g.null), g:GroupCount(), tostring(c.valid),
    tostring(e.other:GetTarget().valid), c:GetInventory():HasItem(17899, 1, 2),
    c:GetInventory():HasItem(5), c:GetBindX(), c:GetBindZoneID(), c:GetBindHeading(1),
    eq.get_zone_id_by_name("bazaar"), eq.get_zone_long_name_by_id(151),
    eq.get_zone_safe_x(151), eq.get_zone_safe_heading(151, 2)}, ","))
  c:Popup("T", "body", 58240, 2, 30)
  c:SendMarqueeMessage(13, "hi")
  c:Marquee(1, 2, 3, 4, 5, "m")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(
        host.calls(),
        vec!["say 7 false,true,0,true,false,-1,-1,0,0,0,0,UNKNOWN,0,0 None"]
    );
    assert_eq!(
        host.actions(),
        vec![
            HostAction::Popup {
                client: CLIENT,
                title: "T".into(),
                text: "body".into(),
                popup_id: 58240,
                negative_id: 2,
                buttons: 30,
                duration: 0,
                button_names: None,
                sound_controls: 0,
            },
            HostAction::Marquee {
                client: CLIENT,
                typ: 13,
                priority: 510,
                fade_in: 0,
                fade_out: 3000,
                duration: 3000,
                text: "hi".into(),
            },
            HostAction::Marquee {
                client: CLIENT,
                typ: 1,
                priority: 2,
                fade_in: 3,
                fade_out: 4,
                duration: 5,
                text: "m".into(),
            },
        ]
    );
}

#[test]
fn raid_object_counts_members_and_groups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local r = e.other:GetRaid()
  e.self:Say(tostring(r.valid) .. r:RaidCount() .. r:GroupCount(1) .. r:GetGroup("Bob") .. tostring(e.other:IsRaidGrouped()) .. tostring(r:GetMember(0):IsClient()))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            raid_id: 4,
            raid_members: vec![("Pc".into(), CLIENT, 1), ("Bob".into(), 0, 1)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("true221true"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn hate_list_entries_and_set_hate() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local n = 0
  for h in e.self:GetHateList().entries do
    n = n + h.hate + h.damage
    e.self:SetHate(h.ent, 7, 9)
    if h.valid and not h.null then n = n + 1 end
  end
  e.self:Say(tostring(n) .. "[" .. e.self:GetBucketKey() .. "]" .. tostring((e.self:GetBuffStatValueBySlot(0, "hp"))) .. tostring((e.self:GetBuffStatValueBySpell(1, "hp"))))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Guard".into(),
            hate_entries: vec![(CLIENT, 30, 100)],
            ..Default::default()
        },
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("131[]nilnil"),
        "{:?}",
        host.calls()
    );
    assert_eq!(
        host.actions(),
        vec![HostAction::MobOp {
            id: NPC,
            op: MobOp::SetHate {
                target: CLIENT,
                hate: 7,
                damage: 9
            }
        }]
    );
}

#[test]
fn ldon_counters_points_and_raid_by_client() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(c:GetLDoNWins() .. " " .. c:GetLDoNLosses() .. " " .. c:GetLDoNWinsTheme(2) .. " "
    .. c:GetLDoNLossesTheme(5) .. " " .. c:GetLDoNPointsTheme(1) .. " " .. c:GetLDoNPointsTheme(5)
    .. " " .. c:GetLDoNWinsTheme(0) .. " " .. c:GetLDoNWinsTheme(6) .. " "
    .. tostring(eq.get_entity_list():GetRaidByClient(c).valid) .. " "
    .. tostring(eq.get_entity_list():GetRaidByClient(nil).valid))
  c:UpdateLDoNPoints(3, -4)
  eq.add_ldon_points(0, 25)
  eq.add_ldon_win(1)
  eq.add_ldon_loss(2)
  eq.remove_ldon_win(3)
  eq.remove_ldon_loss(4)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(
        c.contains(&"say 7 15 7 2 7 10 -1 0 0 false false None".to_string()),
        "{c:?}"
    );
    let client = CLIENT;
    let wl = |theme, win, remove| HostAction::LdonWinLoss {
        client,
        theme,
        win,
        remove,
    };
    assert_eq!(
        host.actions(),
        vec![
            HostAction::LdonPoints {
                client,
                theme: 3,
                points: -4
            },
            HostAction::LdonPoints {
                client,
                theme: 0,
                points: 25
            },
            wl(1, true, false),
            wl(2, false, false),
            wl(3, true, true),
            wl(4, false, true),
        ]
    );
}

#[test]
fn create_and_set_guild_go_to_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.create_guild("Name", "Bob")
  eq.set_guild(5, 2)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let g: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::Guild {
                client,
                create,
                guild_id,
                rank,
                name,
                leader,
            } => Some((client, create, guild_id, rank, name, leader)),
            _ => None,
        })
        .collect();
    let s = |x: &str| x.to_string();
    assert_eq!(
        g,
        vec![
            (CLIENT, true, 0, 0, s("Name"), s("Bob")),
            (CLIENT, false, 5, 2, s(""), s(""))
        ]
    );
}

#[test]
fn entity_list_door_by_entity_id_and_group_by_leader_name() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  local d, none = l:GetDoorsByID(15), l:GetDoorsByID(99)
  e.self:Say(tostring(d.valid) .. tostring(none.null) .. tostring(l:GetGroupByLeaderName("Nobody").valid))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("say 7 truetruefalse"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn corpse_bury_summon_and_entity_list_feign_and_doors() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  local c = l:GetCorpseByID(20)
  c:Bury()
  e.self:Say(tostring(c:Summon(e.other, true, false)) .. tostring(c:Summon(e.self)))
  l:ClearFeignAggro(e.other)
  l:OpenDoorsNear(e.self)
  l:OpenDoorsNear(e.other)
end"#,
    );
    host.add_mob(20, EntKind::Corpse, "Bob's corpse", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let corpse_ops: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::CorpseOp { id, op } => Some((*id, op.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        corpse_ops,
        vec![
            (20, crate::CorpseOp::Bury),
            (
                20,
                crate::CorpseOp::Summon {
                    client: CLIENT,
                    spell: true,
                    check_distance: false
                }
            ),
        ]
    );
    let sets: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                id,
                op: crate::MobOp::Set { key, .. },
            } => Some((*id, *key)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![(CLIENT, "ClearFeignAggro"), (NPC, "OpenDoorsNear")]
    );
    assert!(
        host.calls().join("|").contains("truefalse"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn ding_sends_the_sound_and_count_hate_list_takes_a_filter() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:Ding()
  e.self:Say(e.self:CountHateList() .. "," .. e.self:CountHateList(function(ent, hate, damage, frenzy) return hate > 10 end))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Guard".into(),
            hate_list: vec![CLIENT, 8, 9],
            hate_entries: vec![(CLIENT, 50, 5), (8, 5, 20), (9, 1, 11)],
            ..Default::default()
        },
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::SendSound { client: CLIENT }]
    );
    assert!(host.calls()[0].contains("3,2"), "{:?}", host.calls());
}

#[test]
fn entity_list_lookups_signals_and_zone_changes() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local el = eq.get_entity_list()
  local out = {}
  out[#out + 1] = el:RemoveNumbers("Gu4ard12")
  out[#out + 1] = tostring(#el:GetShuffledClientList().entries)
  -- the NPC type of NPC 7 is 100: GetNPCsByIDs answers the others (upstream's calls are swapped)
  out[#out + 1] = tostring(#el:GetNPCsByIDs({100}).entries) .. tostring(#el:GetNPCsByExcludedIDs({100}).entries)
  out[#out + 1] = tostring(el:GetRandomNPC().null) .. tostring(el:GetRandomMob().null)
  out[#out + 1] = tostring(el:GetClientByAccID(99999).null)
  out[#out + 1] = tostring(el:CanAddHateForMob(e.other)) .. tostring(el:Fighting(e.other))
  el:SignalAllClients(5)
  el:SignalMobsByNPCID(100, 6)
  el:DoubleAggro(e.other)
  el:HalveAggro(e.other)
  el:RemoveFromHateLists(e.other)
  el:RemoveFromTargets(e.other)
  el:ReplaceWithTarget(e.other, e.self)
  out[#out + 1] = tostring(el:DeleteNPCCorpses()) .. tostring(el:DeletePlayerCorpses())
  out[#out + 1] = tostring(e.self:IsMob()) .. tostring(e.self:IsAura()) .. tostring(e.self:IsTrap())
  out[#out + 1] = tostring(e.self:CastToCorpse().null) .. tostring(e.self:CastToDoor().null)
  e.self:Say(table.concat(out, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert!(a.contains(&HostAction::SignalClient {
        client: CLIENT,
        signal: 5
    }));
    assert!(a.contains(&HostAction::SignalNpc {
        npc: NPC,
        signal: 6
    }));
    for op in [
        ListOp::DoubleAggro(CLIENT),
        ListOp::HalveAggro(CLIENT),
        ListOp::RemoveFromHateLists(CLIENT),
        ListOp::RemoveFromTargets(CLIENT),
        ListOp::ReplaceWithTarget {
            old: CLIENT,
            new: NPC,
        },
        ListOp::DeleteNpcCorpses,
        ListOp::DeletePlayerCorpses,
    ] {
        assert!(a.contains(&HostAction::ListOp(op.clone())), "{op:?}");
    }
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("Guard,") && c.contains("true")),
        "{:?}",
        host.calls()
    );
}

/// Group:IsLeader(name) is true for any member of exactly that name (Group::IsLeader(const char*), kept as
/// upstream); Group:IsLeader(mob) is the leader check. Before, only a string was taken, compared with the
/// leader.
#[test]
fn group_is_leader_overloads() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = e.other:GetGroup()
  e.self:Say(table.concat({tostring(g:IsLeader("Pc")), tostring(g:IsLeader("pc")), tostring(g:IsLeader("Leader")),
    tostring(g:IsLeader(e.other))}, ","))
end"#,
    );
    host.mobs.borrow_mut().get_mut(&3).unwrap().group_id = 5;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("true,false,true,false")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn group_leader_roles_disband_and_message() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = e.other:GetGroup()
  local out = {}
  out[#out + 1] = g:GetLeader():GetName()
  out[#out + 1] = tostring(g:GetMemberRole(e.self))
  out[#out + 1] = tostring(g:IsLeader("nobody"))
  g:GroupMessage(e.other, "hello group")
  g:GroupMessage(e.other, 3, "with a language")
  g:GroupMessage(e.self, "an npc cannot")
  g:DisbandGroup()
  e.self:Say(table.concat(out, ","))
  local none = eq.get_entity_list():GetGroupByClient(e.self)
  none:DisbandGroup()
  out = tostring(none:GetMemberRole(e.self)) .. tostring(none:GetLeader().null)
  e.self:Say(out)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.group_id = 5;
        c.group_members = vec![3, 8];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert!(a.contains(&HostAction::GroupOp(GroupOp::Disband(5))));
    assert!(a.contains(&HostAction::GroupOp(GroupOp::Message {
        sender: CLIENT,
        language: 0,
        msg: "hello group".into()
    })));
    // GroupMessage(sender, language, message): the third argument is the line, not the language number
    assert!(a.contains(&HostAction::GroupOp(GroupOp::Message {
        sender: CLIENT,
        language: 3,
        msg: "with a language".into()
    })));
    assert_eq!(
        a.iter()
            .filter(|x| matches!(x, HostAction::GroupOp(_)))
            .count(),
        3
    );
    assert!(
        host.calls().iter().any(|c| c.contains("mob3,107,false")),
        "{:?}",
        host.calls()
    );
    assert!(
        host.calls().iter().any(|c| c.contains("0true")),
        "{:?}",
        host.calls()
    );
}

/// The hate list reads; `GetDamageAmount` (the damage the entry did, 0 before: the call was nil).
#[test]
fn hate_list_reads_by_kind_amount_and_distance() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local out = {}
  out[#out + 1] = tostring(e.self:CheckAggro(e.other)) .. tostring(e.self:CheckAggro(e.self))
  out[#out + 1] = tostring(e.self:GetHateAmount(e.other)) .. "/" .. tostring(e.self:GetHateAmount(e.self)) .. "/" .. tostring(e.self:GetDamageAmount(e.other))
  out[#out + 1] = tostring(e.self:GetHateListClientCount()) .. tostring(e.self:GetHateListNPCCount())
  out[#out + 1] = tostring(#e.self:GetHateListClients().entries) .. tostring(#e.self:GetHateListNPCs().entries) .. tostring(#e.self:GetShuffledHateList().entries) .. tostring(#e.self:GetHateListByDistance().entries)
  out[#out + 1] = e.self:GetHateTopClient():GetID() .. "," .. e.self:GetHateTopNPC():GetID()
  out[#out + 1] = tostring(e.self:GetHateRandomClient():GetID()) .. "," .. tostring(e.self:GetHateRandomNPC():GetID())
  out[#out + 1] = e.self:GetHateClosest():GetID() .. "," .. e.self:GetHateClosestNPC():GetID()
  e.self:Say(table.concat(out, ";"))
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let n = m.get_mut(&7).unwrap();
        n.hate_list = vec![3, 8];
        n.hate_entries = vec![(3, 10, 50), (8, 5, 20)];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("truefalse;50/0/10;11;1122;3,8;3,8;8,8")),
        "{:?}",
        host.calls()
    );
    // the client (3) is at distance 2 in x and y from the NPC, the other NPC (8) at 1: 8 is the closest
    assert!(
        host.calls().iter().any(|c| c.contains(";8,8")),
        "{:?}",
        host.calls()
    );
}

/// Nobody within `close_distance` (99999.9, compared with the squared distance, so about 316 units): the closest
/// picks answer the most hated. Before, the nearest hater was picked however far it was.
#[test]
fn hate_closest_beyond_range_is_the_hate_top() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.self:GetHateClosest():GetID() .. "," .. e.self:GetHateClosestNPC():GetID() .. "," .. e.self:GetHateClosestClient():GetID())
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let n = m.get_mut(&7).unwrap();
        n.hate_list = vec![3, 8];
        n.hate_entries = vec![(3, 10, 50), (8, 5, 20)];
        let x = n.pos[0];
        m.get_mut(&3).unwrap().pos[0] = x + 500.0;
        m.get_mut(&8).unwrap().pos[0] = x + 400.0;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("3,3,3")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn w4d_action_setters_emit_the_mob_op_and_group_split_money() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:ChangeHairColor(5)
  e.other:SetLanguageSkill(3, 40)
  e.other:SetAAPoints(9)
  e.other:MaxSkills()
  e.self:RestoreMana()
  local g = e.other:GetGroup()
  g:SplitMoney(1, 2, 3, 4)
  g:SplitMoney(1, 2, 3, 4, e.other)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.group_id = 5;
        c.group_members = vec![3, 8];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    let set = |key: &'static str, args: [f64; 4]| HostAction::MobOp {
        id: CLIENT,
        op: MobOp::Set { key, args },
    };
    assert!(a.contains(&set("ChangeHairColor", [5.0, 0.0, 0.0, 0.0])));
    assert!(a.contains(&set("SetLanguageSkill", [3.0, 40.0, 0.0, 0.0])));
    assert!(a.contains(&set("SetAAPoints", [9.0, 0.0, 0.0, 0.0])));
    assert!(a.contains(&set("MaxSkills", [0.0; 4])));
    assert!(a.contains(&HostAction::MobOp {
        id: NPC,
        op: MobOp::Set {
            key: "RestoreMana",
            args: [0.0; 4]
        }
    }));
    // only the form with a splitter acts (the C++ default splitter is null)
    let splits: Vec<_> = a
        .iter()
        .filter(|x| matches!(x, HostAction::GroupOp(GroupOp::SplitMoney { .. })))
        .collect();
    assert_eq!(
        splits,
        vec![&HostAction::GroupOp(GroupOp::SplitMoney {
            splitter: CLIENT,
            coin: [1, 2, 3, 4]
        })]
    );
}

#[test]
fn w4e_group_and_raid_actions_emit_group_ops() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = e.other:GetGroup()
  g:SplitExp(500, e.self)
  g:SetLeader(e.other)
  g:CastGroupSpell(e.other, 200)
  g:SplitExp(1, nil)
  local r = e.other:GetRaid()
  r:SplitExp(700, e.self)
  r:CastGroupSpell(e.other, 201, 2)
  r:SplitMoney(2, 1, 2, 3, 4)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.group_id = 5;
        c.group_members = vec![3, 8];
        c.raid_id = 9;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let ops: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|x| match x {
            HostAction::GroupOp(o) => Some(o),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            GroupOp::SplitExp {
                raid: false,
                id: 5,
                exp: 500,
                mob: NPC
            },
            GroupOp::SetLeader {
                gid: 5,
                mob: CLIENT
            },
            GroupOp::CastGroupSpell {
                raid: false,
                id: 5,
                caster: CLIENT,
                spell: 200,
                group: 0
            },
            GroupOp::SplitExp {
                raid: true,
                id: 9,
                exp: 700,
                mob: NPC
            },
            GroupOp::CastGroupSpell {
                raid: true,
                id: 9,
                caster: CLIENT,
                spell: 201,
                group: 2
            },
            GroupOp::RaidSplitMoney {
                rid: 9,
                group: 2,
                coin: [1, 2, 3, 4]
            },
        ]
    );
}

#[test]
fn ip_exemption_kick_guild_hall_and_name_change() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.other:GetIPString() .. " " .. e.other:GetIPExemption())
  e.other:SetIPExemption(2)
  e.other:SendToGuildHall()
  e.other:GrantNameChange()
  e.other:Kick()
  e.self:Say(tostring(e.other:IsNameChangeAllowed()) .. " " .. tostring(e.other:IsPetNameChangeAllowed()))
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.starts_with("say 7 10.1.2.3 4 ")),
        "{:?}",
        host.calls()
    );
    assert!(
        host.data_log
            .borrow()
            .iter()
            .any(|l| l == "SetIpExemption { ip: \"10.1.2.3\", amount: 2 }"),
        "{:?}",
        host.data_log.borrow()
    );
    // the test host's bucket reads are never empty
    assert!(
        host.calls()
            .iter()
            .any(|c| c.starts_with("say 7 true true ")),
        "{:?}",
        host.calls()
    );
    let acts = host.actions();
    for key in ["SendToGuildHall", "GrantNameChange", "Kick"] {
        assert!(
            acts.iter().any(|a| matches!(
                a,
                HostAction::MobOp {
                    id: 3,
                    op: MobOp::Set { key: k, .. }
                } if *k == key
            )),
            "{key} {acts:?}"
        );
    }
}

/// Client:GetGuildPublicNote reads the note of a character in a guild, "" outside one.
/// Before, the method was missing.
#[test]
fn guild_public_note_needs_a_guild() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say("[" .. e.other:GetGuildPublicNote() .. "]")
end"#,
    );
    let pc = |guild_id| MobInfo {
        kind: Some(EntKind::Client),
        name: "Pc".into(),
        character_id: 21,
        guild_id,
        ..Default::default()
    };
    host.mobs.borrow_mut().insert(CLIENT, pc(0));
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    host.mobs.borrow_mut().insert(CLIENT, pc(9));
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(
        calls.contains("[]") && calls.contains("[note21]"),
        "{calls}"
    );
}

/// Raid:BalanceHP exists and does nothing, like the C++ (no caster). Before, the method was missing.
#[test]
fn raid_balance_hp_is_a_no_op() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:GetRaid():BalanceHP(10, 1)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().is_empty());
}

/// The lists of the entity list are tables that can be called (`for c in list.entries do`). The
/// function behind the call kept a handle to its own table, which kept table, function and handle
/// alive for good; mlua has about 8000 handles on LuaJIT, and with all of them gone every call that
/// needs one stops the thread of the scripts.
#[test]
fn the_lists_of_the_entity_list_are_collected() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local n = 0
  for round = 1, 12000 do
    for c in eq.get_entity_list():GetClientList().entries do n = n + 1 end
    for m in e.self:GetHateList().entries do n = n + 1 end
    if round % 500 == 0 then collectgarbage("collect") end
  end
  e.self:Say(tostring(n >= 12000))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(q.errors(), Vec::<String>::new());
    assert_eq!(host.calls(), vec!["say 7 true None"]);
}
