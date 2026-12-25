//! Tests: client methods.

use super::*;

#[test]
fn deity_and_base_race_are_readable() {
    // lua_modules/client_ext.lua calls Client:GetDeity() and GetBaseRace()
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.other:GetDeity() .. " " .. e.other:GetBaseRace() .. " " .. e.other:GetClassName())
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.deity = 396;
        c.base_race = 8;
        c.class = 8;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(host.calls(), vec!["say 7 396 8 Bard None"]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn money_vitals_and_sitting_getters_read_the_snapshot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(c:GetCopper() .. " " .. c:GetSilver() .. " " .. c:GetGold() .. " " .. c:GetPlatinum() .. " "
    .. c:GetCarriedMoney() .. " " .. c:GetAllMoney() .. " " .. c:GetMaxMana() .. " " .. c:GetMaxEndurance()
    .. " " .. tostring(c:IsSitting()))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            coin: [1, 2, 3, 4],
            carried_money: 4321,
            all_money: 9999,
            max_mana: 500,
            max_end: 300,
            appearance: 0,
            posture: 1,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("1 2 3 4 4321 9999 500 300 true")
    );
}

#[test]
fn client_ldon_aa_and_platinum_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:AddLDoNWin(1) c:AddLDoNLoss(2) c:RemoveLDoNWin(3) c:RemoveLDoNLoss(4) c:SetLDoNPoints(5, 60)
  c:SetAAEXPPercentage(30)
  e.self:Say(tostring(c:RemoveAAPoints(4)) .. tostring(c:TakePlatinum(5)) .. c:GetAAEXPPercentage())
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
            } => Some((key, args[0] as i64, args[1] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            ("AddLDoNWin", 1, 0),
            ("AddLDoNLoss", 2, 0),
            ("RemoveLDoNWin", 3, 0),
            ("RemoveLDoNLoss", 4, 0),
            ("SetLDoNPoints", 5, 60),
            ("SetAAEXPPercentage", 30, 0),
        ]
    );
    // the fake host has no AA points and no platinum: both are refused
    assert!(
        host.calls().join("|").contains("falsefalse0"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn peq_zone_flag_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetPEQZoneFlag(5)
  c:ClearPEQZoneFlag(6)
  c:LoadZoneFlags()
  c:LoadPEQZoneFlags()
  c:SendPEQZoneFlagInfo(c)
  c:SendZoneFlagInfo(c)
  e.self:Say(tostring(c:HasPEQZoneFlag(5)) .. #c:GetPEQZoneFlags())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let d = host.data_log.borrow().join("|");
    assert!(
        d.contains("peq_flag_set") && d.contains("peq_flag_clear"),
        "{d}"
    );
    let keys: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as u32)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("LoadZoneFlags", 0),
            ("SendPEQZoneFlagInfo", CLIENT),
            ("SendZoneFlagInfo", CLIENT)
        ]
    );
}

#[test]
fn client_cooldown_calls_go_to_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetItemCooldown(77, 30)
  c:ResetItemCooldown(77)
  c:ResetDisciplineTimer(2)
  c:ResetAllDisciplineTimers()
  c:ResetCastbarCooldownBySlot(-1)
  c:ResetAllCastbarCooldowns()
  c:ResetCastbarCooldownBySpellID(200)
  e.self:Say(c:GetItemCooldown(77) .. "," .. c:GetDisciplineTimer(2))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let keys: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as i64, args[1] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("SetItemCooldown", 77, 30),
            ("ResetItemCooldown", 77, 0),
            ("ResetDisciplineTimer", 2, 0),
            ("ResetAllDisciplineTimers", 0, 0),
            ("ResetCastbarCooldownBySlot", -1, 0),
            ("ResetAllCastbarCooldowns", 0, 0),
            ("ResetCastbarCooldownBySpellID", 200, 0),
        ]
    );
}

#[test]
fn admin_feigned_set_race_set_texture_and_npc_wandering_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.other:Admin() .. "," .. tostring(e.other:GetFeigned()) .. "," .. e.self:GetHateListCount())
  e.self:SetRace(126)
  e.self:SetTexture(1)
  e.self:AssignWaypoints(12)
  e.self:StopWandering()
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            admin: 80,
            feigned: true,
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let a = host.actions();
    let ops: Vec<_> = a
        .iter()
        .filter_map(|x| match x {
            A::MobOp { op, .. } => Some(op.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            MobOp::SetRace(126),
            MobOp::SetTexture(1),
            MobOp::AssignWaypoints(12),
            MobOp::StopWandering
        ]
    );
    assert!(
        host.calls().iter().any(|s| s.contains("80,true,0")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn say_links_are_made_by_the_zone_with_the_upstream_defaults() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say("[" .. eq.say_link("a") .. "] " .. eq.say_link("b", true) .. " " .. eq.say_link("c", false, "C")
    .. " " .. eq.say_link("d", false, "") .. " " .. eq.silent_say_link("e") .. " " .. eq.silent_say_link("f", "F"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls().last().unwrap(),
        "say 7 [<a|false|a>] <b|true|b> <c|false|C> <d|false|d> <e|true|e> <f|true|F> None"
    );
}

#[test]
fn skills_money_and_facing_are_queued() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SetSkill(10, 70000)
  e.other:SetSkill(78, 1)
  e.other:SetSkill(-1, 1)
  e.other:AddMoneyToPP(1, 2, 3, 4)
  e.other:AddMoneyToPP(5, 0, 0, 0, true)
  e.self:Say(tostring(e.other:TakeMoneyFromPP(40)) .. " " .. tostring(e.other:TakeMoneyFromPP(500, true)))
  e.self:FaceTarget(e.other)
  e.self:FaceTarget()
  e.self:SetSkill(1, 1)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    // SetSkill on an NPC is a client-only error, after everything else ran
    assert_eq!(q.errors().len(), 1, "{:?}", q.errors());
    let a = host.actions();
    let client = CLIENT;
    assert_eq!(
        a[0],
        HostAction::SetSkill {
            client,
            skill: 10,
            value: 70000u32 as u16
        }
    );
    assert_eq!(
        a[1],
        HostAction::AddMoneyToPP {
            client,
            copper: 1,
            silver: 2,
            gold: 3,
            platinum: 4,
            update_client: false
        }
    );
    assert!(matches!(
        a[2],
        HostAction::AddMoneyToPP {
            copper: 5,
            update_client: true,
            ..
        }
    ));
    assert_eq!(
        a[3],
        HostAction::TakeMoneyFromPP {
            client,
            copper: 40,
            update_client: false
        }
    );
    assert!(host.calls().contains(&"say 7 true false None".to_string()));
    let faces: Vec<_> = a
        .iter()
        .filter_map(|x| match x {
            HostAction::MobOp {
                op: MobOp::FaceTarget(t),
                ..
            } => Some(*t),
            _ => None,
        })
        .collect();
    assert_eq!(faces, vec![Some(CLIENT), None]);
}

/// Kept C++ quirk of `LuaCreateNPCParse`: a missing numeric field writes its default into `size`, not into itself
#[test]
fn afk_feigned_max_level_consumption_and_exp_enabled_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetAFK(1) c:SetFeigned(true) c:SetClientMaxLevel(70) c:SetConsumption(1000, 2000) c:SetEXPEnabled(false)
  e.self:Say(c:GetClientMaxLevel())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let keys: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as i64, args[1] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("SetAFK", 1, 0),
            ("SetFeigned", 1, 0),
            ("SetClientMaxLevel", 70, 0),
            ("SetConsumption", 1000, 2000),
            ("SetEXPEnabled", 0, 0),
        ]
    );
}

#[test]
fn popup_html_helpers() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = eq.popup_center_message("<b>abc</b>")
  local _, nb = string.gsub(c, "&nbsp;", "")
  e.self:Say(table.concat({eq.popup_break(), eq.popup_break(2), #eq.popup_indent(), eq.popup_link("a"), eq.popup_link("a", "b"),
    eq.popup_table("x"), eq.popup_table(""), eq.popup_table_cell(), eq.popup_table_cell("y"), eq.popup_table_row("z"),
    eq.popup_color_message("", "m"), eq.popup_color_message("red", "m"), eq.popup_color_message("red", ""), nb}, "|"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let expect = "<br>|<br><br>|48|<a href=\"a\">a</a>|<a href=\"a\">b</a>|<table>x</table>||<td></td>|<td>y</td>|<tr>z</tr>|m|<c \"hex_color_exact-0\">m</c>||51";
    assert!(
        host.calls()
            .iter()
            .any(|c| c.ends_with(&format!("{expect} None"))),
        "{:?}",
        host.calls()
    );
}

#[test]
fn get_initiator_and_new_titles_notice() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.get_initiator():NotifyNewTitlesAvailable()
  e.self:Say(eq.get_initiator():GetName())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(matches!(
        host.actions()[0],
        HostAction::NotifyNewTitles { client: CLIENT }
    ));
    assert_eq!(host.calls(), vec!["say 7 mob3 None"]);
}

#[test]
fn brackets_in_say_message_and_message_close_become_saylinks_by_their_rules() {
    let script = r#"function event_say(e)
  e.self:Say("a [x] b")
  e.self:Say("a [x] b", 0)
  e.other:Message(15, "a [y] b")
  eq.get_entity_list():MessageClose(e.self, false, 50, 15, "a [z] b")
end"#;
    let run = |rules: &[(&str, &str)]| {
        let (q, host, _d) = setup(script);
        for (k, v) in rules {
            host.rules.borrow_mut().insert(k.to_string(), v.to_string());
        }
        q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
        assert!(q.errors().is_empty(), "{:?}", q.errors());
        format!("{:?} {:?}", host.calls(), host.actions())
    };
    let on = run(&[
        ("Chat:AutoInjectSaylinksToSay", "true"),
        ("Chat:AutoInjectSaylinksToClientMessage", "true"),
    ]);
    // Say(msg) is Mob::Say; Say(msg, language) is a channel message: not injected
    assert!(
        on.contains("a [<x|false|x>] b") && on.contains("a [x] b"),
        "{on}"
    );
    assert!(
        on.contains("a [<y|false|y>] b") && on.contains("a [<z|false|z>] b"),
        "{on}"
    );
    // each rule gates its own paths
    let say_only = run(&[("Chat:AutoInjectSaylinksToSay", "true")]);
    assert!(say_only.contains("[<x|") && !say_only.contains("[<y|") && !say_only.contains("[<z|"));
    let msg_only = run(&[("Chat:AutoInjectSaylinksToClientMessage", "true")]);
    assert!(!msg_only.contains("[<x|") && msg_only.contains("[<y|") && msg_only.contains("[<z|"));
}

#[test]
fn client_faction_compass_regen_and_cursor_send_their_actions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetFactionLevel2(5, 101, 1, 1, 1, -30, 1)
  c:SetFactionLevel(5, 77, 1, 1, 1)
  c:RewardFaction(102, 15)
  c:MarkSingleCompassLoc(1, 2, 3)
  c:ClearCompassMark()
  c:EnableAreaRegens(1500)
  c:DisableAreaManaRegen()
  e.self:Say(tostring(c:PushItemOnCursor(c:GetInventory():GetItem(13))))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let op = |op| A::MobOp { id: CLIENT, op };
    let mut actions = host.actions();
    let push = actions.pop();
    assert!(
        matches!(
            push,
            Some(A::PushItemOnCursor {
                client: CLIENT,
                item_id: 100,
                charges: 1,
                augments: [0, 300, 0, 0, 0, 0],
                attuned: false,
                data: None,
            })
        ),
        "{push:?}"
    );
    assert_eq!(
        actions,
        vec![
            A::Faction {
                client: CLIENT,
                faction: 101,
                value: -30,
                temp: 1
            },
            A::NpcFactionHits {
                client: CLIENT,
                npc_faction: 77
            },
            A::RewardFaction {
                client: CLIENT,
                faction: 102,
                amount: 15
            },
            op(MobOp::MarkCompass {
                pos: [1.0, 2.0, 3.0],
                count: 1
            }),
            op(MobOp::MarkCompass {
                pos: [0.0; 3],
                count: 0
            }),
            op(MobOp::AreaRegen {
                which: 3,
                value: Some(1500)
            }),
            op(MobOp::AreaRegen {
                which: 1,
                value: None
            }),
        ]
    );
    let calls = host.calls();
    assert_eq!(calls[1], "say 7 true None", "{calls:?}");
}

#[test]
fn deferred_mob_calls_are_queued_and_npc_flags_read() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetNPCFactionID(12)
  e.self:TryMoveAlong(5.5, 128)
  e.self:TryMoveAlong(1, 0, true)
  e.self:DoMeleeSkillAttackDmg(e.other, 100, 1)
  e.self:DoMeleeSkillAttackDmg(e.other, 100, 8, 20, 30, true)
  e.self:MultiQuestEnable()
  e.self:Say(tostring(e.self:GetNPCFactionID()) .. " " .. tostring(e.self:IsMultiQuestEnabled()))
  e.other:GetNPCFactionID()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    // GetNPCFactionID on a client is the nil-method error, after everything else ran
    assert_eq!(q.errors().len(), 1, "{:?}", q.errors());
    let ops: Vec<MobOp> = host
        .actions()
        .into_iter()
        .filter_map(|x| match x {
            HostAction::MobOp { op, .. } => Some(op),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            MobOp::SetNpcFaction(12),
            MobOp::TryMoveAlong {
                distance: 5.5,
                angle: 128.0
            },
            MobOp::TryMoveAlong {
                distance: 1.0,
                angle: 0.0
            },
            MobOp::MeleeSkillAttack {
                target: CLIENT,
                weapon_damage: 100,
                skill: 1,
                chance_mod: 0,
                focus: 0,
                can_riposte: false
            },
            MobOp::MeleeSkillAttack {
                target: CLIENT,
                weapon_damage: 100,
                skill: 8,
                chance_mod: 20,
                focus: 30,
                can_riposte: true
            },
            MobOp::Set {
                key: "MultiQuestEnable",
                args: [0.0; 4]
            },
        ]
    );
    assert!(
        host.calls().iter().any(|c| c.contains("55 false")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn mob_state_getters_answer_for_npcs_and_clients() {
    let names = [
        "GetAC",
        "GetATK",
        "GetDisplayAC",
        "GetHaste",
        "GetExtraHaste",
        "GetMana",
        "GetManaRatio",
        "GetBaseSize",
        "GetOrigBodyType",
        "GetInvisibleLevel",
        "GetInvisibleUndeadLevel",
        "SeeInvisible",
        "SeeInvisibleUndead",
        "SeeHide",
        "SeeImprovedHide",
        "GetSpecialAbility",
        "GetSpecialAbilityParam",
        "GetFlurryChance",
        "GetHeroicStrikethrough",
        "GetResist",
        "GetPhR",
        "GetCorruption",
        "GetLevelCon",
        "IsAIControlled",
        "IsRoamer",
        "IsMoving",
        "IsTargetable",
        "IsBoat",
        "IsDestructibleObject",
        "IsFindable",
        "IsTrackable",
        "IsCharmed",
        "IsFamiliar",
        "IsPetOwnerClient",
        "IsWarriorClass",
        "IsPureMeleeClass",
        "IsIntelligenceCasterClass",
        "IsWisdomCasterClass",
        "HasShieldEquipped",
        "HasTwoHanderEquipped",
        "HasTwoHandBluntEquipped",
        "CanThisClassDoubleAttack",
        "CanThisClassParry",
        "CanThisClassDodge",
        "CanThisClassRiposte",
        "CanThisClassBlock",
        "IsAttackAllowed",
        "HasOwner",
        "HasPet",
        "GetPetType",
        "GetMobTypeIdentifier",
        "GetAggroRange",
        "GetAssistRange",
    ];
    let mut script = String::from(
        "function event_say(e)
  local out = {}
",
    );
    for n in names {
        script += &format!(
            "  for _, m in ipairs({{e.self, e.other}}) do out[#out + 1] = tostring(m:{n}(1, 2)) end
"
        );
    }
    script += "  local p = e.self:GetPet()
  local o = e.self:GetUltimateOwner()
  e.self:Say(e.self:GetArchetypeName() .. e.self:GetClassPlural() .. e.self:GetRacePlural() .. tostring(p.null) .. tostring(o.null) .. #out)
end";
    let (q, host, _d) = setup(&script);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the fake host answers none of them: numbers are 0, flags false, text empty, mobs null
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("truetrue") && c.contains("106")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn client_getters_lists_and_setters_are_bound() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local n = c:GetMoney(3, 0) + c:GetCarriedPlatinum() + c:GetEndurance() + c:GetEndurancePercent()
    + c:GetAAPercent() + c:GetAAExp() + c:GetBandolierItemID(0, 0) + c:GetPotionBeltItemID(1)
    + c:GetSpellIDByBookSlot(5) + c:GetSkillPoints() + c:GetStartZone() + c:GetIP()
    + c:GetEXPForLevel(10) + c:GetEXPPercentage()
  local t = #c:GetZoneFlags() + #c:GetScribedSpells() + #c:GetLearnedDisciplines()
  c:AddEbonCrystals(2)
  c:AddCrystals(1, 3)
  c:RemoveRadiantCrystals(1)
  c:SetEbonCrystals(9)
  c:AddPlatinum(4)
  c:SetHunger(100)
  e.self:Say(tostring(n) .. tostring(t) .. tostring(c:Connected()))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let keys: Vec<(&str, f64)> = host
        .actions()
        .into_iter()
        .filter_map(|x| match x {
            HostAction::MobOp {
                op: MobOp::Set { key, args },
                ..
            } => Some((key, args[0])),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("AddEbonCrystals", 2.0),
            ("AddRadiantCrystals", 1.0),
            ("AddEbonCrystals", 3.0),
            ("RemoveRadiantCrystals", 1.0),
            ("SetEbonCrystals", 9.0),
            ("AddPlatinum", 4.0),
            ("SetHunger", 100.0),
        ]
    );
    assert!(
        host.calls().iter().any(|c| c.contains("0false")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn send_payload_is_queued_for_an_npc_a_client_and_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SendPayload(5, "to the npc")
  e.other:SendPayload(6)
  eq.get_zone():SendPayload(7, "zone")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let p: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::Payload {
                kind,
                id,
                payload_id,
                value,
            } => Some((kind, id, payload_id, value)),
            _ => None,
        })
        .collect();
    assert_eq!(
        p,
        vec![
            (0, NPC, 5, "to the npc".to_string()),
            (1, CLIENT, 6, String::new()),
            (2, 0, 7, "zone".to_string()),
        ]
    );
}

#[test]
fn bucket_expiry_reads_use_the_scope_of_the_mob_account_and_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.self:GetBucketExpires("k") .. "," .. e.self:GetBucketRemaining("k") .. "," .. e.other:GetAccountBucketExpires("a") .. "," .. e.other:GetAccountBucketRemaining("a") .. "," .. eq.get_zone():GetBucketExpires("z") .. "," .. eq.get_zone():GetBucketRemaining("z"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("exp k,rem k,exp a,rem a,exp z,rem z")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn w4e_titles_last_names_and_teleport_emit_client_ops() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SetAATitle("Sir", true)
  e.other:SetTitleSuffix("the Bold")
  e.other:ChangeLastName("Smith")
  e.self:ChangeLastName("Of Qeynos")
  e.self:ClearLastName()
  e.other:ClearLastName()
  e.self:Say(tostring(e.other:TeleportToPlayerByName("Bob")))
  e.other:TeleportGroupToPlayerByCharID(7)
  e.other:TeleportRaidToPlayerByName("Cy")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let ops: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::ClientOp { id, op } => Some((id, op)),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            (
                CLIENT,
                ClientOp::Title {
                    text: "Sir".into(),
                    suffix: false
                }
            ),
            (
                CLIENT,
                ClientOp::Title {
                    text: "the Bold".into(),
                    suffix: true
                }
            ),
            (
                CLIENT,
                ClientOp::LastName {
                    text: "Smith".into()
                }
            ),
            (
                NPC,
                ClientOp::LastName {
                    text: "Of Qeynos".into()
                }
            ),
            (
                NPC,
                ClientOp::LastName {
                    text: String::new()
                }
            ),
            (
                CLIENT,
                ClientOp::GotoPlayer {
                    name: "Bob".into(),
                    char_id: 0,
                    scope: 0
                }
            ),
            (
                CLIENT,
                ClientOp::GotoPlayer {
                    name: String::new(),
                    char_id: 7,
                    scope: 1
                }
            ),
            (
                CLIENT,
                ClientOp::GotoPlayer {
                    name: "Cy".into(),
                    char_id: 0,
                    scope: 2
                }
            ),
        ]
    );
}

/// `EntityList:GetClientByWID`: the client whose world id matches, the null client for none. Before, the
/// call was nil (a Lua error).
#[test]
fn get_client_by_wid_finds_the_client_with_that_world_id() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local el = eq.get_entity_list()
  e.self:Say(el:GetClientByWID(42):GetID() .. "," .. tostring(el:GetClientByWID(7).null))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("3,true")),
        "{:?}",
        host.calls()
    );
}

/// eq.voice_tell(to, macro, race, gender): the owner's voice macro, voice = race * 2 + gender.
/// Before, the function did not exist.
#[test]
fn voice_tell_sends_the_owner_macro() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.voice_tell("Pc", 4, 3, 1)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::VoiceTell {
            owner: NPC,
            to: "Pc".into(),
            macro_num: 4,
            voice: 7
        }]
    );
}

/// eq.rename(name): the initiator's rename. Before, the function did not exist.
#[test]
fn rename_acts_on_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.rename("Newname")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::Rename {
            client: CLIENT,
            name: "Newname".into()
        }]
    );
}

/// eq.send_channel_message: the three overloads (no sender, a client sender, a client sender and a target);
/// eq.send_player_handin_event does nothing. Before, neither function existed.
#[test]
fn send_channel_message_overloads() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.send_channel_message(5, 0, 0, 100, "a")
  eq.send_channel_message(e.other, 6, 2, 1, 50, "b")
  eq.send_channel_message(e.other, "Bob", 7, 0, 0, 100, "c")
  eq.send_player_handin_event()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let m = |from, to: Option<&str>, channel, guild_id, language, language_skill, message: &str| {
        HostAction::SendChannelMessage {
            from,
            to: to.map(Into::into),
            channel,
            guild_id,
            language,
            language_skill,
            message: message.into(),
        }
    };
    assert_eq!(
        host.actions(),
        vec![
            m(0, None, 5, 0, 0, 100, "a"),
            m(CLIENT, None, 6, 2, 1, 50, "b"),
            m(CLIENT, Some("Bob"), 7, 0, 0, 100, "c"),
        ]
    );
}

/// Overloads the C++ binds that the Rust took in one form only: `Client:SummonItem` with the attuned flag and the slot
/// (lua_client.cpp:976, 981), `Mob:CalculateDistance(mob)` (lua_mob.cpp:3599), `EntityList:GetRandomClient` with a
/// client to leave out and a spot at 0, 0 meaning the whole zone (lua_entity_list.cpp:923, entity.cpp:1903),
/// `Group:GroupMessage(sender, language, message)` (lua_group.cpp:62) and `Mob:GMMove(x, y, z, heading, save_guard_spot)`.
#[test]
fn overloads_the_cpp_binds_take_every_form() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SummonItem(1001, 1, 0, 0, 0, 0, 0, true, 5)
  local d = e.self:CalculateDistance(e.other)
  local d3 = e.self:CalculateDistance(12, 22, 32)
  local all = eq.get_entity_list():GetRandomClient(0, 0, 0, 1, e.other)
  local other = eq.get_entity_list():GetRandomClient(0, 0, 0, 1)
  e.self:Say(string.format("%.1f %.1f %s %s", d, d3, tostring(all.null), tostring(other.valid)))
  e.self:GMMove(1, 2, 3, 4, false)
  e.other:AddEXP(100)
  e.other:AddEXP(200, 2, false)
  e.other:AddEXP(300, 255, true)
  e.self:SetBuffDuration(5, 10, 33)
  e.self:BuffFadeBySlot(2, false)
  e.self:Attack(e.other)
  e.self:Attack(e.other, 14, true, false, false, {damage_percent = 2, hate_flat = 5, armor_pen_flat = 'x'})
  e.self:BuffFadeBySlot(3)
  e.self:SpellFinished(2000, e.other)
  e.self:SpellFinished(2000, e.other, 10, 5, 0, 77, true)
  e.self:SetBuffDuration(6, 11)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the NPC at (10, 20, 30) and the client at (12, 22, 32): 3.5 apart; the lone client is the zone's only one, left out
    // SummonItem(item, charges, aug1 .. aug5, attuned, to_slot): the flag and the slot come through
    assert!(
        host.calls()
            .iter()
            .any(|c| c == "summon 3 1001 1 [0, 0, 0, 0, 0] attuned true slot 5"),
        "{:?}",
        host.calls()
    );
    assert!(
        host.calls().iter().any(|c| c.contains("3.5 3.5 true true")),
        "{:?}",
        host.calls()
    );
    let acts = host.actions();
    // SpellFinished(2000, other, 10, 5, 0, 77, true): the slot and the mana used are kept; the short form has the C++
    // defaults (the item slot 22, no mana)
    assert!(
        acts.iter().any(|a| matches!(
            a,
            HostAction::SpellFinished {
                slot: 10,
                mana_used: 5,
                resist_adjust: 77,
                is_proc: true,
                ..
            }
        )),
        "{acts:?}"
    );
    assert!(
        acts.iter().any(|a| matches!(
            a,
            HostAction::SpellFinished {
                slot: 22,
                mana_used: 0,
                ..
            }
        )),
        "{acts:?}"
    );
    assert!(
        acts.iter().any(
            |a| matches!(a, HostAction::Teleport { id: 7, pos } if *pos == [1.0, 2.0, 3.0, 4.0])
        ),
        "{acts:?}"
    );
    assert!(
        !acts.iter().any(|a| matches!(
            a,
            HostAction::MobOp {
                op: MobOp::SaveGuardSpot { .. },
                ..
            }
        )),
        "no guard spot when the flag is false: {acts:?}"
    );
}
